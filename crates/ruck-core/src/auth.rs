//! Rock's security (SecurityConfiguration.java, research/spring-auth-config.md §1-2, ADR-011/012):
//! HTTP Basic against the configured users, Spring's password encodings, route rules, and the
//! exact 401/403 answers Spring Security and Jetty give.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use subtle::ConstantTimeEq;

use crate::config::User;

/// A configured secret, checked at startup so a login never meets a malformed one.
#[derive(Debug, Clone)]
pub enum Secret {
    Noop(String),
    Bcrypt(String),
    /// 16-byte salt and 32-byte PBKDF2-HMAC-SHA256 key, 310000 iterations (Spring v5.8 defaults).
    Pbkdf2 {
        salt: Vec<u8>,
        key: Vec<u8>,
    },
    Scrypt {
        log_n: u8,
        r: u32,
        p: u32,
        salt: Vec<u8>,
        key: Vec<u8>,
    },
}

fn bcrypt_shape(h: &str) -> bool {
    // Spring's BCRYPT_PATTERN without the `$2$` branch (the bcrypt crate cannot read it).
    let b = h.as_bytes();
    b.len() == 60
        && h.starts_with("$2")
        && matches!(b[2], b'a' | b'b' | b'y')
        && b[3] == b'$'
        && b[4].is_ascii_digit()
        && b[5].is_ascii_digit()
        && matches!((b[4] - b'0') * 10 + (b[5] - b'0'), 4..=31)
        && b[6] == b'$'
        && b[7..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'.' || *c == b'/')
}

impl Secret {
    pub fn parse(user: &str, secret: &str) -> Result<Secret, String> {
        let bad = |what: &str| {
            format!("security.users: the secret of '{user}' is not a valid {what} hash")
        };
        let Some(rest) = secret.strip_prefix('{') else {
            return Ok(Secret::Noop(secret.to_string()));
        };
        let (id, encoded) = rest
            .split_once('}')
            .ok_or_else(|| format!("security.users: the secret of '{user}' has no closing '}}'"))?;
        match id {
            "noop" => Ok(Secret::Noop(encoded.to_string())),
            "bcrypt" if bcrypt_shape(encoded) => Ok(Secret::Bcrypt(encoded.to_string())),
            "bcrypt" => Err(bad("{bcrypt} ($2a$, $2b$ or $2y$)")),
            "pbkdf2" => {
                let bytes = hex::decode(encoded)
                    .ok()
                    .filter(|b| b.len() == 48)
                    .ok_or_else(|| bad("{pbkdf2} (96 hex digits)"))?;
                Ok(Secret::Pbkdf2 {
                    salt: bytes[..16].to_vec(),
                    key: bytes[16..].to_vec(),
                })
            }
            "scrypt" => {
                // `$<params hex>$<base64 salt>$<base64 key>`, params = log2(N) << 16 | r << 8 | p.
                let parts: Vec<&str> = encoded.split('$').collect();
                let [_, params, salt, key] = parts[..] else {
                    return Err(bad("{scrypt}"));
                };
                let params = u64::from_str_radix(params, 16).map_err(|_| bad("{scrypt}"))?;
                let (salt, key) = (
                    STANDARD.decode(salt).map_err(|_| bad("{scrypt}"))?,
                    STANDARD.decode(key).map_err(|_| bad("{scrypt}"))?,
                );
                let (log_n, r, p) = (
                    (params >> 16 & 0xffff) as u8,
                    (params >> 8 & 0xff) as u32,
                    (params & 0xff) as u32,
                );
                if key.len() != 32 || scrypt::Params::new(log_n, r, p).is_err() {
                    return Err(bad("{scrypt}"));
                }
                Ok(Secret::Scrypt {
                    log_n,
                    r,
                    p,
                    salt,
                    key,
                })
            }
            other => Err(format!(
                "security.users: the secret of '{user}' starts with an unknown encoding '{{{other}}}'"
            )),
        }
    }

    /// Spring's `matches`: an empty password never matches. Slow for bcrypt, pbkdf2 and scrypt:
    /// call it off the async runtime.
    pub fn matches(&self, raw: &str) -> bool {
        if raw.is_empty() {
            return false;
        }
        match self {
            Secret::Noop(s) => s.as_bytes().ct_eq(raw.as_bytes()).into(),
            // Truncates passwords past 72 bytes, as Spring's checkpw does.
            Secret::Bcrypt(h) => bcrypt::verify(raw, h).unwrap_or(false),
            Secret::Pbkdf2 { salt, key } => {
                let mut out = [0u8; 32];
                pbkdf2::pbkdf2_hmac::<sha2::Sha256>(raw.as_bytes(), salt, 310_000, &mut out);
                out.ct_eq(key.as_slice()).into()
            }
            Secret::Scrypt {
                log_n,
                r,
                p,
                salt,
                key,
            } => {
                let mut out = [0u8; 32];
                let Ok(params) = scrypt::Params::new(*log_n, *r, *p) else {
                    return false;
                };
                scrypt::scrypt(raw.as_bytes(), salt, &params, &mut out).is_ok()
                    && bool::from(out.ct_eq(key.as_slice()))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Administrator,
    Manager,
    User,
}

/// A configured user, ready for logins.
#[derive(Debug, Clone)]
pub struct Account {
    pub name: String,
    pub secret: Secret,
    pub roles: Vec<Role>,
}

/// The users Spring's InMemoryUserDetailsManager holds: names matched ignoring case; unknown role
/// names grant nothing.
#[derive(Debug, Clone, Default)]
pub struct Accounts(Vec<Account>);

impl Accounts {
    pub fn new(users: &[User]) -> Result<Accounts, String> {
        users
            .iter()
            .map(|u| {
                Ok(Account {
                    name: u.id.clone(),
                    secret: Secret::parse(&u.id, &u.secret)?,
                    roles: u
                        .roles
                        .iter()
                        .filter_map(|r| match r.to_uppercase().as_str() {
                            "ADMINISTRATOR" => Some(Role::Administrator),
                            "MANAGER" => Some(Role::Manager),
                            "USER" => Some(Role::User),
                            _ => None,
                        })
                        .collect(),
                })
            })
            .collect::<Result<_, String>>()
            .map(Accounts)
    }

    pub fn find(&self, name: &str) -> Option<&Account> {
        self.0
            .iter()
            .find(|a| a.name.to_lowercase() == name.to_lowercase())
    }
}

/// Spring Security's 401 messages (CustomBasicAuthenticationEntryPoint shows them).
pub const FULL_AUTH: &str = "Full authentication is required to access this resource";
pub const BAD_CREDENTIALS: &str = "Bad credentials";

/// Java's `Base64.getDecoder()`: padding optional, no whitespace, trailing bits ignored.
const JAVA_BASE64: base64::engine::GeneralPurpose = base64::engine::GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    base64::engine::GeneralPurposeConfig::new()
        .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// BasicAuthenticationConverter: `None` when there is no Basic header, `Err(message)` when it is
/// malformed. Jetty reads header bytes as ISO-8859-1, Spring trims (chars <= ' '), checks the
/// scheme ignoring case and decodes `substring(6)`, whatever the sixth character is.
pub fn parse_basic(header: Option<&[u8]>) -> Option<Result<(String, String), &'static str>> {
    let header = header?;
    let start = header.iter().position(|b| *b > b' ')?;
    let end = header.iter().rposition(|b| *b > b' ')? + 1;
    let header = &header[start..end];
    if header.len() < 5 || !header[..5].eq_ignore_ascii_case(b"basic") {
        return None;
    }
    if header.len() == 5 {
        return Some(Err("Empty basic authentication token"));
    }
    // A non-ASCII ISO-8859-1 char becomes two UTF-8 bytes, never base64.
    let token = &header[6..];
    let Ok(decoded) = JAVA_BASE64.decode(token) else {
        return Some(Err("Failed to decode basic authentication token"));
    };
    let text = String::from_utf8_lossy(&decoded);
    let Some((user, pass)) = text.split_once(':') else {
        return Some(Err("Invalid basic authentication token"));
    };
    Some(Ok((user.to_string(), pass.to_string())))
}

/// What a request's credentials amount to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    Anonymous,
    Authenticated { name: String, roles: Vec<Role> },
}

/// Authenticates the `Authorization` header: `Err(401 message)` when it is present and fails,
/// whatever the route (BasicAuthenticationFilter).
pub fn authenticate(accounts: &Accounts, header: Option<&[u8]>) -> Result<Caller, &'static str> {
    let Some(parsed) = parse_basic(header) else {
        return Ok(Caller::Anonymous);
    };
    let (name, pass) = parsed?;
    match accounts.find(&name) {
        Some(a) if a.secret.matches(&pass) => Ok(Caller::Authenticated {
            name: a.name.clone(),
            roles: a.roles.clone(),
        }),
        _ => Err(BAD_CREDENTIALS),
    }
}

/// SecurityConfiguration's request rules, first match wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    PermitAll,
    AnyOf(&'static [Role]),
    DenyAll,
}

pub fn rule(path: &str) -> Rule {
    use Role::*;
    let under = |prefix: &str| path == prefix || path.starts_with(&format!("{prefix}/"));
    if under("/rserver") {
        Rule::AnyOf(&[Administrator, Manager])
    } else if under("/r/sessions") {
        Rule::AnyOf(&[Administrator, Manager, User])
    } else if under("/r/session") {
        Rule::AnyOf(&[Administrator, User])
    } else if matches!(path, "/" | "/_check" | "/_info") {
        Rule::PermitAll
    } else {
        Rule::DenyAll
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow(Caller),
    /// 401 with this message.
    Unauthorized(&'static str),
    /// 403 Jetty page.
    Forbidden,
}

/// The whole filter chain for one request, security enabled.
pub fn decide(accounts: &Accounts, path: &str, header: Option<&[u8]>) -> Decision {
    let caller = match authenticate(accounts, header) {
        Ok(c) => c,
        Err(message) => return Decision::Unauthorized(message),
    };
    match (rule(path), &caller) {
        (Rule::PermitAll, _) => Decision::Allow(caller),
        (_, Caller::Anonymous) => Decision::Unauthorized(FULL_AUTH),
        (Rule::AnyOf(allowed), Caller::Authenticated { roles, .. })
            if roles.iter().any(|r| allowed.contains(r)) =>
        {
            Decision::Allow(caller)
        }
        _ => Decision::Forbidden,
    }
}

/// Spring Security's headers on every response.
pub const SECURITY_HEADERS: &[(&str, &str)] = &[
    ("X-Content-Type-Options", "nosniff"),
    ("X-XSS-Protection", "0"),
    (
        "Cache-Control",
        "no-cache, no-store, max-age=0, must-revalidate",
    ),
    ("Pragma", "no-cache"),
    ("Expires", "0"),
    ("X-Frame-Options", "DENY"),
];

/// Headers on a Jetty error page: Jetty rewrites Cache-Control and drops Expires.
pub const ERROR_PAGE_HEADERS: &[(&str, &str)] = &[
    ("X-Content-Type-Options", "nosniff"),
    ("X-XSS-Protection", "0"),
    ("Cache-Control", "must-revalidate,no-cache,no-store"),
    ("Pragma", "no-cache"),
    ("X-Frame-Options", "DENY"),
];

/// CustomBasicAuthenticationEntryPoint's body (println: trailing LF, message not escaped).
pub fn unauthorized_body(message: &str) -> String {
    format!("{{\"status\": \"401\", \"key\": \"UnAuthorized\", \"message\": \"{message}\"}}\n")
}

/// Jetty's `StringUtil.sanitizeXmlString`.
fn xml_escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&apos;".to_string(),
            c if (c as u32) < 0x20 && !matches!(c, '\n' | '\r' | '\t') => "?".to_string(),
            c => c.to_string(),
        })
        .collect()
}

fn json_escape(s: &str) -> String {
    let quoted = serde_json::to_string(s).unwrap_or_default();
    quoted[1..quoted.len() - 1].to_string()
}

#[derive(Clone, Copy)]
enum PageFormat {
    Html,
    Json,
    Text,
}

/// Jetty's ErrorHandler: the first `Accept` type, by quality then order, it can write.
fn page_format(accept: Option<&str>) -> Option<PageFormat> {
    let Some(accept) = accept.filter(|a| !crate::java::trim(a).is_empty()) else {
        return Some(PageFormat::Html);
    };
    let mut types: Vec<(f32, String)> = accept
        .split(',')
        .map(|m| {
            // Jetty's QuotedQualityCSV removes `q` only: a type with another parameter
            // matches no format.
            let mut t = String::new();
            let mut q = 1.0;
            for (i, p) in m.split(';').enumerate() {
                let p = crate::java::trim(p);
                match p.strip_prefix("q=") {
                    Some(v) if i > 0 => q = crate::java::trim(v).parse::<f32>().unwrap_or(1.0),
                    _ if i == 0 => t = p.to_ascii_lowercase(),
                    _ => t.push_str(&format!(";{p}")),
                }
            }
            (q, t)
        })
        .filter(|(q, _)| *q > 0.0)
        .collect();
    types.sort_by(|a, b| b.0.total_cmp(&a.0));
    types.iter().find_map(|(_, t)| match t.as_str() {
        "text/html" | "text/*" | "*/*" => Some(PageFormat::Html),
        "application/json" | "text/json" => Some(PageFormat::Json),
        "text/plain" => Some(PageFormat::Text),
        _ => None,
    })
}

/// Jetty's 403 error page for the request's method, `Accept` and full URL
/// (`scheme://host:port/path?query`): `None` when Jetty writes no body.
pub fn forbidden_page(
    method: &str,
    accept: Option<&str>,
    url: &str,
) -> Option<(&'static str, String)> {
    error_page(403, "Forbidden", method, accept, url)
}

/// Jetty's ErrorHandler page for `status` with `message` (also its reason in the title).
pub fn error_page(
    status: u16,
    message: &str,
    method: &str,
    accept: Option<&str>,
    url: &str,
) -> Option<(&'static str, String)> {
    if !matches!(method, "GET" | "POST" | "HEAD") {
        return None;
    }
    Some(match page_format(accept)? {
        PageFormat::Json => (
            "application/json",
            format!(
                "{{\n\"message\":\"{}\",\n\"url\":\"{}\",\n\"status\":\"{status}\"\n}}",
                json_escape(message),
                json_escape(url)
            ),
        ),
        PageFormat::Text => (
            "text/plain;charset=iso-8859-1",
            format!(
                "HTTP ERROR {status} {message}\nURI: {url}\nSTATUS: {status}\nMESSAGE: {message}\n"
            ),
        ),
        PageFormat::Html => {
            let (m, u) = (xml_escape(message), xml_escape(url));
            (
                "text/html;charset=iso-8859-1",
                format!(
                    "<html>\n<head>\n<meta http-equiv=\"Content-Type\" content=\"text/html;charset=ISO-8859-1\"/>\n<title>Error {status} {m}</title>\n</head>\n<body>\n<h2>HTTP ERROR {status} {m}</h2>\n<table>\n<tr><th>URI:</th><td>{u}</td></tr>\n<tr><th>STATUS:</th><td>{status}</td></tr>\n<tr><th>MESSAGE:</th><td>{m}</td></tr>\n</table>\n\n</body>\n</html>\n"
                ),
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made by Spring Security 7.2.0's encoders (research/spring-vectors/Vec.java).
    const EMOJI: &str = "péss wörd 😀";
    const VECTORS: &[(&str, &str)] = &[
        (
            "password",
            "{scrypt}$100801$mQj5p0cETTnjcTWvoiQV1w==$ovdz5B5o3a9QQbJuHM8U0FDtsxCYmv3rx2MmbZ+f9Rc=",
        ),
        (
            "password",
            "{pbkdf2}e44c23e14d88392ace97a4c27d11f5031d5779599f8703b6da9c38aa2b03ab693abc753e9e21da6c75ef0076db06ae52",
        ),
        (
            "password",
            "{bcrypt}$2a$10$pnpwD4DB/3U5hmb1h/HK0.KHQJXxkNCU7idpcXUPb9kAOQOXOfI7G",
        ),
        (
            EMOJI,
            "{scrypt}$100801$n4siIUWk8B9bp8RsAsGFNg==$guyeTIjJinP2UVLA4WPgrRKFYejJjBghz/ZwGfssBOU=",
        ),
        (
            EMOJI,
            "{pbkdf2}55d62a1f0c34ec923c849a073e9085cfd6cfac65a95dd9bb561ae4f7dde2e22a66981567bdb5e09b77bb51ba41139716",
        ),
        (
            EMOJI,
            "{bcrypt}$2a$10$vMb2kHA0h/kbT7cGkbE2z.pTJl.V8FppiLgbjYtLaGQeZZdw1D0N.",
        ),
        ("password", "password"),
        ("password", "{noop}password"),
    ];

    #[test]
    fn spring_hashes() {
        for (raw, stored) in VECTORS {
            let s = Secret::parse("u", stored).unwrap();
            assert!(s.matches(raw), "{stored}");
            assert!(!s.matches("passworD"), "{stored}");
            assert!(!s.matches(""), "{stored}");
        }
    }

    #[test]
    fn bcrypt_truncates_like_spring() {
        // Spring: matches("x" * 80, encode("x" * 72)) == true
        let s = Secret::parse(
            "u",
            "{bcrypt}$2a$10$Ajohwb7cW6suF0tsdO/1u.Y4.QLb1Pl3o8s9eLPi6vFy2XtEncyZ6",
        )
        .unwrap();
        assert!(s.matches(&"x".repeat(80)));
        assert!(s.matches(&"x".repeat(72)));
        assert!(!s.matches(&"x".repeat(71)));
    }

    #[test]
    fn malformed_secrets_fail_at_startup() {
        for bad in [
            "{bcrypt}$2x$10$Ajohwb7cW6suF0tsdO/1u.Y4.QLb1Pl3o8s9eLPi6vFy2XtEncyZ6",
            "{pbkdf2}abc",
            "{scrypt}$100801$x",
            "{sha256}x",
            "{abc",
        ] {
            assert!(Secret::parse("u", bad).is_err(), "{bad}");
        }
    }

    fn header(user: &str, pass: &str) -> Vec<u8> {
        format!("Basic {}", STANDARD.encode(format!("{user}:{pass}"))).into_bytes()
    }

    fn accounts() -> Accounts {
        let u = |id: &str, role: &str| User {
            id: id.into(),
            secret: "password".into(),
            roles: vec![role.into()],
        };
        Accounts::new(&[
            u("administrator", "administrator"),
            u("manager", "manager"),
            u("user", "user"),
        ])
        .unwrap()
    }

    #[test]
    fn decisions_match_recorded_cases() {
        let a = accounts();
        let admin = header("administrator", "password");
        assert_eq!(
            decide(&a, "/rserver", None),
            Decision::Unauthorized(FULL_AUTH)
        );
        assert_eq!(
            decide(&a, "/rserver", Some(&header("administrator", "wrong"))),
            Decision::Unauthorized(BAD_CREDENTIALS)
        );
        assert_eq!(
            decide(&a, "/rserver", Some(&header("nobody", "x"))),
            Decision::Unauthorized(BAD_CREDENTIALS)
        );
        assert_eq!(
            decide(&a, "/rserver", Some(&header("user", "password"))),
            Decision::Forbidden
        );
        assert!(matches!(
            decide(
                &a,
                "/rserver/packages",
                Some(&header("MANAGER", "password"))
            ),
            Decision::Allow(_)
        ));
        assert_eq!(
            decide(
                &a,
                "/r/session/x/_eval",
                Some(&header("manager", "password"))
            ),
            Decision::Forbidden
        );
        assert_eq!(decide(&a, "/nothing", Some(&admin)), Decision::Forbidden);
        assert_eq!(
            decide(&a, "/nothing", None),
            Decision::Unauthorized(FULL_AUTH)
        );
        assert!(matches!(
            decide(&a, "/_check", None),
            Decision::Allow(Caller::Anonymous)
        ));
        assert_eq!(
            decide(&a, "/_check", Some(&header("bad", "bad"))),
            Decision::Unauthorized(BAD_CREDENTIALS)
        );
        assert_eq!(decide(&a, "/rservers", Some(&admin)), Decision::Forbidden);
    }

    #[test]
    fn basic_parsing() {
        assert_eq!(
            parse_basic(Some(b"Basic")),
            Some(Err("Empty basic authentication token"))
        );
        assert_eq!(
            parse_basic(Some(b"basic !!!")),
            Some(Err("Failed to decode basic authentication token"))
        );
        assert_eq!(
            parse_basic(Some(b"Basic YWJj")),
            Some(Err("Invalid basic authentication token"))
        );
        assert_eq!(parse_basic(Some(b"Bearer x")), None);
        assert_eq!(
            parse_basic(Some(b"Basic YTpiOmM=")),
            Some(Ok(("a".into(), "b:c".into())))
        );
    }

    #[test]
    fn pages() {
        assert_eq!(
            unauthorized_body(BAD_CREDENTIALS),
            "{\"status\": \"401\", \"key\": \"UnAuthorized\", \"message\": \"Bad credentials\"}\n"
        );
        assert_eq!(forbidden_page("PATCH", None, "u"), None);
        assert_eq!(forbidden_page("GET", Some("application/xml"), "u"), None);
        assert!(
            forbidden_page("GET", Some("text/plain;q=0.5, application/json"), "u")
                .unwrap()
                .0
                .starts_with("application/json")
        );
        assert!(
            forbidden_page("GET", Some("*/*"), "u")
                .unwrap()
                .0
                .starts_with("text/html")
        );
        assert!(
            forbidden_page("GET", None, "http://a/<b>?x=\"")
                .unwrap()
                .1
                .contains("http://a/&lt;b&gt;?x=&quot;")
        );
        assert!(
            forbidden_page("GET", Some("application/json"), "http://a/\"")
                .unwrap()
                .1
                .contains("http://a/\\\"")
        );
        let (ct, body) = forbidden_page(
            "POST",
            Some("application/json"),
            "http://127.0.0.1:1/r/session/x/_eval",
        )
        .unwrap();
        assert_eq!(ct, "application/json");
        assert_eq!(
            body,
            "{\n\"message\":\"Forbidden\",\n\"url\":\"http://127.0.0.1:1/r/session/x/_eval\",\n\"status\":\"403\"\n}"
        );
        let recorded =
            include_str!("../../../port/rust/app-cases/http/a07-rserver-user-forbidden.body");
        let url = recorded
            .split("<td>")
            .nth(1)
            .unwrap()
            .split("</td>")
            .next()
            .unwrap();
        assert_eq!(forbidden_page("GET", None, url).unwrap().1, recorded);
    }
}
