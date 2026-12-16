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
fn string_hash(s: &str) -> i32 {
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
}
