//! RSessionsController and RSessionController (`/r/sessions`, `/r/session/**`) over
//! `ruck_core::sessions`, with Spring's request parsing: parameters, bodies, multipart.

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use futures_util::StreamExt;
use ruck_core::auth::{Caller, Role, SECURITY_HEADERS};
use ruck_core::rserver::ROpError;
use ruck_core::sessions::{self, Op, Output, Session};
use ruck_core::{java, media};

use super::{Seen, blocking, json_body, mvc_error, query_params, respond};

/// A multipart request as Spring resolves it: file parts (those with a filename) and the
/// other parts' values, which count as request parameters.
pub struct Form {
    files: Vec<(String, String, tempfile::NamedTempFile)>,
    fields: Vec<(String, String)>,
}

/// Spring's ContentDisposition.parse: (name, filename); `Err` fails the whole request.
fn disposition(value: &str) -> Result<(Option<String>, Option<String>), ()> {
    let chars: Vec<char> = value.chars().collect();
    let mut parts = vec![];
    let mut index = chars.iter().position(|c| *c == ';');
    let kind: String = chars[..index.unwrap_or(chars.len())].iter().collect();
    if kind.trim().is_empty() {
        return Err(());
    }
    while let Some(start) = index.filter(|i| *i < chars.len()) {
        let (mut next, mut quoted, mut escaped) = (start + 1, false, false);
        while next < chars.len() {
            let c = chars[next];
            if c == ';' && !quoted {
                break;
            } else if c == '"' && !escaped {
                quoted = !quoted;
            }
            escaped = !escaped && c == '\\';
            next += 1;
        }
        let part: String = chars[start + 1..next].iter().collect();
        let part = part.trim().to_string();
        if !part.is_empty() {
            parts.push(part);
        }
        index = Some(next);
    }
    let (mut name, mut filename) = (None, None);
    for part in parts {
        let (attribute, raw) = part.split_once('=').ok_or(())?;
        let value = match raw.strip_prefix('"') {
            Some(v) if part.ends_with('"') && !v.is_empty() => &v[..v.len() - 1],
            _ => raw,
        };
        match attribute {
            "name" => name = Some(value.to_string()),
            "filename*" => {
                let mut quotes = value.match_indices('\'').map(|(i, _)| i);
                filename = Some(match (quotes.next(), quotes.next()) {
                    (Some(a), Some(b)) => decode_rfc5987(&value[b + 1..], &value[..a])?,
                    _ => decode_rfc5987(value, "UTF-8")?,
                });
            }
            // ponytail: RFC 2047 encoded words (`=?UTF-8?B?…?=`) are kept as they are.
            "filename" if filename.is_none() => filename = Some(unquote_pairs(value)),
            _ => {}
        }
    }
    Ok((name, filename))
}

/// ContentDisposition.decodeQuotedPairs: only `\"` and `\\` lose their backslash.
fn unquote_pairs(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match (c, it.peek()) {
            ('\\', Some(&next)) => {
                it.next();
                if next != '"' && next != '\\' {
                    out.push(c);
                }
                out.push(next);
            }
            _ => out.push(c),
        }
    }
    out
}

/// ContentDisposition.decodeFilename: RFC 5987 in UTF-8 or ISO-8859-1.
fn decode_rfc5987(value: &str, charset: &str) -> Result<String, ()> {
    let utf8 = charset.eq_ignore_ascii_case("UTF-8");
    if !utf8 && !charset.eq_ignore_ascii_case("ISO-8859-1") {
        return Err(());
    }
    let bytes: Vec<u8> = if utf8 {
        value.as_bytes().to_vec()
    } else {
        value
            .chars()
            .map(|c| u8::try_from(c).unwrap_or(b'?'))
            .collect()
    };
    let mut out = vec![];
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
            out.push(b);
            i += 1;
        } else if b == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).map_err(drop)?;
            out.push(u8::from_str_radix(hex, 16).map_err(drop)?);
            i += 3;
        } else {
            return Err(());
        }
    }
    Ok(if utf8 {
        java::java_utf8_lossy(&out)
    } else {
        out.iter().map(|b| *b as char).collect()
    })
}

/// DispatcherServlet.checkMultipart: any `multipart/` request is parsed before the handler is
/// found, and Jetty takes only `multipart/form-data`. `Err` is a failed parse.
pub async fn parse_form(content_type: &str, body: Body) -> Result<Form, ()> {
    let kind = content_type.split(';').next().unwrap_or("").trim();
    if !kind.eq_ignore_ascii_case("multipart/form-data") {
        return Err(());
    }
    let boundary = multer::parse_boundary(content_type).map_err(drop)?;
    let mut multipart = multer::Multipart::new(body.into_data_stream(), boundary);
    let mut form = Form {
        files: vec![],
        fields: vec![],
    };
    while let Some(mut field) = multipart.next_field().await.map_err(drop)? {
        let value = field
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .map(|v| java::java_utf8_lossy(v.as_bytes()))
            .ok_or(())?;
        let (name, filename) = disposition(&value)?;
        let name = name.ok_or(())?;
        match filename {
            Some(filename) => {
                // Parts go to disk, as Jetty stores them: uploads may be gigabytes.
                let mut file = tempfile::NamedTempFile::new().map_err(drop)?;
                while let Some(chunk) = field.next().await {
                    let chunk = chunk.map_err(drop)?;
                    tokio::task::block_in_place(|| {
                        std::io::Write::write_all(file.as_file_mut(), &chunk)
                    })
                    .map_err(drop)?;
                }
                form.files.push((name, filename, file));
            }
            None => {
                let bytes = field.bytes().await.map_err(drop)?;
                form.fields.push((name, java::java_utf8_lossy(&bytes)));
            }
        }
    }
    Ok(form)
}

/// The values of request parameter `name`: the query's, then the multipart fields'. Jetty
/// decodes the query when a handler first reads a parameter.
pub(super) fn param(seen: &Seen, form: Option<&Form>, name: &str) -> Result<Vec<String>, ROpError> {
    let mut values: Vec<String> = query_params(seen)
        .map_err(|(key, m)| ROpError::BadQuery(key, m))?
        .into_iter()
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v)
        .collect();
    if let Some(form) = form {
        values.extend(
            form.fields
                .iter()
                .filter(|(k, _)| k == name)
                .map(|(_, v)| v.clone()),
        );
    }
    Ok(values)
}

/// A `String` parameter: several values are comma-joined.
pub(super) fn string_param(values: &[String]) -> Option<String> {
    (!values.is_empty()).then(|| values.join(","))
}

/// A `boolean` parameter with a default: the single value (empty means the default) or the
/// first of several, through Spring's boolean conversion; else CustomBooleanEditor's error.
fn bool_param(values: &[String], default: bool) -> Result<bool, ROpError> {
    let parse = |v: &str| match v.trim_matches(|c: char| c <= ' ').to_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" => Some(false),
        _ => None,
    };
    match values {
        [] => Ok(default),
        [v] if v.is_empty() => Ok(default),
        [first, ..] => parse(first).ok_or_else(|| {
            ROpError::IllegalArgument(format!("Invalid boolean value [{}]", values.join(",")))
        }),
    }
}

/// The user's name for R sessions (`?` without security).
fn username(caller: &Caller) -> &str {
    match caller {
        Caller::Authenticated { name, .. } => name,
        Caller::Anonymous => "?",
    }
}

/// Roles.isAdmin and the like: everyone is everything without security.
fn has(caller: &Caller, role: Role) -> bool {
    match caller {
        Caller::Authenticated { roles, .. } => roles.contains(&role),
        Caller::Anonymous => true,
    }
}

const NOT_OWNED: &str = "R session is not owned by authenticated user";

/// RSessionController.getRServeSession: the owner or an administrator.
fn owned(caller: &Caller, id: &str) -> Result<Arc<Session>, ROpError> {
    let s = sessions::get(id)?;
    if s.subject != username(caller) && !has(caller, Role::Administrator) {
        return Err(ROpError::AccessDenied(NOT_OWNED));
    }
    Ok(s)
}

/// getRServeSessionForManagement: the owner, or someone both administrator and manager.
fn managed(caller: &Caller, id: &str) -> Result<Arc<Session>, ROpError> {
    let s = sessions::get(id)?;
    if s.subject != username(caller)
        && (!has(caller, Role::Administrator) || !has(caller, Role::Manager))
    {
        return Err(ROpError::AccessDenied(NOT_OWNED));
    }
    Ok(s)
}

/// Whether the request's Content-Type is `expected` (ConsumesRequestCondition; none is
/// `application/octet-stream`).
fn consumes(seen: &Seen, expected: &str) -> bool {
    let ct = seen
        .content_type
        .as_deref()
        .unwrap_or("application/octet-stream");
    // A charset Java does not know makes the Content-Type unparsable: it matches nothing.
    ct.split(';')
        .next()
        .is_some_and(|t| t.trim().eq_ignore_ascii_case(expected))
        && charset(seen).is_none_or(|c| JAVA_CHARSETS.lines().any(|n| n == c))
}

/// Charset.availableCharsets() of JDK 21, names and aliases, lower-cased.
const JAVA_CHARSETS: &str = include_str!("java-charsets.txt");

/// The Content-Type's `charset` parameter, lower-cased.
fn charset(seen: &Seen) -> Option<String> {
    seen.content_type.as_deref().and_then(|ct| {
        ct.split(';').skip(1).find_map(|p| {
            let (k, v) = p.split_once('=')?;
            k.trim()
                .eq_ignore_ascii_case("charset")
                .then(|| v.trim().trim_matches('"').to_ascii_lowercase())
        })
    })
}

/// A refused Content-Type: 415, listing the handlers' types.
fn unsupported(types: &'static str, caller: &Caller, seen: &Seen) -> Response {
    mvc_error(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        &[("accept", types)],
        caller,
        seen,
    )
}

enum Charset {
    Utf8,
    Latin1,
    Ascii,
}

/// A `@RequestBody String`: decoded with the Content-Type's charset; an empty body is a 400
/// sent to `/error`.
fn body_text(seen: &Seen, bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    Some(match decoder(seen)? {
        Charset::Utf8 => java::java_utf8_lossy(bytes),
        Charset::Latin1 => bytes.iter().map(|b| *b as char).collect(),
        Charset::Ascii => bytes
            .iter()
            .map(|b| if b.is_ascii() { *b as char } else { '\u{fffd}' })
            .collect(),
    })
}

/// The Content-Type's charset, UTF-8 by default; `None` for one Java would not know.
fn decoder(seen: &Seen) -> Option<Charset> {
    let charset = charset(seen);
    // ponytail: a body in Java's other charsets (windows-1252, UTF-16…) is refused (400).
    match charset.as_deref() {
        None | Some("utf-8" | "utf8" | "unicode-1-1-utf-8") => Some(Charset::Utf8),
        Some(
            "iso-8859-1" | "iso8859_1" | "iso_8859_1" | "iso_8859-1" | "iso8859-1" | "latin1"
            | "l1" | "iso-latin-1" | "8859_1" | "cp819" | "ibm819" | "ibm-819" | "819"
            | "csisolatin1" | "iso-ir-100" | "iso_8859-1:1987",
        ) => Some(Charset::Latin1),
        Some("us-ascii" | "ascii" | "us" | "iso646-us" | "default" | "cp367" | "ibm367") => {
            Some(Charset::Ascii)
        }
        _ => None,
    }
}

/// `ucb.path(path)`: the request's own scheme, host and port (80 is left out).
/// The URL Spring builds from the request; a Host java.net.URI refuses (`rock_1`) throws
/// an exception no advice maps (500, after the operation ran).
pub(super) fn location(seen: &Seen, path: &str) -> Result<String, ROpError> {
    let host = seen.host.strip_suffix(":80").unwrap_or(&seen.host);
    let name = if host.starts_with('[') {
        host.find(']').map_or(host, |i| &host[..=i])
    } else {
        host.rsplit_once(':').map_or(host, |(h, _)| h)
    };
    if !java::uri_host_ok(name) {
        return Err(ROpError::Unhandled);
    }
    Ok(format!("http://{host}{path}"))
}

pub(super) fn no_content() -> Response {
    respond(
        StatusCode::NO_CONTENT,
        SECURITY_HEADERS,
        None,
        Body::empty(),
    )
}

pub(super) fn created(location: String, body: Response) -> Response {
    let mut r = body;
    // ResponseEntity's headers stay on a refused negotiation; its status does not.
    if r.status() == StatusCode::OK {
        *r.status_mut() = StatusCode::CREATED;
    }
    if let Ok(v) = HeaderValue::from_str(&location) {
        r.headers_mut().insert(header::LOCATION, v);
    }
    r
}

/// An evaluation's answer: raw bytes or JSON text.
fn output(out: Output) -> Response {
    match out {
        Output::Raw(bytes) => respond(
            StatusCode::OK,
            SECURITY_HEADERS,
            Some("application/octet-stream"),
            bytes,
        ),
        Output::Json(text) => respond(
            StatusCode::OK,
            SECURITY_HEADERS,
            Some("application/json"),
            text.unwrap_or_default(),
        ),
    }
}

/// A command's JSON with the Content-Type the controller sets itself (no negotiation).
fn command_json(cmd: &sessions::Command) -> Response {
    respond(
        StatusCode::OK,
        SECURITY_HEADERS,
        Some("application/json"),
        serde_json::to_string(&cmd.json()).unwrap_or_default(),
    )
}

/// The routes this module answers; `None` for any other.
pub async fn handle(
    route: &str,
    params: &HashMap<String, String>,
    seen: &Seen,
    caller: &Caller,
    form: Option<Form>,
    body: Body,
) -> Option<Response> {
    let id = params.get("id").cloned().unwrap_or_default();
    let cmd_id = params.get("cmdId").cloned().unwrap_or_default();
    let result = match route {
        "GET /r/sessions" => list(seen, caller, form.as_ref()).await,
        "DELETE /r/sessions" => {
            if has(caller, Role::Administrator) || has(caller, Role::Manager) {
                blocking(sessions::close_all).await;
            }
            Ok(no_content())
        }
        "POST /r/sessions" => create(seen, caller).await,
        "GET /r/session/{id}" => managed(caller, &id).map(|s| json_body(&s.json(), caller, seen)),
        "DELETE /r/session/{id}" => match managed(caller, &id) {
            Ok(_) => {
                blocking(move || sessions::close(&id)).await;
                Ok(no_content())
            }
            Err(e) => Err(e),
        },
        "POST /r/session/{id}/_assign" => assign(seen, caller, form.as_ref(), body, id).await,
        "POST /r/session/{id}/_eval" => eval(seen, caller, form.as_ref(), body, id).await,
        "POST /r/session/{id}/_upload" => upload(seen, caller, form, id).await,
        "GET /r/session/{id}/_download" => download(seen, caller, form.as_ref(), id).await,
        "GET /r/session/{id}/commands" => owned(caller, &id).map(|s| {
            let commands: Vec<_> = s.commands().iter().map(|c| c.json()).collect();
            json_body(&commands, caller, seen)
        }),
        "GET /r/session/{id}/command/{cmdId}" => owned(caller, &id)
            .and_then(|s| s.command(&cmd_id))
            .map(|c| json_body(&c.json(), caller, seen)),
        "DELETE /r/session/{id}/command/{cmdId}" => owned(caller, &id)
            .and_then(|s| s.remove_command(&cmd_id))
            .map(|()| no_content()),
        "GET /r/session/{id}/command/{cmdId}/result" => {
            if !consumes(seen, "application/octet-stream") {
                return Some(unsupported("application/octet-stream", caller, seen));
            }
            result(seen, caller, form.as_ref(), id, cmd_id).await
        }
        _ => return None,
    };
    Some(result.unwrap_or_else(|e| super::r_error(&e, caller, seen)))
}

async fn list(seen: &Seen, caller: &Caller, form: Option<&Form>) -> Result<Response, ROpError> {
    let subject = string_param(&param(seen, form, "subject")?);
    let all = sessions::list();
    let mine: Vec<_> = if has(caller, Role::Administrator) || has(caller, Role::Manager) {
        all.iter()
            .filter(|s| {
                subject
                    .as_deref()
                    .is_none_or(|x| x.is_empty() || s.subject == x)
            })
            .map(|s| s.json())
            .collect()
    } else {
        all.iter()
            .filter(|s| s.subject == username(caller))
            .map(|s| s.json())
            .collect()
    };
    Ok(json_body(&mine, caller, seen))
}

async fn create(seen: &Seen, caller: &Caller) -> Result<Response, ROpError> {
    if !has(caller, Role::Administrator) && !has(caller, Role::User) {
        return Err(ROpError::AccessDenied("R session creation not allowed"));
    }
    let (subject, admin) = (
        username(caller).to_string(),
        has(caller, Role::Administrator),
    );
    let s = blocking(move || sessions::create(&subject, admin)).await?;
    let path = format!("/r/session/{}", s.id);
    Ok(created(
        location(seen, &path)?,
        json_body(&s.json(), caller, seen),
    ))
}

/// The arguments of `_assign` and `_eval` in Spring's order, then the body.
async fn script_body(seen: &Seen, body: Body) -> Option<String> {
    let bytes = axum::body::to_bytes(body, usize::MAX).await.ok()?;
    body_text(seen, &bytes)
}

async fn assign(
    seen: &Seen,
    caller: &Caller,
    form: Option<&Form>,
    body: Body,
    id: String,
) -> Result<Response, ROpError> {
    let data = consumes(seen, "application/x-rdata");
    if !data && !consumes(seen, "application/x-rscript") {
        return Ok(unsupported(
            "application/x-rscript, application/x-rdata",
            caller,
            seen,
        ));
    }
    let Some(symbol) = string_param(&param(seen, form, "s")?) else {
        return Ok(mvc_error(StatusCode::BAD_REQUEST, &[], caller, seen));
    };
    let is_async = bool_param(&param(seen, form, "async")?, false)?;
    let Some(text) = script_body(seen, body).await else {
        return Ok(mvc_error(StatusCode::BAD_REQUEST, &[], caller, seen));
    };
    let op = if data {
        Op::data(symbol, &text)?
    } else {
        Op::Assign {
            symbol,
            script: text,
        }
    };
    let s = owned(caller, &id)?;
    if is_async {
        let cmd = blocking({
            let s = s.clone();
            move || s.run_async(op)
        })
        .await;
        let path = format!("/r/session/{}/command/{}", s.id, cmd.id);
        Ok(created(
            location(seen, &path)?,
            json_body(&cmd.json(), caller, seen),
        ))
    } else {
        blocking(move || s.run(&op)).await?;
        Ok(respond(
            StatusCode::OK,
            SECURITY_HEADERS,
            None,
            Body::empty(),
        ))
    }
}

async fn eval(
    seen: &Seen,
    caller: &Caller,
    form: Option<&Form>,
    body: Body,
    id: String,
) -> Result<Response, ROpError> {
    if !consumes(seen, "application/x-rscript") {
        return Ok(unsupported("application/x-rscript", caller, seen));
    }
    // Two handlers: JSON (declared to win ties) and the serialized value.
    let json = match media::pick_handler(
        seen.accept.as_deref(),
        &["application/json", "application/octet-stream"],
    ) {
        Ok(i) => i == 0,
        Err(_) => {
            return Ok(super::not_mapped(
                "application/octet-stream, application/json",
                caller,
                seen,
            ));
        }
    };
    let is_async = bool_param(&param(seen, form, "async")?, false)?;
    let Some(script) = script_body(seen, body).await else {
        return Ok(mvc_error(StatusCode::BAD_REQUEST, &[], caller, seen));
    };
    let op = if json {
        Op::Json(script)
    } else {
        Op::Script {
            script,
            serialize: true,
        }
    };
    let s = owned(caller, &id)?;
    if is_async {
        let cmd = blocking({
            let s = s.clone();
            move || s.run_async(op)
        })
        .await;
        let path = format!("/r/session/{}/command/{}", s.id, cmd.id);
        Ok(created(location(seen, &path)?, command_json(&cmd)))
    } else {
        match blocking(move || s.run(&op)).await? {
            Some(out) => Ok(output(out)),
            None => Err(ROpError::Runtime(
                "No eval result could be extracted".into(),
            )),
        }
    }
}

async fn upload(
    seen: &Seen,
    caller: &Caller,
    form: Option<Form>,
    id: String,
) -> Result<Response, ROpError> {
    if !consumes(seen, "multipart/form-data") {
        return Ok(unsupported("multipart/form-data", caller, seen));
    }
    let Some(mut form) = form else {
        return Ok(mvc_error(StatusCode::BAD_REQUEST, &[], caller, seen));
    };
    let Some(i) = form.files.iter().position(|(name, _, _)| name == "file") else {
        return Ok(mvc_error(StatusCode::BAD_REQUEST, &[], caller, seen));
    };
    let path = string_param(&param(seen, Some(&form), "path")?);
    let overwrite = bool_param(&param(seen, Some(&form), "overwrite")?, false)?;
    let temp = bool_param(&param(seen, Some(&form), "temp")?, false)?;
    let s = owned(caller, &id)?;
    let (_, filename, file) = form.files.swap_remove(i);
    let dest = match path.filter(|p| !p.is_empty()) {
        None => filename,
        Some(p) => java::url_decode(&p).map_err(ROpError::IllegalArgument)?,
    };
    blocking(move || {
        let from = std::fs::File::open(file.path())
            .map_err(|_| ROpError::Runtime("File write failed".into()))?;
        s.write_file(from, &dest, overwrite, temp)
    })
    .await?;
    Ok(respond(
        StatusCode::OK,
        SECURITY_HEADERS,
        None,
        Body::empty(),
    ))
}

async fn download(
    seen: &Seen,
    caller: &Caller,
    form: Option<&Form>,
    id: String,
) -> Result<Response, ROpError> {
    let path = string_param(&param(seen, form, "path")?);
    let temp = bool_param(&param(seen, form, "temp")?, false)?;
    let s = owned(caller, &id)?;
    let (file, name, content_type) = blocking(move || s.read_file(path.as_deref(), temp)).await?;
    let file = tokio::fs::File::open(file)
        .await
        .map_err(|_| ROpError::IllegalArgument("File read failed".into()))?;
    let mut r = respond(
        StatusCode::OK,
        SECURITY_HEADERS,
        None,
        Body::from_stream(tokio_util::io::ReaderStream::new(file)),
    );
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&content_type) {
        h.insert(header::CONTENT_TYPE, v);
    }
    // Jetty writes header values in ISO-8859-1: other characters become `?`.
    let disposition: Vec<u8> = format!("attachment; filename=\"{name}\"")
        .chars()
        .map(|c| match u8::try_from(c) {
            Ok(b) if b >= b' ' || b == b'\t' => b,
            _ => b'?',
        })
        .collect();
    if let Ok(v) = HeaderValue::from_bytes(&disposition) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(r)
}

async fn result(
    seen: &Seen,
    caller: &Caller,
    form: Option<&Form>,
    id: String,
    cmd_id: String,
) -> Result<Response, ROpError> {
    let wait = bool_param(&param(seen, form, "wait")?, false)?;
    let remove = bool_param(&param(seen, form, "rm")?, true)?;
    let s = owned(caller, &id)?;
    let cmd = s.command(&cmd_id)?;
    if !cmd.finished() {
        if !wait {
            return Ok(no_content());
        }
        let c = cmd.clone();
        blocking(move || c.wait()).await;
    }
    let out = cmd.output()?;
    if remove {
        s.remove_command(&cmd.id)?;
    }
    Ok(out.map_or_else(no_content, output))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispositions_as_spring() {
        let d = |v: &str| disposition(v).map(|(n, f)| (n.unwrap_or_default(), f));
        assert_eq!(
            d(r#"form-data; name="file"; filename="a.txt""#),
            Ok(("file".into(), Some("a.txt".into())))
        );
        assert_eq!(
            d(r#"form-data; name="file"; filename="C:\\d\\x\"y\z.txt""#).map(|x| x.1),
            Ok(Some(r#"C:\d\x"y\z.txt"#.into()))
        );
        assert_eq!(
            d("attachment; name=file; filename=bare.txt").map(|x| x.1),
            Ok(Some("bare.txt".into()))
        );
        assert_eq!(
            d(r#"form-data; name="file"; filename="a"; filename="b""#).map(|x| x.1),
            Ok(Some("a".into()))
        );
        assert_eq!(
            d("form-data; name=\"file\"; filename*=UTF-8''%C3%A9t%C3%A9.txt").map(|x| x.1),
            Ok(Some("été.txt".into()))
        );
        assert_eq!(
            d(r#"form-data; name="file"; filename="""#).map(|x| x.1),
            Ok(Some("".into()))
        );
        assert_eq!(d(r#"form-data; name="path""#).map(|x| x.1), Ok(None));
        assert!(d("form-data; name").is_err());
        assert!(d("").is_err());
    }

    #[test]
    fn booleans_as_spring() {
        let b = |v: &[&str]| {
            bool_param(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>(), false)
                .map_err(|e| e.message())
        };
        assert_eq!(b(&[]), Ok(false));
        assert_eq!(b(&[""]), Ok(false));
        assert_eq!(b(&["TRUE", "x"]), Ok(true));
        assert_eq!(b(&[" yes "]), Ok(true));
        assert_eq!(b(&[" "]), Err(Some("Invalid boolean value [ ]".into())));
        assert_eq!(
            b(&["", "true"]),
            Err(Some("Invalid boolean value [,true]".into()))
        );
        assert_eq!(
            b(&["x", "true"]),
            Err(Some("Invalid boolean value [x,true]".into()))
        );
    }
}
