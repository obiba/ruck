//! Rock's configuration, read the way Spring Boot binds Rock's `@ConfigurationProperties`.
//!
//! Sources, highest first: `--key=value` arguments, `$ROCK_HOME/conf/application.yml`, then Rock's
//! built-in `application.properties` (ADR-010: the yml wins, unlike the Java jar). No Spring
//! environment-variable binding (ADR-013); `${VAR}` / `${VAR:default}` in values are resolved and,
//! as in Spring, left as written when they cannot be. Keys are flattened (`security.users[0].id`)
//! and compared Spring's relaxed way: case, `-` and `_` ignored. Spring reads YAML 1.1 (SnakeYAML)
//! and turns plain `0123` into `83` or `yes` into `true`; rather than copy that, reading a plain
//! scalar whose text Spring would change fails (ADR-012).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use saphyr_parser::{Event, Parser, ScalarStyle};

/// Rock's own `src/main/resources/application.properties`.
const BUILT_IN: &[(&str, &str)] = &[
    ("server.port", "8085"),
    ("security.apparmor.strict", "true"),
    ("spring.servlet.multipart.max-file-size", "5GB"),
    ("spring.servlet.multipart.max-request-size", "5GB"),
];

#[derive(Debug, Clone)]
struct Scalar {
    text: String,
    /// A plain YAML scalar whose text Spring's YAML 1.1 typing would change (`0123` → `83`).
    retyped: bool,
    /// The key as written, for messages.
    name: String,
}

impl Scalar {
    fn new(name: &str, text: &str) -> Scalar {
        Scalar {
            text: text.to_string(),
            retyped: false,
            name: name.to_string(),
        }
    }
}

/// Flattened properties, keyed by their relaxed (canonical) name.
#[derive(Debug, Default, Clone)]
pub struct Props(BTreeMap<String, Scalar>);

/// `Security.Users[0].session-Timeout` → `security.users[0].sessiontimeout`.
fn canonical(key: &str) -> String {
    key.chars()
        .filter(|c| *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

// SnakeYAML 2 Resolver (YAML 1.1); Spring Boot turns timestamps off.
static NULL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:~|null|Null|NULL| )?$").unwrap());
static BOOL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:yes|Yes|YES|no|No|NO|true|True|TRUE|false|False|FALSE|on|On|ON|off|Off|OFF)$")
        .unwrap()
});
static INT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[-+]?0b_*[0-1]+[0-1_]*|[-+]?0_*[0-7]+[0-7_]*|[-+]?(?:0|[1-9][0-9_]*)|[-+]?0x_*[0-9a-fA-F]+[0-9a-fA-F_]*|[-+]?[1-9][0-9_]*(?::[0-5]?[0-9])+)$").unwrap()
});
static FLOAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[-+]?(?:\.[0-9]+|[0-9_]+(?:\.[0-9_]*)?)(?:[eE][-+]?[0-9]+)?|[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+\.[0-9_]*|[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN))$").unwrap()
});
/// Floats `Double.toString` prints back as written.
static PLAIN_FLOAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-?(?:0|[1-9][0-9]{0,6})\.(?:[0-9]*[1-9]|0)$").unwrap());

/// Plain decimal integer whose text Java prints back unchanged.
fn canonical_int(t: &str) -> bool {
    let body = t.strip_prefix('-').unwrap_or(t);
    !body.is_empty()
        && body.bytes().all(|b| b.is_ascii_digit())
        && (body == "0" && t == "0" || !body.starts_with('0'))
}

/// Whether SnakeYAML types plain scalar `t` as a bool, int or float whose `toString` differs from `t`.
fn retyped(t: &str) -> bool {
    if BOOL.is_match(t) {
        return !matches!(t, "true" | "false");
    }
    if INT.is_match(t) {
        return !canonical_int(t);
    }
    if FLOAT.is_match(t) {
        let small = t.parse::<f64>().is_ok_and(|v| v == 0.0 || v.abs() >= 1e-3);
        return !(PLAIN_FLOAT.is_match(t) && small);
    }
    false
}

enum Frame {
    Map { prefix: String, key: Option<String> },
    Seq { prefix: String, index: usize },
}

fn join(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_string()
    } else {
        format!("{prefix}.{key}")
    }
}

impl Props {
    /// Loads every source for a server started with `args` in `rock_home`.
    pub fn load(rock_home: Option<&Path>, args: &[String]) -> Result<Props, String> {
        let mut map: BTreeMap<String, Scalar> = BUILT_IN
            .iter()
            .map(|(k, v)| (canonical(k), Scalar::new(k, v)))
            .collect();
        if let Some(home) = rock_home {
            let file = home.join("conf").join("application.yml");
            match std::fs::read_to_string(&file) {
                Ok(text) => map.extend(Self::from_yaml(&text)?.0),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", file.display())),
            }
        }
        for arg in args {
            if let Some((k, v)) = arg.strip_prefix("--").and_then(|a| a.split_once('=')) {
                if canonical(k).starts_with("spring.config.") {
                    return Err(format!(
                        "--{k} is not supported: the configuration is $ROCK_HOME/conf/application.yml"
                    ));
                }
                map.insert(canonical(k), Scalar::new(k, v));
            }
        }
        let mut props = Props(map);
        props.resolve_placeholders(&|name| std::env::var(name).ok());
        Ok(props)
    }

    pub fn from_yaml(text: &str) -> Result<Props, String> {
        let err = |m: String| format!("application.yml: {m}");
        let mut map = BTreeMap::new();
        let mut names = BTreeSet::new();
        let mut stack: Vec<Frame> = Vec::new();
        let mut documents = 0;
        // The key a value goes to, advancing the enclosing frame.
        fn slot(stack: &mut [Frame]) -> Option<String> {
            match stack.last_mut()? {
                Frame::Map { prefix, key } => key.take().map(|k| join(prefix, &k)),
                Frame::Seq { prefix, index } => {
                    *index += 1;
                    Some(format!("{prefix}[{}]", *index - 1))
                }
            }
        }
        for event in Parser::new_from_str(text) {
            let (event, span) = event.map_err(|e| err(e.to_string()))?;
            let at = || format!("line {}", span.start.line());
            let content = match &event {
                // An empty document is one empty scalar at its root.
                Event::Scalar(v, ..) => !(stack.is_empty() && v.is_empty()),
                Event::MappingStart(..) | Event::SequenceStart(..) => true,
                _ => false,
            };
            if content && documents > 1 {
                return Err(err(
                    "several YAML documents in one file are not supported".into()
                ));
            }
            match event {
                Event::DocumentStart(_) => documents += 1,
                Event::Alias(_) => {
                    return Err(err(format!(
                        "anchors and aliases are not supported ({})",
                        at()
                    )));
                }
                Event::Scalar(value, style, _, tag) => {
                    if let Some(Frame::Map { key, .. }) = stack.last_mut()
                        && key.is_none()
                    {
                        *key = Some(value.into_owned());
                        continue;
                    }
                    let Some(name) = slot(&mut stack) else {
                        continue;
                    };
                    // `!!str 0123` stays text, as in SnakeYAML.
                    let plain = style == ScalarStyle::Plain && tag.is_none();
                    if !names.insert(name.clone()) {
                        return Err(err(format!("duplicate key {name} ({})", at())));
                    }
                    if plain && NULL.is_match(&value) {
                        continue;
                    }
                    let retyped = plain && retyped(&value);
                    map.insert(
                        canonical(&name),
                        Scalar {
                            text: value.into_owned(),
                            retyped,
                            name,
                        },
                    );
                }
                Event::MappingStart(..) => {
                    let prefix = slot(&mut stack).unwrap_or_default();
                    if canonical(&prefix).ends_with("secret") {
                        return Err(err(format!(
                            "{prefix} ({}) reads as a YAML mapping: quote a secret that starts with '{{', e.g. secret: '{{bcrypt}}...'",
                            at()
                        )));
                    }
                    stack.push(Frame::Map { prefix, key: None });
                }
                Event::SequenceStart(..) => {
                    let prefix = slot(&mut stack).unwrap_or_default();
                    stack.push(Frame::Seq { prefix, index: 0 });
                }
                Event::MappingEnd | Event::SequenceEnd => {
                    stack.pop();
                }
                _ => {}
            }
        }
        Ok(Props(map))
    }

    /// `${NAME}` / `${NAME:default}`: another property or an environment variable. Like Spring
    /// Boot's binder, a placeholder that cannot be resolved stays as written.
    fn resolve_placeholders(&mut self, env: &dyn Fn(&str) -> Option<String>) {
        let raw: BTreeMap<String, String> = self
            .0
            .iter()
            .map(|(k, v)| (k.clone(), v.text.clone()))
            .collect();
        for s in self.0.values_mut() {
            s.text = resolve(&s.text, &raw, env, 0);
        }
    }

    fn scalar(&self, key: &str) -> Option<&Scalar> {
        self.0.get(&canonical(key))
    }

    /// A text setting. Fails on a plain scalar Spring's YAML 1.1 reading would change.
    pub fn get(&self, key: &str) -> Result<Option<&str>, String> {
        match self.scalar(key) {
            None => Ok(None),
            // The value is not quoted in the message: it may be a secret.
            Some(s) if s.retyped => Err(format!(
                "application.yml: Spring reads the value of {} as a YAML 1.1 number or boolean and changes it: quote it",
                s.name
            )),
            Some(s) => Ok(Some(&s.text)),
        }
    }

    /// A list property: YAML sequence items (`key[0]`, `key[1]`…, as written) or one value split
    /// on commas and trimmed, as Spring's StringToCollectionConverter does (empty → no items).
    pub fn list(&self, key: &str) -> Result<Option<Vec<String>>, String> {
        let mut items = Vec::new();
        for i in 0..self.count(key) {
            if let Some(v) = self.get(&format!("{key}[{i}]"))? {
                items.push(v.to_string());
            }
        }
        if !items.is_empty() {
            return Ok(Some(items));
        }
        Ok(self.get(key)?.map(|v| {
            if v.is_empty() {
                vec![]
            } else {
                v.split(',').map(|s| s.trim().to_string()).collect()
            }
        }))
    }

    /// Spring's StringToBooleanConverter: `true/on/yes/1`, `false/off/no/0`, any case; empty is unset.
    pub fn bool(&self, key: &str) -> Result<Option<bool>, String> {
        match self.scalar(key) {
            None => Ok(None),
            Some(s) => match s.text.trim().to_lowercase().as_str() {
                "" => Ok(None),
                "true" | "on" | "yes" | "1" => Ok(Some(true)),
                "false" | "off" | "no" | "0" => Ok(Some(false)),
                _ => Err(format!("Failed to bind property '{}' to boolean", s.name)),
            },
        }
    }

    pub fn int(&self, key: &str) -> Result<Option<i64>, String> {
        match self.scalar(key) {
            None => Ok(None),
            Some(s) if s.retyped => Err(format!(
                "application.yml: {} is not a plain decimal integer",
                s.name
            )),
            Some(s) => s
                .text
                .trim()
                .parse()
                .map(Some)
                .map_err(|_| format!("Failed to bind property '{}' to int", s.name)),
        }
    }

    /// Number of items of list `key`: one past the highest index present.
    fn count(&self, key: &str) -> usize {
        let prefix = format!("{}[", canonical(key));
        self.0
            .range(prefix.clone()..)
            .take_while(|(k, _)| k.starts_with(&prefix))
            .filter_map(|(k, _)| k[prefix.len()..].split(']').next()?.parse::<usize>().ok())
            .max()
            .map_or(0, |m| m + 1)
    }
}

/// The `}` closing the `${` at the start of `s`, counting nested placeholders.
fn closing(s: &str) -> Option<usize> {
    let mut depth = 0;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' && b.get(i + 1) == Some(&b'{') {
            depth += 1;
            i += 2;
            continue;
        }
        if b[i] == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// Index of the first `:` of `inner` outside nested placeholders.
fn separator(inner: &str) -> Option<usize> {
    let mut depth = 0usize;
    let b = inner.as_bytes();
    for i in 0..b.len() {
        match b[i] {
            b'$' if b.get(i + 1) == Some(&b'{') => depth += 1,
            b'}' if depth > 0 => depth -= 1,
            b':' if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

fn resolve(
    text: &str,
    raw: &BTreeMap<String, String>,
    env: &dyn Fn(&str) -> Option<String>,
    depth: u8,
) -> String {
    if depth > 16 {
        // ponytail: a circular reference stays unresolved instead of failing as in Spring.
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let Some(len) = closing(&rest[start..]) else {
            rest = &rest[start..];
            break;
        };
        let whole = &rest[start..start + len + 1];
        let inner = &rest[start + 2..start + len];
        let (name, default) = match separator(inner) {
            Some(i) => (&inner[..i], Some(&inner[i + 1..])),
            None => (inner, None),
        };
        let name = resolve(name, raw, env, depth + 1);
        let value = raw
            .get(&canonical(&name))
            .cloned()
            .or_else(|| env(&name))
            .or_else(|| default.map(str::to_string));
        match value {
            Some(v) => out.push_str(&resolve(&v, raw, env, depth + 1)),
            None => out.push_str(whole),
        }
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out
}

fn non_empty(v: Option<&str>) -> Option<String> {
    v.filter(|s| !s.is_empty()).map(str::to_string)
}

/// Checks a configured secret: a known, well-formed `{id}` encoding (ADR-011), and no `{noop}`
/// that Rock would silently strip from inside a plain secret (ADR-012).
fn check_secret(user: &str, secret: &str) -> Result<(), String> {
    if let crate::auth::Secret::Noop(text) = crate::auth::Secret::parse(user, secret)?
        && text.contains("{noop}")
    {
        return Err(format!(
            "security.users: the secret of '{user}' contains '{{noop}}' after its start"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct User {
    pub id: String,
    /// As configured: plain text, or `{id}hash`.
    pub secret: String,
    /// As configured (administrator, manager, user).
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AppArmor {
    pub enabled: bool,
    pub profile: Option<String>,
    pub strict: bool,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub node: crate::port::Node,
    pub opal_server: Option<String>,
    pub opal_token: Option<String>,
    pub r_exec: String,
    pub r_repos: Vec<String>,
    /// Minutes; `<= 0` is no timeout.
    pub session_timeout: i64,
    pub security_enabled: bool,
    pub users: Vec<User>,
    pub apparmor: AppArmor,
    pub rock_home: Option<PathBuf>,
}

impl Config {
    /// Binds the properties as Rock's `*Properties` classes do, defaults included.
    pub fn bind(p: &Props, rock_home: Option<PathBuf>) -> Result<Config, String> {
        let mut node = crate::port::Node::default();
        if let Some(v) = non_empty(p.get("node.id")?) {
            node.id = v;
        }
        if let Some(v) = non_empty(p.get("node.type")?) {
            node.kind = v;
        }
        if let Some(v) = non_empty(p.get("node.cluster")?) {
            node.cluster = v;
        }
        if let Some(v) = p.list("node.tags")?.filter(|t| !t.is_empty()) {
            node.tags = v;
        }
        node.server = p.get("node.server")?.map(str::to_string);

        // SecurityProperties.getUsers: users without id or secret are dropped; none left → default admin.
        let mut users: Vec<User> = Vec::new();
        for i in 0..p.count("security.users") {
            let (Some(id), Some(secret)) = (
                non_empty(p.get(&format!("security.users[{i}].id"))?),
                non_empty(p.get(&format!("security.users[{i}].secret"))?),
            ) else {
                continue;
            };
            check_secret(&id, &secret)?;
            // Spring's InMemoryUserDetailsManager keys users by lower-cased name.
            if users
                .iter()
                .any(|u| u.id.to_lowercase() == id.to_lowercase())
            {
                return Err(format!(
                    "security.users: user '{id}' is defined twice (names ignore case)"
                ));
            }
            let roles = p
                .list(&format!("security.users[{i}].roles"))?
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| vec!["user".into()]);
            if let Some(r) = roles.iter().find(|r| r.to_uppercase().starts_with("ROLE_")) {
                return Err(format!(
                    "security.users: role '{r}' of '{id}' should not start with 'ROLE_'"
                ));
            }
            users.push(User { id, secret, roles });
        }
        if users.is_empty() {
            users.push(User {
                id: "administrator".into(),
                secret: "password".into(),
                roles: vec!["administrator".into()],
            });
        }

        let port = p.int("server.port")?.unwrap_or(8085);
        Ok(Config {
            port: u16::try_from(port)
                .map_err(|_| format!("Failed to bind property 'server.port': {port}"))?,
            node,
            opal_server: p.get("opal.server")?.map(str::to_string),
            opal_token: p.get("opal.token")?.map(str::to_string),
            r_exec: p
                .get("r.exec")?
                .map(str::to_string)
                .unwrap_or_else(|| "/usr/bin/R".into()),
            r_repos: p
                .list("r.repos")?
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| vec!["https://cloud.r-project.org".into()]),
            session_timeout: p.int("r.sessionTimeout")?.unwrap_or(240),
            security_enabled: p.bool("security.enabled")?.unwrap_or(true),
            users,
            apparmor: AppArmor {
                enabled: p.bool("security.apparmor.enabled")?.unwrap_or(false),
                profile: non_empty(p.get("security.apparmor.profile")?),
                strict: p.bool("security.apparmor.strict")?.unwrap_or(false),
            },
            rock_home,
        })
    }

    /// The process's own configuration: `ROCK_HOME` and its `--key=value` arguments.
    pub fn from_process() -> Result<Config, String> {
        // Rock's launcher refuses to start without it (bin/rock: "ROCK_HOME not set.").
        let home = std::env::var_os("ROCK_HOME")
            .map(PathBuf::from)
            .ok_or("ROCK_HOME not set.")?;
        let home = Some(home);
        let args: Vec<String> = std::env::args().skip(1).collect();
        Config::bind(&Props::load(home.as_deref(), &args)?, home)
    }
}

impl crate::port::Node {
    pub fn has_server(&self) -> bool {
        self.server.as_deref().is_some_and(|s| !s.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED: &str = include_str!("../../../reference/src/dist/conf/application.yml");

    fn bind(yaml: &str) -> Result<Config, String> {
        Config::bind(&Props::from_yaml(yaml)?, None)
    }

    #[test]
    fn shipped_yaml() {
        let c = bind(SHIPPED).unwrap();
        assert_eq!(c.port, 8085);
        assert_eq!(
            c.node.as_json(),
            r#"{ "id": "rserver", "type": "rock", "cluster": "default","tags": [] }"#
        );
        assert_eq!(c.session_timeout, 240);
        assert_eq!(c.r_repos, ["https://cloud.r-project.org"]);
        let ids: Vec<_> = c
            .users
            .iter()
            .map(|u| (u.id.as_str(), u.roles.join(",")))
            .collect();
        assert_eq!(
            ids,
            [
                ("administrator", "administrator".into()),
                ("manager", "manager".into()),
                ("user", "user".into())
            ]
        );
        assert!(!c.apparmor.enabled);
        assert_eq!(c.apparmor.profile.as_deref(), Some("testprofile"));
    }

    #[test]
    fn precedence_and_relaxed_names() {
        let mut p = Props::from_yaml("server:\n  port: 9000\nr:\n  session-timeout: 5\nsecurity:\n  app_armor:\n    strict: no\n").unwrap();
        let built_in = Props::load(
            None,
            &[
                "--security.users[0].id=bob".into(),
                "--security.users[0].secret=s".into(),
            ],
        )
        .unwrap();
        let mut all = built_in.0.clone();
        all.extend(std::mem::take(&mut p.0));
        let c = Config::bind(&Props(all), None).unwrap();
        assert_eq!(
            c.port, 9000,
            "the yml wins over the built-in port (ADR-010)"
        );
        assert_eq!(c.session_timeout, 5);
        assert_eq!(c.users[0].id, "bob");
        assert_eq!(c.users[0].roles, ["user"]);
        assert!(!c.apparmor.strict);
        assert!(
            Config::bind(&built_in, None).unwrap().apparmor.strict,
            "built-in application.properties sets strict"
        );
    }

    #[test]
    fn users_without_secret_fall_back_to_admin() {
        let c = bind("security:\n  users:\n    - id: ux\n    - id:\n      secret: sy\n").unwrap();
        assert_eq!(c.users.len(), 1);
        assert_eq!(c.users[0].id, "administrator");
    }

    #[test]
    fn comma_list_and_tags() {
        let c = bind("node:\n  tags: a, b\nr:\n  repos:\n    - rx\n    - ry\n").unwrap();
        assert_eq!(c.node.tags, ["a", "b"]);
        assert_eq!(c.r_repos, ["rx", "ry"]);
    }

    #[test]
    fn yaml11_coercions_fail() {
        for v in ["0123", "yes", "on", "0x1F", "1.50", "1_000", "1e3", "Off"] {
            let e = bind(&format!(
                "security:\n  users:\n    - id: a\n      secret: {v}\n"
            ))
            .unwrap_err();
            assert!(e.contains("quote it"), "{v}: {e}");
            bind(&format!(
                "security:\n  users:\n    - id: a\n      secret: '{v}'\n"
            ))
            .unwrap();
        }
        for v in ["1234", "true", "pass1", "-7"] {
            bind(&format!(
                "security:\n  users:\n    - id: a\n      secret: {v}\n"
            ))
            .unwrap();
        }
        assert!(bind("server:\n  port: 0x1F90\n").is_err());
        assert_eq!(bind("server:\n  port: '8086'\n").unwrap().port, 8086);
    }

    #[test]
    fn secrets() {
        let secret = |s: &str| {
            bind(&format!(
                "security:\n  users:\n    - id: a\n      secret: {s}\n"
            ))
        };
        assert!(
            secret("{bcrypt}$2a$10$x")
                .unwrap_err()
                .contains("quote a secret")
        );
        secret("'{bcrypt}$2a$10$pnpwD4DB/3U5hmb1h/HK0.KHQJXxkNCU7idpcXUPb9kAOQOXOfI7G'").unwrap();
        secret("'{scrypt}$100801$mQj5p0cETTnjcTWvoiQV1w==$ovdz5B5o3a9QQbJuHM8U0FDtsxCYmv3rx2MmbZ+f9Rc='").unwrap();
        assert!(secret("'{scrypt}x'").is_err());
        secret("'{noop}p'").unwrap();
        assert!(
            secret("'{sha256}x'")
                .unwrap_err()
                .contains("unknown encoding")
        );
        assert!(secret("pa{noop}ss").unwrap_err().contains("{noop}"));
        assert!(bind("security:\n  users:\n    - id: Bob\n      secret: sx\n    - id: bob\n      secret: sy\n").unwrap_err().contains("twice"));
        assert!(
            bind("security:\n  users:\n    - id: a\n      secret: x\n      roles: role_x\n")
                .is_err()
        );
    }

    #[test]
    fn structure_errors() {
        assert!(bind("a: 1\na: 2\n").unwrap_err().contains("duplicate"));
        assert!(bind("a: 1\n---\nb: 2\n").unwrap_err().contains("several"));
    }

    #[test]
    fn placeholders() {
        let mut p = Props::from_yaml(
            "node:\n  id: ${ROCK_TEST_ID}\n  cluster: ${NOPE:dflt}\n  type: x-${node.cluster}\n",
        )
        .unwrap();
        p.resolve_placeholders(&|n| (n == "ROCK_TEST_ID").then(|| "r1".to_string()));
        let c = Config::bind(&p, None).unwrap();
        assert_eq!(
            (c.node.id.as_str(), c.node.cluster.as_str()),
            ("r1", "dflt")
        );
        assert_eq!(
            c.node.kind, "x-dflt",
            "nested placeholders resolve, as in Spring"
        );
        let mut p =
            Props::from_yaml("node:\n  id: ${MISSING}\n  type: 'pa${ss'\n  cluster: ${A:${B:z}}\n")
                .unwrap();
        p.resolve_placeholders(&|_| None);
        let c = Config::bind(&p, None).unwrap();
        assert_eq!(
            (
                c.node.id.as_str(),
                c.node.kind.as_str(),
                c.node.cluster.as_str()
            ),
            ("${MISSING}", "pa${ss", "z")
        );
    }

    // Findings of the wave-1 review, each checked against the Java Rock.
    #[test]
    fn review_findings() {
        // 1. `n` is not a boolean for Spring: fail, never turn security off.
        assert!(bind("security:\n  enabled: n\n").is_err());
        assert!(
            !bind("security:\n  enabled: 'off'\n")
                .unwrap()
                .security_enabled
        );
        assert!(
            bind("security:\n  enabled: ''\n").unwrap().security_enabled,
            "empty keeps the default"
        );
        // 2. Sequence items are not trimmed: ' administrator' is no role.
        let c = bind(
            "security:\n  users:\n    - id: a\n      secret: s1\n      roles: [' administrator']\n",
        )
        .unwrap();
        assert_eq!(c.users[0].roles, [" administrator"]);
        // 13. Only SnakeYAML's own patterns, on the raw text, before placeholders.
        for ok in [
            "10.0.0.1:8085",
            "2024-01-01",
            "y",
            "n",
            "1.2.3",
            "1.5",
            "0.25",
            "abc123",
        ] {
            assert_eq!(
                bind(&format!("node:\n  server: {ok}\n"))
                    .unwrap()
                    .node
                    .server
                    .as_deref(),
                Some(ok),
                "{ok}"
            );
        }
        assert_eq!(bind("node:\n  id: !!str 0123\n").unwrap().node.id, "0123");
        let mut p = Props::from_yaml("node:\n  id: ${PW}\n").unwrap();
        p.resolve_placeholders(&|_| Some("0123".into()));
        assert_eq!(Config::bind(&p, None).unwrap().node.id, "0123");
        assert!(bind("node:\n  id: -0\n").is_err(), "Java prints 0");
        assert!(bind("node:\n  id: 1.50\n").is_err());
        // 14. An empty comma list has no items.
        assert_eq!(
            bind("node:\n  tags: ''\n").unwrap().node.tags,
            Vec::<String>::new()
        );
        // 16. Relaxed-name duplicates and a trailing empty document are fine.
        assert_eq!(
            bind("r:\n  sessionTimeout: 5\n  session-timeout: 6\n---\n")
                .unwrap()
                .session_timeout,
            6
        );
        assert!(Props::load(None, &["--spring.config.location=/x".into()]).is_err());
    }
}
