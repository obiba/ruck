//! What Jetty and Spring Security's firewall refuse before Spring MVC sees a request, and Spring
//! Boot's `/error` answers when security is off (`rock_core::web` holds the rules).

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, Version, header};
use axum::middleware::Next;
use axum::response::Response;
use rock_core::{auth, media, state, web};

/// A Jetty error page: Jetty's own headers only (the request never reached Spring).
fn jetty_page(status: StatusCode, message: &str, req: &Request, url: &str) -> Response {
    let accept = req
        .headers()
        .get(header::ACCEPT)
        .map(|v| v.as_bytes().iter().map(|b| *b as char).collect::<String>());
    let page = auth::error_page(
        status.as_u16(),
        message,
        req.method().as_str(),
        accept.as_deref(),
        url,
    );
    let mut r = Response::new(Body::empty());
    if let Some((ct, body)) = page {
        r = Response::new(Body::from(body));
        r.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
    }
    *r.status_mut() = status;
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("must-revalidate,no-cache,no-store"),
    );
    r
}

/// Spring Boot's `/error` (BasicErrorController) with security off: the Whitelabel page when
/// `Accept` takes HTML, else the JSON error attributes, else no body.
pub fn boot_error(
    status: StatusCode,
    accept: Option<&str>,
    path: &str,
    headers: &[(&'static str, &'static str)],
) -> Response {
    let reason = status.canonical_reason().unwrap_or("");
    let (ct, body) = if web::wants_whitelabel(accept) {
        let created = jiff::ZonedDateTime::now()
            .strftime("%a %b %d %H:%M:%S %Z %Y")
            .to_string();
        (
            Some("text/html;charset=utf-8"),
            web::whitelabel(status.as_u16(), reason, &created),
        )
    } else if media::negotiate(accept, &[], media::Body::Json).is_ok() {
        (
            Some("application/json"),
            web::boot_error_json(
                status.as_u16(),
                reason,
                path,
                &jiff::Timestamp::now()
                    .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
                    .to_string(),
            ),
        )
    } else {
        (None, String::new())
    };
    let mut r = Response::new(Body::from(body));
    *r.status_mut() = status;
    let h = r.headers_mut();
    for (k, v) in headers {
        h.insert(*k, HeaderValue::from_static(v));
    }
    if let Some(ct) = ct {
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
        if ct.starts_with("text/html") {
            h.insert(header::CONTENT_LANGUAGE, HeaderValue::from_static("en-US"));
        }
    }
    r
}

/// Jetty's request checks (Host, URI compliance), then Spring Security's firewall.
pub async fn guard(req: Request, next: Next) -> Response {
    let target = req
        .uri()
        .path_and_query()
        .map_or("/", |p| p.as_str())
        .to_string();
    let host = req
        .headers()
        .get(header::HOST)
        .map(|v| v.as_bytes().iter().map(|b| *b as char).collect::<String>());
    if req.headers().get_all(header::HOST).iter().count() > 1 {
        return jetty_page(
            StatusCode::BAD_REQUEST,
            "Duplicate Host Header",
            &req,
            &target,
        );
    }
    let default_port = if req.uri().scheme_str() == Some("https") {
        443
    } else {
        80
    };
    match &host {
        Some(h) if h.trim().is_empty() => {
            return jetty_page(StatusCode::BAD_REQUEST, "Blank Host", &req, &target);
        }
        None if req.version() == Version::HTTP_11 => {
            return jetty_page(StatusCode::BAD_REQUEST, "No Host", &req, &target);
        }
        Some(h) if !web::host_ok(h) => {
            return jetty_page(StatusCode::BAD_REQUEST, "Bad HostPort", &req, &target);
        }
        _ => {}
    }
    if let Some(authority) = req.uri().authority() {
        let url = req.uri().to_string();
        if authority.as_str().contains('@') {
            return jetty_page(StatusCode::BAD_REQUEST, "Deprecated User Info", &req, &url);
        }
        let h = host.as_deref().unwrap_or("");
        if !web::authority_matches(authority.as_str(), h, default_port) {
            return jetty_page(StatusCode::BAD_REQUEST, "Authority!=Host", &req, &url);
        }
    }
    // `*` (asterisk-form): Jetty answers OPTIONS itself and refuses the rest.
    if target == "*" {
        if req.method() == axum::http::Method::OPTIONS {
            let mut r = Response::new(Body::empty());
            *r.status_mut() = StatusCode::NOT_FOUND;
            r.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("must-revalidate,no-cache,no-store"),
            );
            return r;
        }
        let url = format!("http://{}*", host.as_deref().unwrap_or(""));
        return jetty_page(StatusCode::BAD_REQUEST, "Bad URI path", &req, &url);
    }
    match web::uri_check(target.as_bytes()) {
        Ok(()) => {}
        Err(web::Refused::BadMessage) => {
            return jetty_page(StatusCode::BAD_REQUEST, "Bad Request", &req, "/badMessage");
        }
        Err(web::Refused::Violations(message)) => {
            let url = format!("http://{}{target}", host.as_deref().unwrap_or("localhost"));
            return jetty_page(StatusCode::BAD_REQUEST, &message, &req, &url);
        }
    }
    let path = req.uri().path().to_string();
    if web::firewall_rejects(req.method().as_str(), &path) {
        // The firewall's 400 goes to `/error` before any security header is written.
        const NO_HEADERS: &[(&str, &str)] = &[];
        let mut r = if state().config.security_enabled {
            let mut r = Response::new(Body::from(auth::unauthorized_body(auth::FULL_AUTH)));
            *r.status_mut() = StatusCode::UNAUTHORIZED;
            r.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static("Basic realm=\"RockRealm\""),
            );
            r.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            r
        } else {
            let accept = req
                .headers()
                .get(header::ACCEPT)
                .and_then(|v| v.to_str().ok());
            boot_error(StatusCode::BAD_REQUEST, accept, &path, NO_HEADERS)
        };
        r.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("must-revalidate,no-cache,no-store"),
        );
        return r;
    }
    // Spring matches routes and security rules on the decoded path; the raw target stays for
    // error pages and Spring Boot's `path`.
    let routing = web::routing_path(&path);
    let mut req = req;
    if routing != path {
        let query = req
            .uri()
            .query()
            .map(|q| format!("?{q}"))
            .unwrap_or_default();
        if let Ok(uri) = format!("{routing}{query}").parse() {
            req.extensions_mut().insert(RawTarget(target.clone()));
            *req.uri_mut() = uri;
        }
    }
    let mut r = next.run(req).await;
    // axum lists a path's methods in `Allow` when it falls back on another method; Spring does
    // not, unless the answer set its own.
    if r.extensions().get::<NoAllow>().is_some() {
        r.headers_mut().remove(header::ALLOW);
    }
    r
}

/// The request target as sent, when routing decoded it.
#[derive(Clone)]
pub struct RawTarget(pub String);

/// Marks an answer that carries no `Allow` header of its own.
#[derive(Clone, Copy)]
pub struct NoAllow;
