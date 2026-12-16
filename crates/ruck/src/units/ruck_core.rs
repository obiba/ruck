//! Glue from the front door to `ruck-core`: the security filter chain, then the route.

use std::collections::HashMap;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use ruck_core::auth::{self, Caller, Decision, ERROR_PAGE_HEADERS, SECURITY_HEADERS};
use ruck_core::{media, rserver, state, web};

mod packages;
mod r;

fn respond(
    status: StatusCode,
    headers: &[(&'static str, &'static str)],
    content_type: Option<&str>,
    body: impl Into<Body>,
) -> Response {
    let mut r = Response::new(body.into());
    *r.status_mut() = status;
    let h = r.headers_mut();
    if let Some(ct) = content_type {
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_str(ct).expect("static content type"),
        );
    }
    for (k, v) in headers {
        h.insert(*k, HeaderValue::from_static(v));
    }
    r
}

/// The parts of a request the security chain and error pages read.
struct Seen {
    method: String,
    path: String,
    authorization: Option<Vec<u8>>,
    accept: Option<String>,
    query: Option<String>,
    content_type: Option<String>,
    host: String,
    /// The path as sent (Spring Boot's error `path`); `path` is the decoded routing path.
    raw_path: String,
    /// The full request URL Jetty prints on its error pages.
    url: String,
}

impl Seen {
    fn of(req: &Request) -> Seen {
        let h = req.headers();
        let host = h
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("localhost");
        let routed = req.uri().path_and_query().map_or("/", |p| p.as_str());
        let path = req
            .extensions()
            .get::<crate::jetty::RawTarget>()
            .map_or(routed, |t| t.0.as_str());
        Seen {
            method: req.method().to_string(),
            path: req.uri().path().to_string(),
            authorization: h.get(header::AUTHORIZATION).map(|v| v.as_bytes().to_vec()),
            // Several Accept lines read as one, comma-joined.
            accept: {
                // Jetty reads header bytes as ISO-8859-1.
                let lines: Vec<String> = h
                    .get_all(header::ACCEPT)
                    .iter()
                    .map(|v| v.as_bytes().iter().map(|b| *b as char).collect())
                    .collect();
                (!lines.is_empty()).then(|| lines.join(","))
            },
            query: req.uri().query().map(str::to_string),
            content_type: h
                .get(header::CONTENT_TYPE)
                .map(|v| v.as_bytes().iter().map(|b| *b as char).collect()),
            host: host.to_string(),
            raw_path: path.split('?').next().unwrap_or(path).to_string(),
            url: format!("http://{host}{path}"),
        }
    }
}

fn unauthorized(message: &str, headers: &[(&'static str, &'static str)]) -> Response {
    let mut r = respond(
        StatusCode::UNAUTHORIZED,
        headers,
        Some("application/json"),
        auth::unauthorized_body(message),
    );
    r.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static("Basic realm=\"RockRealm\""),
    );
    r.extensions_mut().insert(NotConverted);
    r
}

/// A body no Spring message converter wrote (Rock's 401 entry point, Jetty's error pages):
/// it never gets the reflected-file-download header.
#[derive(Clone, Copy)]
struct NotConverted;

fn forbidden(seen: &Seen) -> Response {
    let mut r = forbidden_page(seen);
    r.extensions_mut().insert(NotConverted);
    r
}

fn forbidden_page(seen: &Seen) -> Response {
    match auth::forbidden_page(&seen.method, seen.accept.as_deref(), &seen.url) {
        Some((ct, body)) => respond(StatusCode::FORBIDDEN, ERROR_PAGE_HEADERS, Some(ct), body),
        None => respond(
            StatusCode::FORBIDDEN,
            ERROR_PAGE_HEADERS,
            None,
            Body::empty(),
        ),
    }
}

/// Whether a handler mapped with `produces` accepts the request (ProducesRequestCondition).
fn produces(seen: &Seen, produces: &str) -> Result<(), media::Negotiation> {
    media::pick_handler(seen.accept.as_deref(), &[produces]).map(drop)
}

/// The Content-Type as Jetty writes it: the charset value lower-cased.
fn jetty_content_type(ct: &str) -> String {
    ct.split(';')
        .map(|p| match p.split_once('=') {
            Some((k, v)) if k.trim().eq_ignore_ascii_case("charset") => {
                format!("{k}={}", v.to_ascii_lowercase())
            }
            _ => p.to_string(),
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// A refused `produces` mapping: always a 406 listing the handler's type.
fn not_mapped(supported: &'static str, caller: &Caller, seen: &Seen) -> Response {
    mvc_error(
        StatusCode::NOT_ACCEPTABLE,
        &[("accept", supported)],
        caller,
        seen,
    )
}

/// A refused negotiation after the handler: 406 (listing the supported types unless the Accept
/// header did not parse) or, for a charset the converter cannot write, 500.
fn not_negotiated(
    e: media::Negotiation,
    supported: &'static str,
    caller: &Caller,
    seen: &Seen,
) -> Response {
    match e {
        media::Negotiation::NotAcceptable => mvc_error(
            StatusCode::NOT_ACCEPTABLE,
            &[("accept", supported)],
            caller,
            seen,
        ),
        media::Negotiation::InvalidAccept => {
            mvc_error(StatusCode::NOT_ACCEPTABLE, &[], caller, seen)
        }
        media::Negotiation::NotWritable => {
            mvc_error(StatusCode::INTERNAL_SERVER_ERROR, &[], caller, seen)
        }
    }
}

/// Why Jetty refuses a query once a handler reads a parameter: (key, message).
type QueryError = (&'static str, String);

/// Jetty's query decoding: `+` is a space, `%XX` bytes, UTF-8. A bad escape or bad UTF-8
/// anywhere fails the whole query.
fn query_params(seen: &Seen) -> Result<Vec<(String, String)>, QueryError> {
    let bad_query = || ("IllegalArgumentException", "400: Bad query".to_string());
    let decode = |part: &str| -> Result<String, QueryError> {
        let mut bytes = Vec::with_capacity(part.len());
        let mut it = part.bytes();
        while let Some(b) = it.next() {
            bytes.push(match b {
                b'+' => b' ',
                b'%' => {
                    let hex = [it.next(), it.next()];
                    let [Some(h), Some(l)] = hex else {
                        return Err(bad_query());
                    };
                    let digit = |c: u8| (c as char).to_digit(16);
                    match (digit(h), digit(l)) {
                        (Some(h), Some(l)) => (h * 16 + l) as u8,
                        _ => return Err(bad_query()),
                    }
                }
                b => b,
            });
        }
        // ponytail: Jetty's message here holds an object hash; only status and key match.
        String::from_utf8(bytes)
            .map_err(|_| ("Utf8IllegalArgumentException", "400: Bad query".to_string()))
    };
    let Some(query) = seen.query.as_deref() else {
        return Ok(vec![]);
    };
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            Ok((decode(k)?, decode(v)?))
        })
        .collect()
}

/// An `int` request parameter with a default: Spring converts the single value (empty means
/// the default); several values convert the first, else all of them comma-joined.
fn int_param(values: &[String], default: i32) -> Result<i32, String> {
    use ruck_core::java::parse_int_param;
    match values {
        [] => Ok(default),
        [v] if v.is_empty() => Ok(default),
        [v] => parse_int_param(v),
        [first, ..] => match parse_int_param(first) {
            Ok(n) if !first.is_empty() => Ok(n),
            _ => parse_int_param(&values.join(",")),
        },
    }
}

/// An ExceptionErrorMessage from Rock's controller advice: JSON, negotiated like any body;
/// an `Accept` without JSON sends the request to `/error`.
fn error_message(
    status: u16,
    key: &str,
    message: Option<String>,
    caller: &Caller,
    seen: &Seen,
) -> Response {
    error_message_args(status, key, message, vec![], caller, seen)
}

fn error_message_args(
    status: u16,
    key: &str,
    message: Option<String>,
    args: Vec<String>,
    caller: &Caller,
    seen: &Seen,
) -> Response {
    let Ok(ct) = media::negotiate(seen.accept.as_deref(), &[], media::Body::Json) else {
        return mvc_error(StatusCode::INTERNAL_SERVER_ERROR, &[], caller, seen);
    };
    let body = serde_json::to_string(&ruck_core::models::ErrorMessage::new(
        status, key, message, args,
    ))
    .unwrap_or_default();
    respond(
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        SECURITY_HEADERS,
        Some(&jetty_content_type(&ct)),
        body,
    )
}

/// An R operation's failure, through Rock's controller advice.
fn r_error(e: &rserver::ROpError, caller: &Caller, seen: &Seen) -> Response {
    match e.advice() {
        Some((status, key, message, args)) => {
            error_message_args(status, key, message, args, caller, seen)
        }
        None => mvc_error(StatusCode::INTERNAL_SERVER_ERROR, &[], caller, seen),
    }
}

/// Runs blocking R work (sockets, processes, files) off the async workers.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    // INFALLIBLE: the closures do not panic; a panic here is a bug to surface.
    tokio::task::spawn_blocking(f).await.expect("blocking task")
}

/// RServerController's JSON answers: RServerInfo, negotiated after the handler ran.
fn server_info(info: ruck_core::models::RServerInfo, caller: &Caller, seen: &Seen) -> Response {
    json_body(&info, caller, seen)
}

/// A JSON body Jackson writes, its type negotiated after the handler ran.
fn json_body(value: &impl serde::Serialize, caller: &Caller, seen: &Seen) -> Response {
    match media::negotiate(seen.accept.as_deref(), &[], media::Body::Json) {
        Ok(ct) => respond(
            StatusCode::OK,
            SECURITY_HEADERS,
            Some(&jetty_content_type(&ct)),
            serde_json::to_string(value).unwrap_or_default(),
        ),
        Err(e) => not_negotiated(e, "application/json, application/*+json", caller, seen),
    }
}

/// A Spring MVC error (406, 404…) is forwarded to `/error`, which the security rules deny:
/// anonymous callers get a 401, authenticated ones Jetty's 403 page (research 4.3). The headers
/// the MVC error set (a 406's `Accept`) stay.
fn mvc_error(
    status: StatusCode,
    extra: &[(&'static str, &str)],
    caller: &Caller,
    seen: &Seen,
) -> Response {
    let mut r = if !state().config.security_enabled {
        let mut r = crate::jetty::boot_error(
            status,
            seen.accept.as_deref(),
            &seen.raw_path,
            ERROR_PAGE_HEADERS,
        );
        r.extensions_mut().insert(NotConverted);
        r
    } else {
        match caller {
            Caller::Anonymous => unauthorized(auth::FULL_AUTH, ERROR_PAGE_HEADERS),
            Caller::Authenticated { .. } => forbidden(seen),
        }
    };
    for (k, v) in extra {
        if let Ok(v) = HeaderValue::from_str(v) {
            r.headers_mut().insert(*k, v);
        }
    }
    r
}

/// What Spring MVC does with a request no handler takes: OPTIONS lists the mapped methods, a
/// mapped path with another method is a 405, any other path the resource handler's 404.
fn dispatch(caller: &Caller, seen: &Seen) -> Response {
    let options = seen.method == "OPTIONS";
    match web::mapped_methods(&seen.path) {
        Some(methods) if options => {
            let mut r = respond(StatusCode::OK, SECURITY_HEADERS, None, Body::empty());
            let h = r.headers_mut();
            if let Ok(allow) = HeaderValue::from_str(&web::allow_options(methods)) {
                h.insert(header::ALLOW, allow);
            }
            h.insert("accept-patch", HeaderValue::from_static(""));
            h.insert("accept-query", HeaderValue::from_static(""));
            r
        }
        Some(methods) => mvc_error(
            StatusCode::METHOD_NOT_ALLOWED,
            &[("allow", &web::allow_405(methods))],
            caller,
            seen,
        ),
        None if options => mvc_error(
            StatusCode::NOT_FOUND,
            &[("allow", web::RESOURCE_ALLOW)],
            caller,
            seen,
        ),
        None => mvc_error(StatusCode::NOT_FOUND, &[], caller, seen),
    }
}

/// Spring Security's filter chain: `Err(response)` when the request stops there.
async fn filter(seen: &Seen) -> Result<Caller, Response> {
    if !state().config.security_enabled {
        return Ok(Caller::Anonymous);
    }
    let (path, authorization) = (seen.path.clone(), seen.authorization.clone());
    // Password hashes are slow on purpose: keep them off the async workers.
    let decision = tokio::task::spawn_blocking(move || {
        auth::decide(&state().accounts, &path, authorization.as_deref())
    })
    .await
    .unwrap_or(Decision::Unauthorized(auth::BAD_CREDENTIALS));
    match decision {
        Decision::Allow(caller) => Ok(caller),
        Decision::Unauthorized(message) => Err(unauthorized(message, SECURITY_HEADERS)),
        Decision::Forbidden => Err(forbidden(seen)),
    }
}

/// `route` is the route as wired (`GET /users/{id}`, or `*`), `params` its path parameters.
pub async fn handle(route: &str, params: HashMap<String, String>, req: Request) -> Response {
    let seen = Seen::of(&req);
    let mut response = routed(route, params, req, &seen).await;
    if !response.headers().contains_key(header::ALLOW) {
        response.extensions_mut().insert(crate::jetty::NoAllow);
    }
    // A body Spring's message converters wrote (JSON, bytes; never Jetty's error pages) gets
    // its reflected-file-download guard, unless the status is 1xx or 3xx.
    let status = response.status().as_u16();
    let converted = response.extensions().get::<NotConverted>().is_none()
        && response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|ct| ct.as_bytes().starts_with(b"application/"));
    if converted && !(status < 200 || (300..400).contains(&status)) && media::rfd_unsafe(&seen.path)
    {
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("inline;filename=f.txt"),
        );
    }
    response
}

async fn routed(
    route: &str,
    params: HashMap<String, String>,
    req: Request,
    seen: &Seen,
) -> Response {
    // StrictHttpFirewall checks a header value when it is read: Authorization before
    // authentication, the others once the request is authorized.
    let bad = |v: &HeaderValue| !web::header_value_ok(v.as_bytes());
    if req.headers().get_all(header::AUTHORIZATION).iter().any(bad) {
        return mvc_error(StatusCode::BAD_REQUEST, &[], &Caller::Anonymous, seen);
    }
    let caller = match filter(seen).await {
        Ok(caller) => caller,
        Err(denied) => return denied,
    };
    if req.headers().values().any(bad) {
        return mvc_error(StatusCode::BAD_REQUEST, &[], &caller, seen);
    }
    let body = req.into_body();
    let (form, body) = match seen.content_type.as_deref() {
        Some(ct)
            if ct
                .get(..10)
                .is_some_and(|p| p.eq_ignore_ascii_case("multipart/")) =>
        {
            match r::parse_form(ct, body).await {
                Ok(form) => (Some(form), Body::empty()),
                Err(()) => return mvc_error(StatusCode::BAD_REQUEST, &[], &caller, seen),
            }
        }
        _ => (None, body),
    };
    if let Some(response) = packages::handle(route, &params, seen, &caller, form.as_ref()).await {
        return response;
    }
    if let Some(response) = r::handle(route, &params, seen, &caller, form, body).await {
        return response;
    }
    match route {
        // ServiceController.home / info: NodeProperties.asJSON, `produces = application/json`.
        "GET /" | "GET /_info" => {
            let negotiated = media::negotiate(
                seen.accept.as_deref(),
                &["application/json"],
                media::Body::Text,
            );
            match negotiated {
                Ok(ct) => respond(
                    StatusCode::OK,
                    SECURITY_HEADERS,
                    Some(&jetty_content_type(&ct)),
                    state().config.node.as_json(),
                ),
                Err(media::Negotiation::NotWritable) => {
                    mvc_error(StatusCode::INTERNAL_SERVER_ERROR, &[], &caller, seen)
                }
                Err(_) => not_mapped("application/json", &caller, seen),
            }
        }
        // ServiceController.check: 204 when Rserve answers, else 503.
        "GET /_check" => {
            let status = match blocking(rserver::is_alive).await {
                Ok(true) => StatusCode::NO_CONTENT,
                Ok(false) => StatusCode::SERVICE_UNAVAILABLE,
                Err(message) => {
                    return error_message(
                        400,
                        "NumberFormatException",
                        Some(message),
                        &caller,
                        seen,
                    );
                }
            };
            respond(status, SECURITY_HEADERS, None, Body::empty())
        }
        "GET /rserver" => server_info(blocking(rserver::info).await, &caller, seen),
        "PUT /rserver" => {
            let info = blocking(|| {
                if !rserver::is_running() {
                    rserver::start();
                }
                rserver::info()
            })
            .await;
            server_info(info, &caller, seen)
        }
        "DELETE /rserver" => {
            let info = blocking(|| {
                rserver::stop();
                rserver::info()
            })
            .await;
            server_info(info, &caller, seen)
        }
        // `produces = text/plain`, `limit` defaults to 1000; each line ends with a newline.
        "GET /rserver/_log" => {
            // The handler sets its Content-Type itself: only the mapping checks `Accept`.
            if produces(seen, "text/plain").is_err() {
                return not_mapped("text/plain", &caller, seen);
            }
            let params = match query_params(seen) {
                Ok(params) => params,
                Err((key, message)) => {
                    return error_message(400, key, Some(message), &caller, seen);
                }
            };
            let values: Vec<String> = params
                .into_iter()
                .filter(|(k, _)| k == "limit")
                .map(|(_, v)| v)
                .collect();
            let limit = match int_param(&values, 1000) {
                Ok(limit) => limit,
                Err(message) => {
                    return error_message(
                        400,
                        "NumberFormatException",
                        Some(message),
                        &caller,
                        seen,
                    );
                }
            };
            match blocking(move || rserver::tail_log(limit)).await {
                Ok(lines) => {
                    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
                    respond(StatusCode::OK, SECURITY_HEADERS, Some("text/plain"), body)
                }
                Err(_) => mvc_error(StatusCode::INTERNAL_SERVER_ERROR, &[], &caller, seen),
            }
        }
        // `produces = application/octet-stream`: R.version serialized.
        "GET /rserver/_version" => {
            if produces(seen, "application/octet-stream").is_err() {
                return not_mapped("application/octet-stream", &caller, seen);
            }
            match blocking(rserver::version_raw).await {
                Ok(bytes) => respond(
                    StatusCode::OK,
                    SECURITY_HEADERS,
                    Some("application/octet-stream"),
                    bytes,
                ),
                Err(e) => r_error(&e, &caller, seen),
            }
        }
        _ => dispatch(&caller, seen),
    }
}
