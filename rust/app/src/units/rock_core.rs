//! Glue from the front door to `rock-core`: the security filter chain, then the route.

use std::collections::HashMap;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use rock_core::auth::{self, Caller, Decision, ERROR_PAGE_HEADERS, SECURITY_HEADERS};
use rock_core::state;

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
        let path = req.uri().path_and_query().map_or("/", |p| p.as_str());
        Seen {
            method: req.method().to_string(),
            path: req.uri().path().to_string(),
            authorization: h.get(header::AUTHORIZATION).map(|v| v.as_bytes().to_vec()),
            accept: h
                .get(header::ACCEPT)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string),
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
    r
}

fn forbidden(seen: &Seen) -> Response {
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

/// Whether `Accept` lets a `produces = "application/json"` handler answer (Spring's
/// ProducesRequestCondition): no header, `*/*`, `application/*`, `application/json`.
fn accepts_json(accept: Option<&str>) -> bool {
    let Some(accept) = accept.filter(|a| !a.trim().is_empty()) else {
        return true;
    };
    accept.split(',').any(|m| {
        let t = m
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        matches!(
            t.as_str(),
            "*/*" | "*" | "application/*" | "application/json" | "application/*+json"
        )
    })
}

/// A Spring MVC error (406, 404…) is forwarded to `/error`, which the security rules deny:
/// anonymous callers get a 401, authenticated ones Jetty's 403 page (research 4.3). The headers
/// the MVC error set (a 406's `Accept`) stay.
fn mvc_error(
    status: StatusCode,
    extra: &[(&'static str, &'static str)],
    caller: &Caller,
    seen: &Seen,
) -> Response {
    let mut r = if !state().config.security_enabled {
        respond(status, ERROR_PAGE_HEADERS, None, Body::empty())
    } else {
        match caller {
            Caller::Anonymous => unauthorized(auth::FULL_AUTH, ERROR_PAGE_HEADERS),
            Caller::Authenticated { .. } => forbidden(seen),
        }
    };
    for (k, v) in extra {
        r.headers_mut().insert(*k, HeaderValue::from_static(v));
    }
    r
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
pub async fn handle(route: &str, _params: HashMap<String, String>, req: Request) -> Response {
    let seen = Seen::of(&req);
    let caller = match filter(&seen).await {
        Ok(caller) => caller,
        Err(denied) => return denied,
    };
    match route {
        // ServiceController.home / info: NodeProperties.asJSON, `produces = application/json`.
        "GET /" | "GET /_info" if !accepts_json(seen.accept.as_deref()) => mvc_error(
            StatusCode::NOT_ACCEPTABLE,
            &[("accept", "application/json")],
            &caller,
            &seen,
        ),
        "GET /" | "GET /_info" => respond(
            StatusCode::OK,
            SECURITY_HEADERS,
            Some("application/json"),
            state().config.node.as_json(),
        ),
        _ => mvc_error(StatusCode::NOT_FOUND, &[], &caller, &seen),
    }
}
