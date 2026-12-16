//! Runs tests/exprs.txt and the same assign/file operations as port/research/rserve-probe/Probe.java
//! against a real Rserve, and compares the dump line by line with tests/java.txt (recorded with R 4.6.2: serialized functions differ between R versions), which Rock's
//! REngine/Rserve 0.6-8.1 Java client produced. Needs R with the Rserve package.

use std::process::{Command, Stdio};

use rserve::{Connection, Error, Rexp, Value};

/// Probe.str: Java string literal, UTF-16 units above 0x7e escaped.
fn str_lit(s: Option<&str>) -> String {
    let Some(s) = s else { return "NA".into() };
    let mut b = String::from("\"");
    for c in s.encode_utf16() {
        match c {
            0x22 | 0x5c => {
                b.push('\\');
                b.push(c as u8 as char);
            }
            c if !(0x20..=0x7e).contains(&c) => b.push_str(&format!("\\u{c:04x}")),
            c => b.push(c as u8 as char),
        }
    }
    b.push('"');
    b
}

/// Java's `substring(0, n)` in UTF-16 units.
fn utf16_prefix(s: &str, n: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units)
}

/// Probe.dump.
fn dump(r: &Rexp) -> String {
    let mut b = String::new();
    match &r.value {
        Value::Null => b.push_str("NULL"),
        Value::Int(v) => {
            let items: Vec<String> = v
                .iter()
                .map(|i| {
                    if *i == rserve::NA_INTEGER {
                        "NA".into()
                    } else {
                        i.to_string()
                    }
                })
                .collect();
            b.push_str(&format!("INT[{}]", items.join(",")));
        }
        Value::Double(v) => {
            let items: Vec<String> = v.iter().map(|d| format!("{:x}", d.to_bits())).collect();
            b.push_str(&format!("DBL[{}]", items.join(",")));
        }
        Value::Str(v) => {
            if v.len() > 5 {
                let first = v[0].as_deref().unwrap_or("");
                b.push_str(&format!(
                    "STR[{}:{}:{}]",
                    v.len(),
                    first.encode_utf16().count(),
                    str_lit(Some(&utf16_prefix(first, 8)))
                ));
            } else {
                let items: Vec<String> = v.iter().map(|s| str_lit(s.as_deref())).collect();
                b.push_str(&format!("STR[{}]", items.join(",")));
            }
            if let [Some(s)] = &v[..]
                && s.encode_utf16().count() > 100
            {
                b = format!(
                    "STR[len={},{}]",
                    s.encode_utf16().count(),
                    str_lit(Some(&utf16_prefix(s, 8)))
                );
            }
        }
        Value::Bool(v) => {
            let items: Vec<&str> = v
                .iter()
                .map(|x| match x {
                    None => "NA",
                    Some(true) => "T",
                    Some(false) => "F",
                })
                .collect();
            b.push_str(&format!("LGL[{}]", items.join(",")));
        }
        Value::Raw(v) => {
            let mut h: i64 = 1125899906842597;
            for x in v {
                h = h.wrapping_mul(31).wrapping_add(*x as i8 as i64);
            }
            let content = if v.len() <= 16 {
                v.iter().map(|x| format!("{x:02x}")).collect()
            } else {
                format!("{:x}", h as u64)
            };
            b.push_str(&format!("RAW[{}:{content}]", v.len()));
        }
        Value::Vector(_) => {
            let items: Vec<String> = r
                .named_items()
                .unwrap_or_default()
                .into_iter()
                .map(|(k, v)| {
                    format!(
                        "{}{}",
                        k.map(|k| format!("{k}=")).unwrap_or_default(),
                        dump(v)
                    )
                })
                .collect();
            b.push_str(&format!("VEC({})", items.join(",")));
        }
        Value::List(items) => {
            let items: Vec<String> = items
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}{}",
                        k.as_ref().map(|k| format!("{k}=")).unwrap_or_default(),
                        dump(v)
                    )
                })
                .collect();
            b.push_str(&format!("LIST({})", items.join(",")));
        }
        Value::Symbol(s) => b.push_str(&format!("SYM[{}]", str_lit(Some(s)))),
        Value::Unhandled(_) => return "null".into(),
        Value::Unknown(_) => b.push_str("OTHER"),
    }
    if !r.attrs.is_empty() {
        let items: Vec<String> = r
            .attrs
            .iter()
            .map(|(k, v)| format!("{k}={}", dump(v)))
            .collect();
        b.push_str(&format!("{{{}}}", items.join(",")));
    }
    b
}

/// Probe.line.
fn line(c: &mut Connection, expr: &str) -> String {
    match c.eval(expr) {
        Ok(Some(r)) => format!(
            "OK {}{}",
            dump(&r),
            if r.inherits("try-error") {
                " try-error"
            } else {
                ""
            }
        ),
        Ok(None) => "OK null".into(),
        Err(e) => format!("ERR {e}"),
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Starts a daemonized Rserve (as Rock does: `Rserve(args=...)`) and connects to it.
fn start_rserve() -> (Connection, u16) {
    start_rserve_with(&[])
}

fn start_rserve_with(conf: &[&str]) -> (Connection, u16) {
    let port = free_port();
    let dir = std::env::temp_dir().join(format!("rserve-test-{port}"));
    std::fs::create_dir_all(&dir).unwrap();
    let conf_file = dir.join("Rserv.conf");
    std::fs::write(
        &conf_file,
        conf.join("\n").replace("{dir}", &dir.display().to_string()),
    )
    .unwrap();
    let args = format!(
        "--vanilla --RS-port {port} --RS-encoding utf8 --RS-workdir {} --RS-conf {}",
        dir.display(),
        conf_file.display()
    );
    // R daemonizes Rserve and exits; the daemon keeps R's stdio, so do not pipe it.
    let mut r = Command::new("R")
        .args([
            "-q",
            "-e",
            &format!("library(Rserve) ; Rserve(args='{args}')"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("R must be installed with the Rserve package");
    assert!(r.wait().unwrap().success(), "Rserve did not start");
    for _ in 0..50 {
        if let Ok(c) = Connection::connect("127.0.0.1", port) {
            return (c, port);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("Rserve did not listen on {port}");
}

#[test]
fn same_as_java_client() {
    let (mut c, port) = start_rserve();
    let mut out = vec![format!("needLogin {}", c.need_login())];
    c.set_string_encoding("utf8").unwrap();
    let exprs = include_str!("exprs.txt");
    for expr in exprs.lines() {
        out.push(format!("{expr} => {}", line(&mut c, expr)));
    }
    c.assign_string("s1", "é 'quoted' \"x\"").unwrap();
    out.push(format!("assign string => {}", line(&mut c, "s1")));
    c.assign_raw("r1", &[0, 1, 2, 255, 5]).unwrap();
    out.push(format!("assign raw => {}", line(&mut c, "r1")));
    let big: Vec<u8> = (0..20_000_001u32)
        .map(|i| (i.wrapping_mul(7)) as u8)
        .collect();
    c.assign_raw("r2", &big).unwrap();
    out.push(format!(
        "assign big raw => {}",
        line(&mut c, "c(length(r2), as.integer(r2[c(1, 2, 20000001)]))")
    ));
    out.push(match c.set_string_encoding("klingon") {
        Ok(()) => "setEncoding bad => OK".into(),
        Err(e) => format!("setEncoding bad => ERR {e}"),
    });
    out.push(match c.assign_string("1 bad", "v") {
        Ok(()) => format!("assign bad symbol => {}", line(&mut c, "get('1 bad')")),
        Err(e) => format!("assign bad symbol => ERR {e}"),
    });
    let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    c.write_file("probe.bin", &data[..]).unwrap();
    out.push(format!(
        "write file => {}",
        line(
            &mut c,
            "c(file.size('probe.bin'), sum(as.integer(readBin('probe.bin', 'raw', 300000))))"
        )
    ));
    let mut back = vec![];
    c.read_file("probe.bin", &mut back).unwrap();
    out.push(format!(
        "read file => {}",
        dump(&Rexp {
            value: Value::Raw(back),
            attrs: vec![]
        })
    ));
    c.write_file("empty.bin", &[][..]).unwrap();
    let mut empty = vec![];
    c.read_file("empty.bin", &mut empty).unwrap();
    out.push(format!(
        "read empty => {}",
        if empty.is_empty() {
            "-1".into()
        } else {
            empty.len().to_string()
        }
    ));
    out.push(match c.read_file("missing.bin", &mut vec![]) {
        Ok(()) => "open missing => OK".into(),
        Err(Error::Stream(m)) => format!("open missing => IOException {m}"),
        Err(e) => format!("open missing => {e}"),
    });
    let _ = c.shutdown();
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("rserve-test-{port}")));

    let expected = include_str!("java.txt");
    let mut mismatches = vec![];
    for (i, (want, got)) in expected.lines().zip(&out).enumerate() {
        if want != got {
            mismatches.push(format!("line {}:\n  java: {want}\n  rust: {got}", i + 1));
        }
    }
    assert_eq!(expected.lines().count(), out.len(), "line counts differ");
    assert!(
        mismatches.is_empty(),
        "{} lines differ from the Java client:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn connection_refused() {
    let e = Connection::connect("127.0.0.1", free_port()).err().unwrap();
    assert!(e.to_string().starts_with("Cannot connect: "), "{e}");
}

#[test]
fn login() {
    let port_dir = |port: u16| std::env::temp_dir().join(format!("rserve-test-{port}"));
    // pwdfile is read at login; "{dir}" is the test's own directory.
    let conf = ["auth required", "pwdfile {dir}/pwd"];
    let (c, port) = start_rserve_with(&conf);
    std::fs::write(port_dir(port).join("pwd"), "rock s3cret\n").unwrap();
    assert!(c.need_login());
    drop(c);
    let mut bad = Connection::connect("127.0.0.1", port).unwrap();
    assert_eq!(
        bad.login("rock", "wrong").unwrap_err().to_string(),
        "login failed, request status: authorization failed"
    );
    let mut good = Connection::connect("127.0.0.1", port).unwrap();
    good.login("rock", "s3cret").unwrap();
    assert_eq!(good.eval("1L").unwrap().unwrap().value, Value::Int(vec![1]));
    let _ = good.shutdown();
    let _ = std::fs::remove_dir_all(port_dir(port));
}

#[test]
fn deep_values_and_unhandled_types() {
    // tokio's blocking threads have 2 MiB; debug frames are several times larger.
    let stack = if cfg!(debug_assertions) {
        64 << 20
    } else {
        2 << 20
    };
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(deep_values)
        .unwrap()
        .join()
        .unwrap();
}

fn deep_values() {
    let (mut c, port) = start_rserve();
    // Rock's wrapper: the try-error's condition holds the script's whole call tree.
    let script = format!("stop('x'); {}1", "-".repeat(8000));
    let e = c
        .eval(&format!("try(serialize({{{script}}}, NULL))"))
        .unwrap_err();
    assert!(
        e.to_string().starts_with("Error when parsing response:"),
        "{e}"
    );
    // Under the limit, decoded as Java does.
    let script = format!("stop('x'); {}1", "-".repeat(900));
    let r = c
        .eval(&format!("try(serialize({{{script}}}, NULL))"))
        .unwrap()
        .unwrap();
    assert!(r.inherits("try-error"));
    // The response was read whole: the connection still works.
    assert_eq!(c.eval("2L").unwrap().unwrap().value, Value::Int(vec![2]));
    // REngine 0.6-8.1 returns null for complex vectors.
    assert!(c.eval("1i").unwrap().is_none());
    let _ = c.shutdown();
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("rserve-test-{port}")));
}
