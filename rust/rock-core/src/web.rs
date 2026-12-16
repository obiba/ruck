//! What Jetty 12.1 and Spring check before a request reaches Rock's controllers: Jetty's URI
//! compliance (`HttpURI`, mode RFC3986) and `Host` parsing (`HostPort`), Spring Security's
//! `StrictHttpFirewall`, Spring MVC's dispatch (404, 405, OPTIONS) and Spring Boot's `/error`
//! bodies when security is off.

/// Why Jetty refuses a request target before any handler runs.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// A parse failure (`%00`, a bad escape): Jetty's "Bad Request" page for `/badMessage`.
    BadMessage,
    /// URI compliance violations, as Jetty lists them (enum order, `, `-joined).
    Violations(String),
}

/// `UriCompliance.Violation` in declaration order (the order Jetty lists them in).
const SEGMENT: usize = 0;
const EMPTY_SEGMENT: usize = 1;
const SEPARATOR: usize = 2;
const PARAMETER: usize = 3;
const ENCODING: usize = 4;
const UTF16: usize = 5;
const BAD_UTF8: usize = 6;
const SUSPICIOUS: usize = 7;
const ILLEGAL: usize = 8;
const FRAGMENT: usize = 9;
const DESCRIPTIONS: [&str; 10] = [
    "Ambiguous URI path segment",
    "Ambiguous URI empty segment",
    "Ambiguous URI path separator",
    "Ambiguous URI path parameter",
    "Ambiguous URI path encoding",
    "UTF-16 encoding",
    "Bad UTF-8 encoding",
    "Suspicious Path Character",
    "Illegal Path Character",
    "Fragment",
];

fn path_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"-._~%!$&'()*+,;=:@".contains(&c)
}

fn suspicious(c: u32) -> bool {
    c <= 0x1F || c == 0x7F || c == u32::from(b'\\')
}

/// Jetty's `HttpURI.Mutable.parse(State.PATH, …)` on an origin-form target (`/path?query`),
/// then its canonical-path decoding (bad UTF-8). Characters are Latin-1 bytes, as Jetty reads
/// the request line.
pub fn uri_check(target: &[u8]) -> Result<(), Refused> {
    let mut found = [false; 10];
    let (mut segment, mut encoded, mut dot, mut empty) = (0usize, false, false, false);
    let (mut pending, mut utf16, mut value) = (0u32, false, 0u32);
    let mut in_param = false;
    let mut path_end = target.len();
    let ambiguous = |s: &[u8]| -> Option<bool> {
        let s = s.to_ascii_lowercase();
        let s = std::str::from_utf8(&s).ok()?;
        match s {
            "." | ".." => Some(false),
            "%2e" | "%u002e" | ".%2e" | ".%u002e" | "%2e." | "%2e%2e" | "%2e%u002e" | "%u002e."
            | "%u002e%2e" | "%u002e%u002e" => Some(true),
            _ => None,
        }
    };
    // checkSegment(uri, dotOrEncoded, segment, end, param)
    let check =
        |found: &mut [bool; 10], empty: &mut bool, d: bool, seg: usize, end: usize, param: bool| {
            if *empty {
                found[EMPTY_SEGMENT] = true;
            }
            if end == seg {
                if end >= target.len() || b"#?".contains(&target[end]) {
                    return;
                }
                if seg == 0 {
                    found[EMPTY_SEGMENT] = true;
                    return;
                }
                if !*empty {
                    *empty = true;
                    return;
                }
            }
            if let Some(always) = d.then(|| ambiguous(&target[seg..end])).flatten() {
                found[SEGMENT] |= always;
                found[PARAMETER] |= param;
            }
        };
    let mut i = 0;
    while i < target.len() {
        let c = target[i];
        if in_param {
            match c {
                b'?' => {
                    path_end = i;
                    break;
                }
                b'#' => {
                    path_end = i;
                    found[FRAGMENT] = true;
                    break;
                }
                b'/' => {
                    encoded = true;
                    segment = i + 1;
                    in_param = false;
                }
                _ => {}
            }
        } else if pending > 0 {
            if pending == 2 && c == b'u' && !utf16 {
                found[UTF16] = true;
                utf16 = true;
                pending = 4;
                i += 1;
                continue;
            }
            // TypeUtil.convertHexDigit: a non-hex digit throws (a bad message).
            let digit = (c as char).to_digit(16).ok_or(Refused::BadMessage)?;
            value = (value << 4) + digit;
            pending -= 1;
            if pending == 0 {
                match value {
                    0 => return Err(Refused::BadMessage),
                    0x2F => found[SEPARATOR] = true,
                    0x25 => found[ENCODING] = true,
                    v if v < 128 && suspicious(v) => found[SUSPICIOUS] = true,
                    _ => {}
                }
            }
        } else {
            match c {
                b';' => {
                    check(&mut found, &mut empty, dot || encoded, segment, i, true);
                    in_param = true;
                }
                b'?' | b'#' => {
                    check(&mut found, &mut empty, dot || encoded, segment, i, false);
                    found[FRAGMENT] |= c == b'#';
                    path_end = i;
                    break;
                }
                b'/' => {
                    if i != 0 {
                        check(&mut found, &mut empty, dot || encoded, segment, i, false);
                    }
                    segment = i + 1;
                }
                b'.' => dot |= segment == i,
                b'%' => {
                    encoded = true;
                    utf16 = false;
                    pending = 2;
                    value = 0;
                }
                c => {
                    found[ILLEGAL] |= c >= 128 || !path_char(c);
                    found[SUSPICIOUS] |= suspicious(c.into());
                }
            }
        }
        i += 1;
    }
    if i == target.len() && !in_param {
        check(
            &mut found,
            &mut empty,
            dot || encoded,
            segment,
            target.len(),
            false,
        );
    }
    if pending > 0 {
        // ponytail: a truncated escape fails Jetty's canonical-path decoding ("Bad URI").
        return Err(Refused::BadMessage);
    }
    if encoded || dot {
        let decoded = decode(&target[..path_end]);
        // URIUtil.canonicalPath returns null for a path that climbs above the root ("Bad URI").
        let lossy = decoded
            .clone()
            .unwrap_or_else(|| String::from_utf8_lossy(&target[..path_end]).into_owned());
        let mut depth = 0usize;
        for segment in lossy.split('/').skip(1) {
            match segment {
                ".." if depth == 0 => return Err(Refused::BadMessage),
                ".." => depth -= 1,
                "." => {}
                _ => depth += 1,
            }
        }
        found[BAD_UTF8] |= decoded.is_none();
    }
    let listed: Vec<&str> = (0..10)
        .filter(|v| found[*v])
        .map(|v| DESCRIPTIONS[v])
        .collect();
    if listed.is_empty() {
        Ok(())
    } else {
        Err(Refused::Violations(listed.join(", ")))
    }
}

/// A path's `%XX` (and `%uXXXX`) escapes decoded, as UTF-8; `None` when it is not UTF-8.
fn decode(path: &[u8]) -> Option<String> {
    let mut out = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        let hex = |s: &[u8]| u32::from_str_radix(std::str::from_utf8(s).ok()?, 16).ok();
        if path[i] == b'%' && path.get(i + 1) == Some(&b'u') {
            // A lone surrogate is Jetty's UTF-16 violation only, decoded as U+FFFD.
            let c = char::from_u32(hex(path.get(i + 2..i + 6)?)?).unwrap_or('\u{FFFD}');
            out.extend_from_slice(c.to_string().as_bytes());
            i += 6;
        } else if path[i] == b'%' {
            out.push(hex(path.get(i + 1..i + 3)?)? as u8);
            i += 3;
        } else {
            out.push(path[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Spring's path matching decodes the path: escapes of unreserved characters are decoded
/// before routing and authorization (the others only occur inside path parameters, which the
/// routes decode; Jetty and the firewall refuse `%2F`, `%25`, `%2E`, `%3B`).
pub fn routing_path(path: &str) -> String {
    let b = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    let mut i = 0;
    while i < b.len() {
        let decoded = (b[i] == b'%')
            .then(|| path.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .filter(|c| c.is_ascii_alphanumeric() || b"-._~".contains(c));
        match decoded {
            Some(c) => {
                out.push(c as char);
                i += 3;
            }
            None => {
                out.push(b[i] as char);
                i += 1;
            }
        }
    }
    out
}

/// StrictHttpFirewall's header value rule (Latin-1 as Jetty reads it): assigned characters,
/// no ISO control but tab.
pub fn header_value_ok(value: &[u8]) -> bool {
    value
        .iter()
        .all(|b| *b == b'\t' || !(*b < 0x20 || (0x7F..=0x9F).contains(b)))
}

/// Jetty's `ComplianceUtils.authorityMatches`: the absolute-form authority against `Host`,
/// host names ignoring case, a missing port being the scheme's default.
pub fn authority_matches(authority: &str, host: &str, default_port: u16) -> bool {
    let split = |a: &str| -> (String, u16) {
        let (h, p) = match a.rfind(':') {
            Some(i) if !a[i..].contains(']') => (&a[..i], a[i + 1..].parse().ok()),
            _ => (a, None),
        };
        (h.to_ascii_lowercase(), p.unwrap_or(default_port))
    };
    split(authority) == split(host)
}

/// Jetty's `HostPort` (safe mode) on a `Host` value: false is a "Bad HostPort" 400.
pub fn host_ok(authority: &str) -> bool {
    // Integer.parseInt, then 1..=65535.
    let port_ok = |p: &str| {
        let digits = p.strip_prefix(['+', '-']).unwrap_or(p);
        !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && p.parse::<i32>().is_ok_and(|n| (1..=65535).contains(&n))
    };
    let v6 = |h: &str| h.parse::<std::net::Ipv6Addr>().is_ok();
    let reg_name = |h: &str| {
        let b = h.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let c = b[i];
            if c == b'%' {
                if !b
                    .get(i + 1..i + 3)
                    .is_some_and(|x| x.iter().all(u8::is_ascii_hexdigit))
                {
                    return false;
                }
                i += 3;
                continue;
            }
            if !(c.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=".contains(&c)) {
                return false;
            }
            i += 1;
        }
        true
    };
    if authority.is_empty() {
        return true;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let Some(close) = rest.rfind(']') else {
            return false;
        };
        return v6(&rest[..close])
            && match &rest[close + 1..] {
                "" => true,
                tail => tail.strip_prefix(':').is_some_and(port_ok),
            };
    }
    match (authority.find(':'), authority.rfind(':')) {
        (Some(a), Some(b)) if a != b => v6(authority),
        (Some(c), _) => {
            let host = &authority[..c];
            !host.trim().is_empty() && reg_name(host) && port_ok(&authority[c + 1..])
        }
        _ => !authority.trim().is_empty() && reg_name(authority),
    }
}

/// Spring Security's `StrictHttpFirewall` on the method and the raw request URI (path and
/// `;` parameters, no query): true when it rejects the request. Jetty has already refused
/// most of its blocklist (`//`, `%2F`, `%25`, `\`, controls).
pub fn firewall_rejects(method: &str, request_uri: &str) -> bool {
    const METHODS: [&str; 7] = ["DELETE", "GET", "HEAD", "OPTIONS", "PATCH", "POST", "PUT"];
    if !METHODS.contains(&method) {
        return true;
    }
    let lower = request_uri.to_ascii_lowercase();
    const ENCODED: [&str; 12] = [
        ";", "%3b", "%2f", "//", "\\", "%5c", "\0", "%00", "\n", "%0a", "\r", "%0d",
    ];
    if ENCODED.iter().any(|f| lower.contains(f)) || lower.contains("%25") || lower.contains("%2e") {
        return true;
    }
    // The servlet path: decoded, parameters removed.
    let servlet_path: String = request_uri
        .split('/')
        .map(|s| s.split(';').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("/");
    let decoded = decode(servlet_path.as_bytes())
        .unwrap_or_else(|| String::from_utf8_lossy(servlet_path.as_bytes()).into_owned());
    const DECODED: [&str; 9] = [
        ";", "//", "\\", "\0", "\n", "\r", "%", "\u{2028}", "\u{2029}",
    ];
    if DECODED.iter().any(|f| decoded.contains(f)) {
        return true;
    }
    // isNormalized: no `.` or `..` segment; then only printable ASCII.
    let not_normalized = |p: &str| p.split('/').skip(1).any(|s| s == "." || s == "..");
    not_normalized(request_uri)
        || not_normalized(&decoded)
        || !request_uri.bytes().all(|b| (0x20..=0x7E).contains(&b))
}

/// The route Spring MVC maps a path to, and the methods its handlers declare, in the order
/// this JVM reflected them (it changes between starts; the cases normalize it).
pub fn mapped_methods(path: &str) -> Option<&'static [&'static str]> {
    const ROUTES: &[(&str, &[&str])] = &[
        ("/", &["GET"]),
        ("/_check", &["GET"]),
        ("/_info", &["GET"]),
        ("/rserver", &["PUT", "DELETE", "GET"]),
        ("/rserver/_log", &["GET"]),
        ("/rserver/_version", &["GET"]),
        ("/rserver/packages", &["GET", "PUT", "DELETE", "POST"]),
        ("/rserver/packages/_datashield", &["GET"]),
        ("/rserver/package/{}", &["DELETE", "GET"]),
        ("/r/sessions", &["POST", "DELETE", "GET"]),
        ("/r/session/{}", &["GET", "DELETE"]),
        ("/r/session/{}/_assign", &["POST"]),
        ("/r/session/{}/_eval", &["POST"]),
        ("/r/session/{}/_upload", &["POST"]),
        ("/r/session/{}/_download", &["GET"]),
        ("/r/session/{}/commands", &["GET"]),
        ("/r/session/{}/command/{}", &["GET", "DELETE"]),
        ("/r/session/{}/command/{}/result", &["GET"]),
    ];
    let segments: Vec<&str> = path.split('/').collect();
    ROUTES.iter().find_map(|(route, methods)| {
        let parts: Vec<&str> = route.split('/').collect();
        let same = parts.len() == segments.len()
            && parts
                .iter()
                .zip(&segments)
                .all(|(p, s)| if *p == "{}" { !s.is_empty() } else { p == s });
        same.then_some(*methods)
    })
}

/// `Allow` on a 405: the declared methods, `, `-joined.
pub fn allow_405(methods: &[&str]) -> String {
    methods.join(", ")
}

/// `Allow` on an OPTIONS answer: the declared methods with HEAD after GET, then OPTIONS.
pub fn allow_options(methods: &[&str]) -> String {
    let mut out = vec![];
    for m in methods {
        out.push(*m);
        if *m == "GET" {
            out.push("HEAD");
        }
    }
    out.push("OPTIONS");
    out.join(",")
}

/// `Allow` on an OPTIONS request no controller maps (Spring's static resource handler).
pub const RESOURCE_ALLOW: &str = "GET, HEAD, PATCH, POST, PUT, DELETE, TRACE, OPTIONS";

/// Spring Boot's `/error` JSON (DefaultErrorAttributes); `timestamp` in UTC, milliseconds.
pub fn boot_error_json(status: u16, reason: &str, path: &str, timestamp: &str) -> String {
    let quote = |s: &str| serde_json::Value::from(s).to_string();
    format!(
        "{{\"timestamp\":{},\"status\":{status},\"error\":{},\"path\":{}}}",
        quote(timestamp),
        quote(reason),
        quote(path)
    )
}

/// Whether BasicErrorController's HTML handler takes the request: `Accept` names `text/html`
/// or `text/*` (with a quality above 0); no `Accept`, or `*/*`, gets the JSON one.
pub fn wants_whitelabel(accept: Option<&str>) -> bool {
    accept.is_some_and(|a| {
        a.split(',').any(|m| {
            let mut parts = m.split(';');
            let t = crate::java::trim(parts.next().unwrap_or("")).to_ascii_lowercase();
            let q = parts
                .filter_map(|p| crate::java::trim(p).strip_prefix("q="))
                .find_map(|q| crate::java::trim(q).parse::<f32>().ok())
                .unwrap_or(1.0);
            q > 0.0 && (t == "text/html" || t == "text/*")
        })
    })
}

/// Spring Boot's Whitelabel page; `created` is `java.util.Date.toString()` in the local zone.
pub fn whitelabel(status: u16, reason: &str, created: &str) -> String {
    format!(
        "<html><body><h1>Whitelabel Error Page</h1><p>This application has no explicit mapping for /error, so you are seeing this as a fallback.</p><div id='created'>{created}</div><div>There was an unexpected error (type={reason}, status={status}).</div></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Result<(), Refused> {
        uri_check(s.as_bytes())
    }

    fn msg(s: &str) -> Result<(), Refused> {
        Err(Refused::Violations(s.to_string()))
    }

    #[test]
    fn uri_as_jetty_probed() {
        // Probed on Rock (Jetty 12.1.15).
        assert_eq!(v("/rserver"), Ok(()));
        assert_eq!(v("/rserver/package/a%2Eexe"), Ok(()));
        assert_eq!(v("/rserver/package/a%3Bb"), Ok(()));
        assert_eq!(v("/rserver/package/a%7Bb"), Ok(()));
        assert_eq!(v("/rserver/package/%C2%85"), Ok(()));
        assert_eq!(v("/./rserver"), Ok(()));
        assert_eq!(v("/rserver/x/.."), Ok(()));
        assert_eq!(v("/rserver;x=1"), Ok(()));
        assert_eq!(v("/x/a%2e"), Ok(()));
        assert_eq!(v("/r/sessions/"), Ok(()));
        assert_eq!(v("/rserver?x=%00"), Ok(()));
        assert_eq!(v("/rserver?q=<>"), Ok(()));
        assert_eq!(v("//rserver"), msg("Ambiguous URI empty segment"));
        assert_eq!(v("/rserver//_log"), msg("Ambiguous URI empty segment"));
        assert_eq!(v("/rserver%2F_log"), msg("Ambiguous URI path separator"));
        assert_eq!(
            v("/rserver/package/a%25b"),
            msg("Ambiguous URI path encoding")
        );
        assert_eq!(
            v("/rserver/package/a%5Cb"),
            msg("Suspicious Path Character")
        );
        assert_eq!(
            v("/rserver/package/a%09b"),
            msg("Suspicious Path Character")
        );
        assert_eq!(
            v("/rserver/package/a%7Fb"),
            msg("Suspicious Path Character")
        );
        assert_eq!(
            v("/rserver/package/a\\b"),
            msg("Suspicious Path Character, Illegal Path Character")
        );
        assert_eq!(v("/rserver/package/a{b"), msg("Illegal Path Character"));
        assert_eq!(v("/rserver/package/a\"b"), msg("Illegal Path Character"));
        assert_eq!(
            uri_check(b"/rserver/package/\xe9"),
            msg("Illegal Path Character")
        );
        assert_eq!(v("/rserver/package/%2e"), msg("Ambiguous URI path segment"));
        assert_eq!(
            v("/rserver/%2e%2e/rserver"),
            msg("Ambiguous URI path segment")
        );
        assert_eq!(v("/x;a/%2e%2E"), msg("Ambiguous URI path segment"));
        assert_eq!(v("/x/.%2e/y"), msg("Ambiguous URI path segment"));
        assert_eq!(
            v("/x/%2e%2E;a"),
            msg("Ambiguous URI path segment, Ambiguous URI path parameter")
        );
        assert_eq!(v("/x/..;/y"), msg("Ambiguous URI path parameter"));
        assert_eq!(
            v("/a%2F%25%5C//b"),
            msg(
                "Ambiguous URI empty segment, Ambiguous URI path separator, Ambiguous URI path encoding, Suspicious Path Character"
            )
        );
        assert_eq!(
            v("/x/a%5c%2f"),
            msg("Ambiguous URI path separator, Suspicious Path Character")
        );
        assert_eq!(v("/rserver/package/a%C3b?x=1"), msg("Bad UTF-8 encoding"));
        assert_eq!(v("/rserver#frag"), msg("Fragment"));
        assert_eq!(v("//x?q=<>"), msg("Ambiguous URI empty segment"));
        assert_eq!(v("/rserver/package/a%00b"), Err(Refused::BadMessage));
        assert_eq!(v("/rserver/package/a%ZZb"), Err(Refused::BadMessage));
        // Review: paths above the root, lone surrogates.
        assert_eq!(v("/.."), Err(Refused::BadMessage));
        assert_eq!(v("/rserver/../.."), Err(Refused::BadMessage));
        assert_eq!(v("/.%2e"), Err(Refused::BadMessage));
        assert_eq!(v("/a/%uD800"), msg("UTF-16 encoding"));
    }

    #[test]
    fn host_as_jetty_probed() {
        for ok in [
            "localhost",
            "a_b",
            "a..b",
            "rock-1:8085",
            "[::1]:8085",
            "[::1]",
            "127.0.0.1:1",
        ] {
            assert!(host_ok(ok), "{ok}");
        }
        for bad in [
            "a:x", "a:99999", "[::1", "a:0", "a:", ":80", "a b", "[::1]x", "[zz]",
        ] {
            assert!(!host_ok(bad), "{bad}");
        }
    }

    #[test]
    fn firewall_as_spring_probed() {
        for rejected in [
            "/./rserver",
            "/rserver/./_log",
            "/rserver/../rserver",
            "/rserver/x/..",
            "/rserver/.",
            "/rserver;x=1",
            "/rserver/_log;x",
            "/rserver/package/a%2Eexe",
            "/rserver/package/a%2eexe",
            "/rserver/package/a%3Bb",
            "/rserver/package/a%3bb",
            "/rserver/package/a.b;x=1",
            "/rserver/package/%E2%80%A8",
            "/x/a%2e",
        ] {
            assert!(firewall_rejects("GET", rejected), "{rejected}");
        }
        for passed in [
            "/rserver",
            "/rserver/package/a.",
            "/rserver/package/%C2%85",
            "/r/sessions/",
            "/nothing",
        ] {
            assert!(!firewall_rejects("GET", passed), "{passed}");
        }
        assert!(firewall_rejects("TRACE", "/"));
        assert!(firewall_rejects("FOO", "/"));
        assert!(!firewall_rejects("PATCH", "/rserver"));
    }

    #[test]
    fn boot_error_as_spring_probed() {
        assert_eq!(
            boot_error_json(404, "Not Found", "/a\"b", "2026-12-16T10:59:44.272Z"),
            r#"{"timestamp":"2026-12-16T10:59:44.272Z","status":404,"error":"Not Found","path":"/a\"b"}"#
        );
        for (accept, html) in [
            (None, false),
            (Some("*/*"), false),
            (Some("application/*"), false),
            (Some("text/html"), true),
            (Some("text/*"), true),
            (Some("text/html;q=0.5, application/json"), true),
            (Some("text/html;q=0"), false),
        ] {
            assert_eq!(wants_whitelabel(accept), html, "{accept:?}");
        }
    }

    #[test]
    fn decoding_and_headers_as_spring() {
        assert_eq!(routing_path("/_inf%6F"), "/_info");
        assert_eq!(routing_path("/%5Fcheck"), "/_check");
        assert_eq!(
            routing_path("/rserver/package/a%20b%C3%A9"),
            "/rserver/package/a%20b%C3%A9"
        );
        assert_eq!(routing_path("/a%2"), "/a%2");
        assert!(header_value_ok(b"a\tb \xe9\xff"));
        assert!(!header_value_ok(b"a\x85"));
        assert!(!header_value_ok(b"a\x01"));
        assert!(authority_matches("LOCALHOST", "localhost", 80));
        assert!(authority_matches("localhost:80", "localhost", 80));
        assert!(!authority_matches("other:1", "localhost", 80));
    }

    #[test]
    fn dispatch_as_spring() {
        assert_eq!(
            mapped_methods("/rserver/package/x"),
            Some(&["DELETE", "GET"][..])
        );
        assert_eq!(mapped_methods("/r/sessions/"), None);
        assert_eq!(mapped_methods("/rserver/package/"), None);
        assert_eq!(allow_options(&["GET", "DELETE"]), "GET,HEAD,DELETE,OPTIONS");
        assert_eq!(allow_options(&["POST"]), "POST,OPTIONS");
        assert_eq!(allow_405(&["PUT", "DELETE", "GET"]), "PUT, DELETE, GET");
    }
}
