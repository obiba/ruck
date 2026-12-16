//! Java library behaviour the HTTP contract shows: number parsing (Spring's `NumberUtils` over
//! `Integer.parseInt`/`decode`), `Double.toString`, `HashMap` iteration order.

use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

/// `NumberFormatException.forInputString` (JDK 21).
fn for_input_string(s: &str, radix: u32) -> String {
    if radix == 10 {
        format!("For input string: \"{s}\"")
    } else {
        format!("For input string: \"{s}\" under radix {radix}")
    }
}

/// `Character.isWhitespace` on one UTF-16 unit.
fn is_java_whitespace(c: char) -> bool {
    matches!(c, '\t'..='\r' | '\u{1c}'..='\u{1f}')
        || (matches!(
            c.general_category(),
            GeneralCategory::SpaceSeparator
                | GeneralCategory::LineSeparator
                | GeneralCategory::ParagraphSeparator
        ) && !matches!(c, '\u{a0}' | '\u{2007}' | '\u{202f}'))
}

/// `Character.digit(char, radix)`: Unicode decimal digits (BMP only: Java reads UTF-16 units),
/// Latin letters and their fullwidth forms.
fn java_digit(c: char, radix: u32) -> Option<u32> {
    let value = match c {
        'a'..='z' | 'A'..='Z' => c.to_ascii_lowercase() as u32 - 'a' as u32 + 10,
        '\u{ff21}'..='\u{ff3a}' => c as u32 - 0xff21 + 10,
        '\u{ff41}'..='\u{ff5a}' => c as u32 - 0xff41 + 10,
        _ if c.general_category() == GeneralCategory::DecimalNumber => {
            // Decimal digits come in runs of ten starting at zero.
            let run = (1..=c as u32)
                .take_while(|k| {
                    char::from_u32(c as u32 - k)
                        .is_some_and(|p| p.general_category() == GeneralCategory::DecimalNumber)
                })
                .count();
            run as u32 % 10
        }
        _ => return None,
    };
    (value < radix).then_some(value)
}

/// `Integer.parseInt(s, radix)`.
pub fn parse_int(s: &str, radix: u32) -> Result<i32, String> {
    let err = || for_input_string(s, radix);
    let (negative, digits) = match s.chars().next() {
        Some('-') => (true, &s[1..]),
        Some('+') => (false, &s[1..]),
        Some(_) => (false, s),
        None => return Err(err()),
    };
    if digits.is_empty() {
        return Err(err());
    }
    let mut value: i64 = 0;
    for unit in digits.encode_utf16() {
        let d = char::from_u32(unit as u32)
            .and_then(|c| java_digit(c, radix))
            .ok_or_else(err)?;
        value = value * radix as i64 + d as i64;
        if value > 1 << 31 {
            return Err(err());
        }
    }
    let value = if negative { -value } else { value };
    i32::try_from(value).map_err(|_| err())
}

/// `Integer.decode`.
fn decode(nm: &str) -> Result<i32, String> {
    if nm.is_empty() {
        return Err("Zero length string".into());
    }
    let (negative, rest) = match nm.as_bytes()[0] {
        b'-' => (true, &nm[1..]),
        b'+' => (false, &nm[1..]),
        _ => (false, nm),
    };
    let (radix, rest) = if let Some(r) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X"))
    {
        (16, r)
    } else if let Some(r) = rest.strip_prefix('#') {
        (16, r)
    } else if rest.len() > 1
        && let Some(r) = rest.strip_prefix('0')
    {
        (8, r)
    } else {
        (10, rest)
    };
    if rest.starts_with(['-', '+']) {
        return Err("Sign character in wrong position".into());
    }
    let constant = if negative {
        format!("-{rest}")
    } else {
        rest.to_string()
    };
    parse_int(&constant, radix)
}

/// A request parameter bound to `int`: Spring's `NumberUtils.parseNumber(text, Integer.class)`
/// (all whitespace removed; `0x`, `#` hexadecimal). `Err` is the NumberFormatException message.
pub fn parse_int_param(text: &str) -> Result<i32, String> {
    let trimmed: String = text.chars().filter(|c| !is_java_whitespace(*c)).collect();
    let digits = trimmed.strip_prefix('-').unwrap_or(&trimmed);
    if digits.starts_with("0x") || digits.starts_with("0X") || digits.starts_with('#') {
        decode(&trimmed)
    } else {
        parse_int(&trimmed, 10)
    }
}

/// `Double.toString` (JDK 19+: shortest digits), as Jackson writes a double.
pub fn double_to_string(d: f64) -> String {
    if d.is_nan() {
        return "NaN".into();
    }
    if d.is_infinite() {
        return if d > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if d == 0.0 {
        return if d.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    // Shortest round-trip digits and exponent: "d.ddde±x".
    let sci = format!("{:e}", d.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let sign = if d < 0.0 { "-" } else { "" };
    let a = d.abs();
    if (1e-3..1e7).contains(&a) {
        let point = exp + 1;
        let text = if point <= 0 {
            format!("0.{}{digits}", "0".repeat((-point) as usize))
        } else if point as usize >= digits.len() {
            format!("{digits}{}.0", "0".repeat(point as usize - digits.len()))
        } else {
            format!(
                "{}.{}",
                &digits[..point as usize],
                &digits[point as usize..]
            )
        };
        format!("{sign}{text}")
    } else {
        let frac = if digits.len() > 1 { &digits[1..] } else { "0" };
        format!("{sign}{}.{frac}E{exp}", &digits[..1])
    }
}

/// `String.hashCode`.
/// String.trim: characters up to U+0020.
pub fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c <= ' ')
}

/// String.equalsIgnoreCase: same length in UTF-16 units, each pair equal after
/// Character.toUpperCase, or after toLowerCase of that (`gıthub` equals `github`).
pub fn equals_ignore_case(a: &str, b: &str) -> bool {
    let one = |c: char, mut m: Box<dyn Iterator<Item = char>>| match (m.next(), m.next()) {
        (Some(x), None) => x,
        _ => c,
    };
    let upper = |c: char| one(c, Box::new(c.to_uppercase()));
    let lower = |c: char| one(c, Box::new(c.to_lowercase()));
    a.encode_utf16().count() == b.encode_utf16().count()
        && a.chars()
            .zip(b.chars())
            .all(|(x, y)| x == y || upper(x) == upper(y) || lower(upper(x)) == lower(upper(y)))
}

/// java.net.URI's server authority host: `[IPv6]`, a dotted quad, or a hostname whose labels
/// are alphanumeric with inner `-` (a trailing `.` allowed) and whose last label, when there
/// are several, starts with a letter.
pub fn uri_host_ok(host: &str) -> bool {
    if let Some(v6) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return v6.parse::<std::net::Ipv6Addr>().is_ok();
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    let labels: Vec<&str> = name.split('.').collect();
    let label_ok = |l: &str| {
        let b = l.as_bytes();
        !b.is_empty()
            && b[0].is_ascii_alphanumeric()
            && b[b.len() - 1].is_ascii_alphanumeric()
            && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
    };
    labels.iter().all(|l| label_ok(l))
        && (labels.len() == 1 || labels[labels.len() - 1].as_bytes()[0].is_ascii_alphabetic())
}

/// A path through java.net.URI's multi-argument constructor, then toASCIIString: the
/// constructor escapes (UTF-8) what a path cannot hold, ISO controls and space characters;
/// toASCIIString then NFC-normalizes and escapes the other non-ASCII characters.
pub fn uri_path(path: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
    let escape = |c: char, out: &mut String| {
        for b in c.to_string().bytes() {
            out.push_str(&format!("%{b:02X}"));
        }
    };
    let mut quoted = String::new();
    for c in path.chars() {
        let space = matches!(
            c.general_category(),
            GeneralCategory::SpaceSeparator
                | GeneralCategory::LineSeparator
                | GeneralCategory::ParagraphSeparator
        );
        if c.is_ascii_alphanumeric() || "-_.!~*'();:@&=+$,/".contains(c) {
            quoted.push(c);
        } else if c.is_ascii() || c.is_control() || space {
            escape(c, &mut quoted);
        } else {
            quoted.push(c);
        }
    }
    let mut out = String::new();
    for c in quoted.nfc() {
        if c.is_ascii() {
            out.push(c);
        } else {
            escape(c, &mut out);
        }
    }
    out
}

pub fn string_hash(s: &str) -> i32 {
    s.encode_utf16()
        .fold(0i32, |h, u| h.wrapping_mul(31).wrapping_add(u as i32))
}

/// The first entry a Java `HashMap` filled with `entries` (in order) iterates: the lowest
/// bucket, then the earliest put. Bins of 8+ keys (tree bins) are not modelled.
pub fn hashmap_first(entries: &[(String, String)]) -> Option<(String, String)> {
    let mut distinct: Vec<(String, String)> = vec![];
    for (k, v) in entries {
        match distinct.iter_mut().find(|(dk, _)| dk == k) {
            Some(e) => e.1 = v.clone(),
            None => distinct.push((k.clone(), v.clone())),
        }
    }
    let mut capacity = 16usize;
    while distinct.len() * 4 > capacity * 3 {
        capacity *= 2;
    }
    let bucket = |k: &str| {
        let h = string_hash(k) as u32;
        (h ^ (h >> 16)) as usize & (capacity - 1)
    };
    distinct
        .into_iter()
        .enumerate()
        .min_by_key(|(i, (k, _))| (bucket(k), *i))
        .map(|(_, e)| e)
}

/// `Base64.getDecoder().decode(String)` (JDK 21). `Err` is the IllegalArgumentException message.
/// (Java's precomputed output length never falls short of the data, so it adds no error.)
pub fn base64_decode(s: &str) -> Result<Vec<u8>, String> {
    // getBytes(ISO_8859_1): a char above U+00FF becomes '?'.
    let src: Vec<u8> = s.chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect();
    let len = src.len();
    if len == 0 {
        return Ok(vec![]);
    }
    if len < 2 {
        return Err("Input byte[] should at least have 2 bytes for base64 bytes".into());
    }
    let mut out = vec![];
    let (mut bits, mut shift, mut sp) = (0u32, 18i32, 0usize);
    while sp < len {
        let b = src[sp];
        sp += 1;
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                let bad_end = shift == 6 && (sp == len || src[sp] != b'=');
                if shift == 6 && sp < len {
                    sp += 1;
                }
                if bad_end || shift == 18 {
                    return Err("Input byte array has wrong 4-byte ending unit".into());
                }
                break;
            }
            _ => {
                // Integer.toString(signed byte, 16).
                let v = b as i8;
                let sign = if v < 0 { "-" } else { "" };
                return Err(format!(
                    "Illegal base64 character {sign}{:x}",
                    v.unsigned_abs()
                ));
            }
        };
        bits |= (v as u32) << shift;
        shift -= 6;
        if shift < 0 {
            for k in [16, 8, 0] {
                out.push((bits >> k) as u8);
            }
            (bits, shift) = (0, 18);
        }
    }
    match shift {
        6 => out.push((bits >> 16) as u8),
        0 => {
            out.push((bits >> 16) as u8);
            out.push((bits >> 8) as u8);
        }
        12 => return Err("Last unit does not have enough valid bits".into()),
        _ => {}
    }
    if sp < len {
        return Err(format!(
            "Input byte array has incorrect ending byte at {sp}"
        ));
    }
    Ok(out)
}

/// `URLDecoder.decode(s, "utf-8")` (JDK 21). Escapes are read in UTF-16 units with
/// `Integer.parseInt(s, i + 1, i + 3, 16)`, so a sign is accepted (`"%+4"` is 0x04, `"%-0"` is 0)
/// and Unicode digits count (`"%\u{663}\u{663}"` is 0x33). A lone surrogate in an error message
/// is '?', as Java writes it in UTF-8. Malformed UTF-8 becomes U+FFFD as Java does it. `Err` is the message.
pub fn url_decode(s: &str) -> Result<String, String> {
    const PREFIX: &str = "URLDecoder: Illegal hex characters in escape (%) pattern - ";
    let u: Vec<u16> = s.encode_utf16().collect();
    let digit = |unit: u16| char::from_u32(unit as u32).and_then(|c| java_digit(c, 16));
    let (mut out, mut i) = (String::with_capacity(s.len()), 0);
    while i < u.len() {
        match u[i] {
            0x2b => {
                out.push(' ');
                i += 1;
            }
            0x25 => {
                let mut bytes = vec![];
                while i + 2 < u.len() && u[i] == 0x25 {
                    let (a, b) = (u[i + 1], u[i + 2]);
                    let fail = |at: usize| {
                        let text: String = char::decode_utf16([a, b])
                            .map(|r| r.unwrap_or('?'))
                            .collect();
                        format!("{PREFIX}Error at index {at} in: \"{text}\"")
                    };
                    let v = match a {
                        0x2d | 0x2b => {
                            let d = digit(b).ok_or_else(|| fail(1))? as i32;
                            if a == 0x2d { -d } else { d }
                        }
                        _ if a < 0x30 => return Err(fail(0)),
                        _ => {
                            let hi = digit(a).ok_or_else(|| fail(0))?;
                            (hi * 16 + digit(b).ok_or_else(|| fail(1))?) as i32
                        }
                    };
                    if v < 0 {
                        return Err(format!("{PREFIX}negative value"));
                    }
                    bytes.push(v as u8);
                    i += 3;
                }
                if i < u.len() && u[i] == 0x25 {
                    return Err("URLDecoder: Incomplete trailing escape (%) pattern".into());
                }
                out.push_str(&java_utf8_lossy(&bytes));
            }
            _ => {
                // Copy the run of plain chars up to the next '+' or '%'.
                let end = u[i..]
                    .iter()
                    .position(|&c| c == 0x2b || c == 0x25)
                    .map_or(u.len(), |k| i + k);
                out.extend(char::decode_utf16(u[i..end].iter().copied()).map(|r| r.unwrap_or('?')));
                i = end;
            }
        }
    }
    Ok(out)
}

/// `new String(bytes, UTF_8)` (JDK 21 `String.decodeUTF8_UTF16`): unlike Rust's lossy decoding,
/// an encoded surrogate (`ED A0 80`) is one U+FFFD, and a truncated sequence at the end is one
/// U+FFFD even where Unicode's "maximal subpart" gives more (`ED BF` is one, not two).
pub fn java_utf8_lossy(src: &[u8]) -> String {
    const REPL: char = '\u{fffd}';
    let cont = |b: u8| b & 0xc0 == 0x80;
    let (mut out, mut sp, sl) = (String::with_capacity(src.len()), 0, src.len());
    while sp < sl {
        let b1 = src[sp];
        sp += 1;
        match b1 {
            0..=0x7f => out.push(b1 as char),
            0xc2..=0xdf => {
                if sp == sl {
                    out.push(REPL);
                    break;
                }
                if cont(src[sp]) {
                    out.extend(char::from_u32(
                        (b1 as u32 & 0x1f) << 6 | (src[sp] as u32 & 0x3f),
                    ));
                    sp += 1;
                } else {
                    out.push(REPL);
                }
            }
            0xe0..=0xef => {
                let bad2 = |b2: u8| (b1 == 0xe0 && b2 & 0xe0 == 0x80) || !cont(b2);
                if sp + 1 < sl {
                    let (b2, b3) = (src[sp], src[sp + 1]);
                    let c = (b1 as u32 & 0xf) << 12 | (b2 as u32 & 0x3f) << 6 | (b3 as u32 & 0x3f);
                    if bad2(b2) {
                        out.push(REPL);
                    } else if !cont(b3) {
                        out.push(REPL);
                        sp += 1;
                    } else {
                        // A surrogate fails from_u32: one U+FFFD for all three bytes.
                        out.push(char::from_u32(c).unwrap_or(REPL));
                        sp += 2;
                    }
                    continue;
                }
                out.push(REPL);
                if !(sp < sl && bad2(src[sp])) {
                    break;
                }
            }
            0xf0..=0xf7 => {
                let bad2 = |b2: u8| {
                    b1 > 0xf4
                        || (b1 == 0xf0 && !(0x90..=0xbf).contains(&b2))
                        || (b1 == 0xf4 && b2 & 0xf0 != 0x80)
                        || !cont(b2)
                };
                if sp + 2 < sl {
                    let (b2, b3, b4) = (src[sp], src[sp + 1], src[sp + 2]);
                    let uc = (b1 as u32 & 0x7) << 18
                        | (b2 as u32 & 0x3f) << 12
                        | (b3 as u32 & 0x3f) << 6
                        | (b4 as u32 & 0x3f);
                    if !cont(b2) || !cont(b3) || !cont(b4) || !(0x10000..=0x10ffff).contains(&uc) {
                        out.push(REPL);
                        // malformed4: skip 1, 2 or 3 bytes in all.
                        sp += if bad2(b2) {
                            0
                        } else if !cont(b3) {
                            1
                        } else {
                            2
                        };
                    } else {
                        out.extend(char::from_u32(uc));
                        sp += 3;
                    }
                    continue;
                }
                out.push(REPL);
                if b1 > 0xf4 || (sp < sl && bad2(src[sp])) {
                    continue;
                }
                sp += 1;
                if !(sp < sl && !cont(src[sp])) {
                    break;
                }
            }
            _ => out.push(REPL),
        }
    }
    out
}

/// `UnixFileSystem.normalize`: runs of '/' collapsed, a trailing '/' dropped (but "/" kept).
fn normalize_path(p: &str) -> String {
    let mut out = String::with_capacity(p.len());
    for c in p.chars() {
        if !(c == '/' && out.ends_with('/')) {
            out.push(c);
        }
    }
    if out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

/// `new File(parent, child).getPath()` on Unix; `None` is a null parent, `""` resolves
/// against "/".
pub fn file_path(parent: Option<&str>, child: &str) -> String {
    let child = normalize_path(child);
    let parent = match parent {
        None => return child,
        Some("") => "/".to_string(),
        Some(p) => normalize_path(p),
    };
    if child.is_empty() {
        return parent;
    }
    // UnixFileSystem.resolve: both are normal, so only "/" ends and only child may start with '/'.
    let mut joined = format!(
        "{}/{}",
        parent.trim_end_matches('/'),
        child.trim_start_matches('/')
    );
    if joined.len() > 1 && joined.ends_with('/') {
        joined.pop();
    }
    joined
}

/// `new File(path).getName()` on Unix: what follows the last '/' of the normal path.
pub fn file_name(path: &str) -> String {
    let p = normalize_path(path);
    p.rsplit_once('/')
        .map_or(p.as_str(), |(_, n)| n)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn int_params_as_spring() {
        // Recorded against Rock: a12i*.
        assert_eq!(parse_int_param(" 3 "), Ok(3));
        assert_eq!(parse_int_param("+2"), Ok(2));
        assert_eq!(parse_int_param("0x2"), Ok(2));
        assert_eq!(parse_int_param("#2"), Ok(2));
        assert_eq!(parse_int_param("-0x1"), Ok(-1));
        assert_eq!(parse_int_param("\u{663}"), Ok(3));
        assert_eq!(parse_int_param("1 2"), Ok(12));
        assert_eq!(
            parse_int_param("99999999999"),
            Err("For input string: \"99999999999\"".into())
        );
        assert_eq!(
            parse_int_param("2.0"),
            Err("For input string: \"2.0\"".into())
        );
        assert_eq!(
            parse_int_param("0x"),
            Err("For input string: \"\" under radix 16".into())
        );
        assert_eq!(
            parse_int_param("-0xZ"),
            Err("For input string: \"-Z\" under radix 16".into())
        );
        assert_eq!(
            parse_int_param("0x-1"),
            Err("Sign character in wrong position".into())
        );
        assert_eq!(parse_int_param("-2147483648"), Ok(i32::MIN));
        assert_eq!(
            parse_int_param("2147483648"),
            Err("For input string: \"2147483648\"".into())
        );
        assert_eq!(parse_int_param("-"), Err("For input string: \"-\"".into()));
        assert_eq!(parse_int_param(" "), Err("For input string: \"\"".into()));
        // A supplementary-plane digit is two UTF-16 units, neither a digit.
        assert!(parse_int_param("\u{1d7cf}").is_err());
        // NBSP is not Java whitespace.
        assert!(parse_int_param("\u{a0}1").is_err());
        assert_eq!(parse_int_param("0xff"), Ok(255));
        assert_eq!(parse_int_param("0x\u{ff26}"), Ok(15));
    }

    #[test]
    fn doubles_as_java() {
        for (d, s) in [
            (1.0, "1.0"),
            (100.0, "100.0"),
            (0.001, "0.001"),
            (0.0001, "1.0E-4"),
            (1e7, "1.0E7"),
            (1234567.5, "1234567.5"),
            (-2.5e-10, "-2.5E-10"),
            (0.1 + 0.2, "0.30000000000000004"),
            (-0.0, "-0.0"),
            (f64::MAX, "1.7976931348623157E308"),
        ] {
            assert_eq!(double_to_string(d), s);
        }
    }

    #[test]
    fn hashmap_order() {
        // From jshell: new HashMap<>(), put in this order, keySet().iterator().next().
        let keys = |ks: &[&str]| {
            ks.iter()
                .map(|k| (k.to_string(), String::new()))
                .collect::<Vec<_>>()
        };
        for (ks, first) in [
            (&["rock", "admin"][..], "rock"),
            (&["admin", "rock"], "rock"),
            (&["u1", "u2", "u3"], "u1"),
            (&["zeta", "alpha", "\u{3a9}mega", "bob"], "zeta"),
            (
                &[
                    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m",
                ],
                "a",
            ),
        ] {
            assert_eq!(hashmap_first(&keys(ks)).unwrap().0, first, "{ks:?}");
        }
    }
    #[test]
    fn base64_as_jdk21() {
        // From java.util.Base64.getDecoder().decode(String) on JDK 21.0.9.
        for (s, want) in [
            ("", Ok(&b""[..])),
            ("AA", Ok(&b"\0"[..])),
            ("AA==", Ok(b"\0")),
            ("AAA=", Ok(b"\0\0")),
            ("Zm9vYmE", Ok(b"fooba")),
            ("Zm9vYg==", Ok(b"foob")),
            ("ABC=", Ok(b"\0\x10")),
            (
                "A",
                Err("Input byte[] should at least have 2 bytes for base64 bytes"),
            ),
            (
                "\u{e9}",
                Err("Input byte[] should at least have 2 bytes for base64 bytes"),
            ),
            ("==", Err("Input byte array has wrong 4-byte ending unit")),
            ("AA=", Err("Input byte array has wrong 4-byte ending unit")),
            ("AA=A", Err("Input byte array has wrong 4-byte ending unit")),
            (
                "AAAAAAAA==",
                Err("Input byte array has wrong 4-byte ending unit"),
            ),
            ("A===", Err("Last unit does not have enough valid bits")),
            (
                "AA==AAAA",
                Err("Input byte array has incorrect ending byte at 4"),
            ),
            (
                "Zm9vYg===",
                Err("Input byte array has incorrect ending byte at 8"),
            ),
            ("Zm9v\n", Err("Illegal base64 character a")),
            ("Zm-_", Err("Illegal base64 character 2d")),
            ("QQ\u{ff}\u{ff}", Err("Illegal base64 character -1")),
            // getBytes(ISO_8859_1): one '?' per char above U+00FF, a surrogate pair included.
            ("Zm9v\u{1f600}", Err("Illegal base64 character 3f")),
        ] {
            assert_eq!(
                base64_decode(s),
                want.map(<[u8]>::to_vec).map_err(String::from),
                "{s:?}"
            );
        }
    }

    #[test]
    fn url_decode_as_jdk21() {
        // From java.net.URLDecoder.decode(s, "utf-8") on JDK 21.0.9.
        const HEX: &str = "URLDecoder: Illegal hex characters in escape (%) pattern - ";
        const TRAIL: &str = "URLDecoder: Incomplete trailing escape (%) pattern";
        for (s, want) in [
            ("a+b%20c", Ok("a b c")),
            ("%e2%82%ac\u{20ac}", Ok("\u{20ac}\u{20ac}")),
            ("%-0%+4", Ok("\0\u{4}")),
            ("%\u{663}\u{663}%\u{ff26}f", Ok("3\u{fffd}")),
            ("%ff%c0%af", Ok("\u{fffd}\u{fffd}\u{fffd}")),
            // Java, not Unicode maximal subparts: an encoded surrogate is one U+FFFD,
            // so is a truncated tail.
            ("%ed%a0%80", Ok("\u{fffd}")),
            ("%ed%bf", Ok("\u{fffd}")),
            ("%f0%90%80", Ok("\u{fffd}")),
            ("%f4%90%80%80", Ok("\u{fffd}\u{fffd}\u{fffd}\u{fffd}")),
            ("%e2%82", Ok("\u{fffd}")),
            ("%", Err(TRAIL.to_string())),
            ("%41%4", Err(TRAIL.to_string())),
            ("%41%", Err(TRAIL.to_string())),
            ("%-1", Err(format!("{HEX}negative value"))),
            ("%g1", Err(format!("{HEX}Error at index 0 in: \"g1\""))),
            ("%1g", Err(format!("{HEX}Error at index 1 in: \"1g\""))),
            ("%-+", Err(format!("{HEX}Error at index 1 in: \"-+\""))),
            (
                "%a\u{1f600}",
                Err(format!("{HEX}Error at index 1 in: \"a?\"")),
            ),
            (
                "%\u{1f600}",
                Err(format!("{HEX}Error at index 0 in: \"\u{1f600}\"")),
            ),
        ] {
            assert_eq!(url_decode(s), want.map(String::from), "{s:?}");
        }
    }

    #[test]
    fn files_as_jdk21() {
        // From new File(parent, child).getPath() and new File(path).getName() on JDK 21.0.9.
        for (parent, child, path) in [
            (None, "//a//", "/a"),
            (None, "", ""),
            (None, "///", "/"),
            (Some(""), "", "/"),
            (Some(""), "a", "/a"),
            (Some(""), "/a/", "/a"),
            (Some("/"), "/", "/"),
            (Some("/"), "a", "/a"),
            (Some("a"), "", "a"),
            (Some("a"), "/", "a"),
            (Some("a/"), "//b", "a/b"),
            (Some("///a///b///"), "x//y/", "/a/b/x/y"),
            (Some("//"), "", "/"),
        ] {
            assert_eq!(file_path(parent, child), path, "{parent:?} {child:?}");
        }
        for (path, name) in [
            ("/a/b.txt", "b.txt"),
            ("a/b/", "b"),
            ("/", ""),
            ("", ""),
            ("x", "x"),
        ] {
            assert_eq!(file_name(path), name, "{path:?}");
        }
    }
}

/// `File.getCanonicalFile` on Unix for an absolute path: symbolic links resolved on the longest
/// prefix that exists, then `.` and `..` collapsed in what follows. `None` where Java throws.
fn canonical(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let parts: Vec<_> = path.components().collect();
    // The longest prefix that resolves, then the rest collapsed.
    let (n, resolved) = (1..=parts.len()).rev().find_map(|n| {
        let prefix: std::path::PathBuf = parts[..n].iter().collect();
        std::fs::canonicalize(prefix).ok().map(|r| (n, r))
    })?;
    let mut out = resolved;
    for part in &parts[n..] {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    Some(out)
}

/// `File.mkdirs`: unlike `create_dir_all`, a `..` after a missing folder is resolved against
/// the canonical path, so `root/nodir/../..` creates nothing and fails.
pub fn mkdirs(path: &std::path::Path) -> bool {
    if path.exists() {
        return false;
    }
    if std::fs::create_dir(path).is_ok() {
        return true;
    }
    let Some(canon) = canonical(path) else {
        return false;
    };
    match canon.parent() {
        Some(parent) => (mkdirs(parent) || parent.exists()) && std::fs::create_dir(&canon).is_ok(),
        None => false,
    }
}

#[cfg(test)]
mod mkdirs_tests {
    #[test]
    fn mkdirs_as_java() {
        // From JDK 21: File.mkdirs on these paths, in order, under a folder holding root/a.
        let t = tempfile_dir();
        std::fs::create_dir_all(t.join("root/a")).unwrap();
        let made: Vec<bool> = [
            "root/nodir/../..",
            "root/a/b/../c",
            "root/x/y",
            "root/a/..",
            "root/nodir/../q",
        ]
        .iter()
        .map(|p| super::mkdirs(&t.join(p)))
        .collect();
        assert_eq!(made, [false, true, true, false, true]);
        let mut all: Vec<String> = walk(&t, &t);
        all.sort();
        assert_eq!(
            all,
            ["root", "root/a", "root/a/c", "root/q", "root/x", "root/x/y"]
        );
        std::fs::remove_dir_all(&t).unwrap();
    }

    fn tempfile_dir() -> std::path::PathBuf {
        let t = std::env::temp_dir().join(format!("mkdirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(&t).unwrap();
        std::fs::canonicalize(t).unwrap()
    }

    fn walk(base: &std::path::Path, dir: &std::path::Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .flat_map(|e| {
                let p = e.path();
                let mut v = vec![p.strip_prefix(base).unwrap().display().to_string()];
                if p.is_dir() {
                    v.extend(walk(base, &p));
                }
                v
            })
            .collect()
    }

    #[test]
    fn uri_paths_as_java() {
        // jshell: new URI("http", null, "h", 8085, "/" + p, null, null).toASCIIString()
        for (raw, quoted) in [
            ("a b", "a%20b"),
            (
                "é%?#{}\"^`|<>[];:@&=+$,-_.!~*'()",
                "%C3%A9%25%3F%23%7B%7D%22%5E%60%7C%3C%3E%5B%5D;:@&=+$,-_.!~*'()",
            ),
            ("x/y", "x/y"),
            (
                "\u{1}\u{7f}\u{a0}\u{2000}\u{1F600}",
                "%01%7F%C2%A0%E2%80%80%F0%9F%98%80",
            ),
            ("e\u{301}\u{212B}", "%C3%A9%C3%85"),
            ("\u{2000}\u{301}x", "%E2%80%80%CC%81x"),
            ("\u{85}a", "%C2%85a"),
        ] {
            assert_eq!(super::uri_path(raw), quoted, "{raw:?}");
        }
    }

    #[test]
    fn uri_hosts_as_java() {
        // jshell: new URI("http", null, h, 8085, "/x", null, null)
        let ok = [
            "1abc",
            "a.",
            "localhost",
            "1.2.3.4",
            "xn--b",
            "[::1]",
            "A-b.C",
            "a.b.",
        ];
        let bad = [
            "rock_1",
            "a..b",
            "a.1b",
            "-a",
            "a-",
            "1.2.3.4.5",
            "999.1.1.1",
            "a.b-.c",
            "[zz]",
            "é.com",
            "",
            ".a",
            "1.2.3",
            "a b",
            "[::1",
            "a.123",
        ];
        for h in ok {
            assert!(super::uri_host_ok(h), "{h}");
        }
        for h in bad {
            assert!(!super::uri_host_ok(h), "{h}");
        }
    }

    #[test]
    fn equals_ignore_case_as_java() {
        use super::equals_ignore_case;
        // jshell: "gıthub".equalsIgnoreCase("github") etc.
        for (a, b, eq) in [
            ("gıthub", "github", true),
            ("GitHub", "github", true),
            ("CRAN", "cran", true),
            ("ﬀ", "ff", false),
            ("ß", "SS", false),
            ("\u{212A}", "k", true),
            ("bıoc", "BIOC", true),
            ("cran ", "cran", false),
        ] {
            assert_eq!(equals_ignore_case(a, b), eq, "{a} {b}");
        }
    }
}
