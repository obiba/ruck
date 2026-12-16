//! RServerPackagesController and RServerPackageController (`/rserver/packages`,
//! `/rserver/package/{name}`) over `ruck_core::packages`.

use std::collections::HashMap;

use axum::body::Body;
use axum::http::StatusCode;
use axum::response::Response;
use ruck_core::auth::{Caller, SECURITY_HEADERS};
use ruck_core::packages;
use ruck_core::rserver::ROpError;

use super::r::{Form, created, location, no_content, param, string_param};
use super::{
    Seen, blocking, jetty_content_type, mvc_error, not_mapped, not_negotiated, r_error, respond,
};
use ruck_core::media;

/// Two handlers per GET: the serialized R value (declared first) and JSON, which wins ties.
fn wants_json(seen: &Seen) -> Option<bool> {
    media::pick_handler(
        seen.accept.as_deref(),
        &["application/json", "application/octet-stream"],
    )
    .ok()
    .map(|i| i == 0)
}

fn octets(bytes: Vec<u8>) -> Response {
    respond(
        StatusCode::OK,
        SECURITY_HEADERS,
        Some("application/octet-stream"),
        bytes,
    )
}

/// A body written with `produces = application/json`: Jackson's (`Json`) or a String (`Text`).
fn json(body: String, kind: media::Body, caller: &Caller, seen: &Seen) -> Response {
    match media::negotiate(seen.accept.as_deref(), &["application/json"], kind) {
        Ok(ct) => respond(
            StatusCode::OK,
            SECURITY_HEADERS,
            Some(&jetty_content_type(&ct)),
            body,
        ),
        Err(e) => not_negotiated(e, "application/json", caller, seen),
    }
}

/// The routes this module answers; `None` for any other.
pub async fn handle(
    route: &str,
    params: &HashMap<String, String>,
    seen: &Seen,
    caller: &Caller,
    form: Option<&Form>,
) -> Option<Response> {
    let name = params.get("name").cloned().unwrap_or_default();
    // The 406's list follows the controller's method order, as the JVM reflects it.
    let refused = || {
        let types = if route == "GET /rserver/package/{name}" {
            "application/json, application/octet-stream"
        } else {
            "application/octet-stream, application/json"
        };
        not_mapped(types, caller, seen)
    };
    let result: Result<Response, ROpError> = match route {
        "GET /rserver/packages" => match wants_json(seen) {
            None => Ok(refused()),
            Some(true) => blocking(packages::installed_matrix).await.map(|m| {
                json(
                    serde_json::to_string(&m).unwrap_or_default(),
                    media::Body::Json,
                    caller,
                    seen,
                )
            }),
            Some(false) => blocking(packages::installed_raw).await.map(octets),
        },
        "GET /rserver/packages/_datashield" => match wants_json(seen) {
            None => Ok(refused()),
            Some(true) => blocking(packages::datashield_json)
                .await
                .map(|s| json(s.unwrap_or_default(), media::Body::Text, caller, seen)),
            Some(false) => blocking(packages::datashield_raw).await.map(octets),
        },
        "GET /rserver/package/{name}" => match wants_json(seen) {
            None => Ok(refused()),
            Some(true) => blocking(move || packages::description(&name))
                .await
                .map(|p| {
                    json(
                        serde_json::to_string(&p).unwrap_or_default(),
                        media::Body::Json,
                        caller,
                        seen,
                    )
                }),
            Some(false) => blocking(move || packages::description_raw(&name))
                .await
                .map(octets),
        },
        "DELETE /rserver/package/{name}" => {
            blocking(move || packages::remove(&name)).await;
            Ok(no_content())
        }
        "PUT /rserver/packages" => blocking(packages::update_all)
            .await
            .map(|()| respond(StatusCode::OK, SECURITY_HEADERS, None, Body::empty())),
        "POST /rserver/packages" => install(seen, caller, form).await,
        // `@RequestParam List<String> name`: one value is split on commas (each trimmed).
        "DELETE /rserver/packages" => match param(seen, form, "name") {
            Err(e) => Err(e),
            Ok(values) if values.is_empty() => {
                return Some(mvc_error(StatusCode::BAD_REQUEST, &[], caller, seen));
            }
            Ok(values) => {
                let names: Vec<String> = match values.as_slice() {
                    [one] if one.is_empty() => vec![],
                    [one] => one
                        .split(',')
                        .map(|n| ruck_core::java::trim(n).to_string())
                        .collect(),
                    _ => values,
                };
                blocking(move || names.iter().for_each(|n| packages::remove(n))).await;
                Ok(no_content())
            }
        },
        _ => return None,
    };
    Some(result.unwrap_or_else(|e| r_error(&e, caller, seen)))
}

async fn install(seen: &Seen, caller: &Caller, form: Option<&Form>) -> Result<Response, ROpError> {
    let Some(name) = string_param(&param(seen, form, "name")?) else {
        return Ok(mvc_error(StatusCode::BAD_REQUEST, &[], caller, seen));
    };
    let git_ref = string_param(&param(seen, form, "ref")?);
    let manager = string_param(&param(seen, form, "manager")?)
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "cran".into());
    let path = format!("/rserver/package/{}", ruck_core::java::uri_path(&name));
    blocking(move || packages::install(&name, git_ref.as_deref(), &manager)).await?;
    let empty = respond(StatusCode::OK, SECURITY_HEADERS, None, Body::empty());
    Ok(created(location(seen, &path)?, empty))
}
