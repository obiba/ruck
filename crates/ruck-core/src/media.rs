//! How Spring MVC 7.1 (Boot 4, Jackson 3) turns a request's Accept header into a response
//! Content-Type, or answers 406 (research/spring-content-negotiation.md). Test vectors are the
//! answers of the real Spring classes, run from the jars Rock ships.

/// Why Spring gives no response body for this Accept header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Negotiation {
    /// HttpMediaTypeNotAcceptableException: no producible type fits the Accept header.
    NotAcceptable,
    /// The Accept header does not parse (or has more than 50 types). Spring wraps the
    /// InvalidMediaTypeException in HttpMediaTypeNotAcceptableException, so it is also a 406.
    InvalidAccept,
    /// HttpMessageNotWritableException: the handler has `produces`, the Accept header matched it,
    /// but no converter writes the chosen type (a JSON body asked with charset=ISO-8859-1).
    NotWritable,
}

impl Negotiation {
    pub fn status(self) -> u16 {
        match self {
            Negotiation::NotAcceptable | Negotiation::InvalidAccept => 406,
            Negotiation::NotWritable => 500,
        }
    }
}

/// What the handler returns, which picks the converters Spring offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    /// An object Jackson serializes (JacksonJsonHttpMessageConverter).
    Json,
    /// A String or ResponseEntity<String> (StringHttpMessageConverter, UTF-8 in Boot).
    Text,
    /// A byte[] (ByteArrayHttpMessageConverter).
    Bytes,
}

/// The Content-Type Spring writes for this Accept header (None when the request has none),
/// a handler with these `produces` types (empty when it has none) and this body.
/// Several Accept header lines: join them with ", " first.
/// A handler that sets the Content-Type itself (ResponseEntity.contentType) skips all of this.
pub fn negotiate(
    accept: Option<&str>,
    produces: &[&str],
    body: Body,
) -> Result<String, Negotiation> {
    let accepted = parse_accept(accept)?;
    let producible: Vec<Mt> = if produces.is_empty() {
        let converter = match body {
            Body::Json => &[][..],
            Body::Text => &["text/plain", "*/*"][..],
            Body::Bytes => &["application/octet-stream", "*/*"][..],
        };
        converter
            .iter()
            .chain(&["application/json", "application/*+json"])
            .map(|s| fixed(s))
            .collect()
    } else {
        // ProducesRequestCondition.getMatchingCondition at mapping time: only matching types stay.
        let matched: Vec<Mt> = produces
            .iter()
            .map(|s| fixed(s))
            .filter(|p| matches_produces(p, &accepted))
            .collect();
        if matched.is_empty() {
            return Err(Negotiation::NotAcceptable);
        }
        matched
    };
    // At the end of writeWithMessageConverters, a non-null body with produces set is a 500.
    let unwritable = if produces.is_empty() {
        Negotiation::NotAcceptable
    } else {
        Negotiation::NotWritable
    };
    let selected = select(&accepted, &producible).ok_or(unwritable)?;
    write(selected, body).ok_or(unwritable)
}

/// Which of several handlers on the same path and method wins, each given by its single
/// `produces` type (RequestMappingInfo.compareTo through ProducesRequestCondition.compareTo).
pub fn pick_handler(accept: Option<&str>, produces: &[&str]) -> Result<usize, Negotiation> {
    let accepted = parse_accept(accept)?;
    let candidates: Vec<(usize, Mt)> = produces
        .iter()
        .map(|s| fixed(s))
        .enumerate()
        .filter(|(_, p)| matches_produces(p, &accepted))
        .collect();
    // ponytail: two handlers with the same produces type would be Spring's "Ambiguous handler
    // methods" 500; this returns the first declared one instead.
    candidates
        .iter()
        .reduce(|best, c| {
            if compare_produces(&c.1, &best.1, &accepted) < 0 {
                c
            } else {
                best
            }
        })
        .map(|c| c.0)
        .ok_or(Negotiation::NotAcceptable)
}

/// A media type: type and subtype lower-cased, parameters in order with their key's own case.
#[derive(Debug, Clone)]
struct Mt {
    ty: String,
    sub: String,
    params: Vec<(String, String)>,
}

fn fixed(s: &str) -> Mt {
    // INFALLIBLE: only called on literal types and on the handler's produces types, which
    // Spring parses at startup (the caller passes Rock's own constants).
    parse_mime(s).expect("produces type must parse")
}

impl Mt {
    fn param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
    fn quality(&self) -> f64 {
        self.param("q")
            .and_then(|v| java_double(&unquote(v)))
            .unwrap_or(1.0)
    }
    fn wildcard_type(&self) -> bool {
        self.ty == "*"
    }
    fn wildcard_sub(&self) -> bool {
        self.sub == "*" || self.sub.starts_with("*+")
    }
    fn concrete(&self) -> bool {
        !self.wildcard_type() && !self.wildcard_sub()
    }
    fn suffix(&self) -> Option<&str> {
        self.sub.rfind('+').map(|i| &self.sub[i + 1..])
    }
    fn same_type(&self, o: &Mt) -> bool {
        self.ty == o.ty && self.sub == o.sub
    }

    /// MimeType.isCompatibleWith.
    fn compatible(&self, o: &Mt) -> bool {
        if self.wildcard_type() || o.wildcard_type() {
            return true;
        }
        if self.ty != o.ty {
            return false;
        }
        if self.sub == o.sub {
            return true;
        }
        if !self.wildcard_sub() && !o.wildcard_sub() {
            return false;
        }
        if self.sub == "*" || o.sub == "*" {
            return true;
        }
        let (s1, s2) = (self.suffix(), o.suffix());
        if self.wildcard_sub() && s1.is_some() {
            return s1 == Some(o.sub.as_str()) || s1 == s2;
        }
        o.wildcard_sub() && s2.is_some() && (s2 == Some(self.sub.as_str()) || s2 == s1)
    }

    /// MimeType.includes.
    fn includes(&self, o: &Mt) -> bool {
        if self.wildcard_type() {
            return true;
        }
        if self.ty != o.ty {
            return false;
        }
        if self.sub == o.sub {
            return true;
        }
        if !self.wildcard_sub() {
            return false;
        }
        let Some(plus) = self.sub.rfind('+') else {
            return true;
        };
        let Some(oplus) = o.sub.rfind('+') else {
            return false;
        };
        &self.sub[..plus] == "*" && self.sub[plus + 1..] == o.sub[oplus + 1..]
    }

    /// MediaType.isMoreSpecific: quality first, then MimeType.isMoreSpecific.
    fn more_specific(&self, o: &Mt) -> bool {
        let (q1, q2) = (self.quality(), o.quality());
        if q1 != q2 {
            return q1 > q2;
        }
        if self.wildcard_type() != o.wildcard_type() {
            return !self.wildcard_type();
        }
        if self.wildcard_sub() != o.wildcard_sub() {
            return !self.wildcard_sub();
        }
        self.same_type(o) && self.params.len() > o.params.len()
    }

    /// MimeType.equals (LinkedHashSet de-duplication).
    fn equals(&self, o: &Mt) -> bool {
        self.same_type(o)
            && self.params.len() == o.params.len()
            && self.params.iter().all(|(k, v)| match o.param(k) {
                None => false,
                Some(ov) if k.eq_ignore_ascii_case("charset") => {
                    charset(&unquote(v)) == charset(&unquote(ov))
                }
                Some(ov) => unquote(v) == unquote(ov),
            })
    }

    /// MimeType.toString.
    fn render(&self) -> String {
        let mut s = format!("{}/{}", self.ty, self.sub);
        for (k, v) in &self.params {
            s += &format!(";{k}={v}");
        }
        s
    }

    fn without_quality(mut self) -> Mt {
        self.params.retain(|(k, _)| !k.eq_ignore_ascii_case("q"));
        self
    }
}

/// HeaderContentNegotiationStrategy.resolveMediaTypes: parse, then sortBySpecificity.
fn parse_accept(accept: Option<&str>) -> Result<Vec<Mt>, Negotiation> {
    let mut types = tokenize(accept.unwrap_or(""))
        .into_iter()
        .map(parse_mime)
        .collect::<Option<Vec<_>>>()
        .ok_or(Negotiation::InvalidAccept)?;
    if types.len() > 50 {
        return Err(Negotiation::InvalidAccept); // MimeTypeUtils.sortBySpecificity: "Too many elements"
    }
    sort_by_specificity(&mut types);
    if types.is_empty() {
        types.push(fixed("*/*"));
    }
    Ok(types)
}

/// MimeTypeUtils.tokenize: split on commas outside double quotes; a backslash skips the next char.
fn tokenize(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    // Without any double quote Spring splits on every comma (splitByComma), backslashes included.
    let quotes = s.contains('"');
    let (mut quoted, mut start, mut skip) = (false, 0, false);
    for (i, c) in s.char_indices() {
        if skip {
            skip = false;
            continue;
        }
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            '\\' if quotes => skip = true,
            _ => {}
        }
    }
    out.push(&s[start..]);
    out.into_iter()
        .map(|t| t.trim_matches(|c| c <= ' '))
        .filter(|t| !t.is_empty())
        .collect()
}

/// MimeTypeUtils.MimeTypeParser (the ParserState machine), then the MimeType and MediaType
/// constructors' checks. None is an InvalidMediaTypeException.
fn parse_mime(input: &str) -> Option<Mt> {
    #[derive(Clone, Copy)]
    enum S {
        Initial,
        Type,
        Subtype,
        ParamSeparator,
        Whitespace,
        ParamName,
        ParamNameEnd,
        ValueStart,
        ValueToken,
        ValueQuoted,
        ValueEscaped,
    }
    fn put<'a>(params: &mut Vec<(&'a str, &'a str)>, name: &'a str, value: &'a str) -> Option<()> {
        if params.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)) {
            return None; // duplicate parameter
        }
        params.push((name, value));
        Some(())
    }
    let ws = |c: char| c == ' ' || c == '\t';
    let (mut state, mut mark) = (S::Initial, 0);
    let (mut ty, mut sub, mut name) = ("", "", "");
    let mut params: Vec<(&str, &str)> = Vec::new();
    for (i, c) in input.char_indices() {
        state = match state {
            S::Initial if ws(c) => S::Initial,
            S::Initial => {
                mark = i;
                S::Type
            }
            S::Type if c == '/' => {
                ty = &input[mark..i];
                if ty.is_empty() {
                    return None;
                }
                mark = i + 1;
                S::Subtype
            }
            S::Type if c == ';' || ws(c) => {
                (ty, sub) = bare(&input[mark..i])?;
                if c == ';' {
                    S::Whitespace
                } else {
                    S::ParamSeparator
                }
            }
            S::Type => S::Type,
            S::Subtype if c == ';' || ws(c) => {
                sub = &input[mark..i];
                if c == ';' {
                    S::Whitespace
                } else {
                    S::ParamSeparator
                }
            }
            S::Subtype => S::Subtype,
            S::ParamSeparator if ws(c) => S::ParamSeparator,
            S::ParamSeparator if c == ';' => S::Whitespace,
            S::ParamSeparator => return None,
            S::Whitespace if ws(c) || c == ';' => S::Whitespace,
            S::Whitespace if c == '=' => return None,
            S::Whitespace => {
                mark = i;
                S::ParamName
            }
            S::ParamName if c == '=' => {
                name = &input[mark..i];
                S::ValueStart
            }
            S::ParamName if ws(c) => {
                name = &input[mark..i];
                S::ParamNameEnd
            }
            S::ParamName if c == ';' => return None,
            S::ParamName => S::ParamName,
            S::ParamNameEnd if ws(c) => S::ParamNameEnd,
            S::ParamNameEnd if c == '=' => S::ValueStart,
            S::ParamNameEnd => return None,
            S::ValueStart if ws(c) => S::ValueStart,
            S::ValueStart if c == ';' => return None,
            S::ValueStart => {
                mark = i;
                if c == '"' {
                    S::ValueQuoted
                } else {
                    S::ValueToken
                }
            }
            S::ValueToken if c == ';' || ws(c) => {
                put(&mut params, name, &input[mark..i])?;
                if c == ';' {
                    S::Whitespace
                } else {
                    S::ParamSeparator
                }
            }
            S::ValueToken => S::ValueToken,
            S::ValueQuoted if c == '"' => {
                put(&mut params, name, &input[mark..=i])?;
                S::ParamSeparator
            }
            S::ValueQuoted if c == '\\' => S::ValueEscaped,
            S::ValueQuoted => S::ValueQuoted,
            S::ValueEscaped => S::ValueQuoted,
        };
    }
    match state {
        S::Initial | S::ParamName | S::ParamNameEnd | S::ValueStart => return None,
        S::Type => (ty, sub) = bare(&input[mark..])?,
        S::Subtype => sub = &input[mark..],
        S::ParamSeparator | S::Whitespace => {}
        S::ValueToken | S::ValueQuoted | S::ValueEscaped => put(&mut params, name, &input[mark..])?,
    }
    // buildMimeType, then the MimeType(type, subtype, parameters) and MediaType(MimeType) checks.
    if (ty == "*" && sub != "*") || ty.is_empty() || sub.is_empty() || !token(ty) || !token(sub) {
        return None;
    }
    for (k, v) in &params {
        if !token(k) || v.is_empty() || !(quoted(v) || token(v)) {
            return None;
        }
        if k.eq_ignore_ascii_case("charset") && charset(&unquote(v)).is_none() {
            return None;
        }
        if k.eq_ignore_ascii_case("q")
            && !java_double(&unquote(v)).is_some_and(|q| (0.0..=1.0).contains(&q))
        {
            return None;
        }
    }
    Some(Mt {
        ty: ty.to_ascii_lowercase(),
        sub: sub.to_ascii_lowercase(),
        params: params
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    })
}

/// MimeTypeParser.resolveBareType: only "*" may stand without a slash.
fn bare(s: &str) -> Option<(&'static str, &'static str)> {
    (s == "*").then_some(("*", "*"))
}

/// MimeType.TOKEN: printable ASCII minus the RFC 2616 separators.
fn token(s: &str) -> bool {
    s.bytes()
        .all(|b| (33..127).contains(&b) && !b"()<>@,;:\\\"/[]?={}".contains(&b))
}

fn quoted(s: &str) -> bool {
    s.len() >= 2
        && (s.starts_with('"') && s.ends_with('"') || s.starts_with('\'') && s.ends_with('\''))
}

/// MimeType.unquote.
fn unquote(s: &str) -> String {
    if !quoted(s) {
        return s.to_string();
    }
    let mut out = String::new();
    let mut chars = s[1..s.len() - 1].chars().peekable();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' {
            chars.next().unwrap_or('\\')
        } else {
            c
        });
    }
    out
}

/// Double.parseDouble, as far as a q value needs it: Java trims control chars and takes an
/// f/F/d/D suffix. ponytail: hexadecimal floats ("0x1p-1") are refused where Java takes them.
fn java_double(s: &str) -> Option<f64> {
    let t = s.trim_matches(|c| c <= ' ');
    let t = t.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(t);
    t.parse::<f64>().ok().filter(|q| !q.is_nan())
}

/// Charset.forName, giving the canonical name. ponytail: only the charsets below with their JDK 21
/// aliases; any other name Java knows (Shift_JIS, KOI8-R...) is refused here, making a 406 that
/// Spring would not. Add a JDK charset table if a client ever sends one.
fn charset(name: &str) -> Option<&'static str> {
    const CHARSETS: &[&[&str]] = &[
        &["UTF-8", "UTF8", "unicode-1-1-utf-8"],
        &[
            "US-ASCII",
            "646",
            "ANSI_X3.4-1968",
            "ANSI_X3.4-1986",
            "ASCII",
            "IBM367",
            "ISO646-US",
            "ISO_646.irv:1991",
            "ascii7",
            "cp367",
            "csASCII",
            "iso-ir-6",
            "iso_646.irv:1983",
            "us",
        ],
        &[
            "ISO-8859-1",
            "819",
            "8859_1",
            "IBM-819",
            "IBM819",
            "ISO8859-1",
            "ISO8859_1",
            "ISO_8859-1",
            "ISO_8859-1:1987",
            "ISO_8859_1",
            "cp819",
            "csISOLatin1",
            "iso-ir-100",
            "l1",
            "latin1",
        ],
        &["UTF-16", "UTF_16", "UnicodeBig", "unicode", "utf16"],
        &[
            "UTF-16BE",
            "ISO-10646-UCS-2",
            "UTF_16BE",
            "UnicodeBigUnmarked",
            "X-UTF-16BE",
        ],
        &[
            "UTF-16LE",
            "UTF_16LE",
            "UnicodeLittleUnmarked",
            "X-UTF-16LE",
        ],
        &["UTF-32", "UTF32", "UTF_32"],
        &["UTF-32BE", "UTF_32BE", "X-UTF-32BE"],
        &["UTF-32LE", "UTF_32LE", "X-UTF-32LE"],
        &["windows-1252", "cp1252", "cp5348", "ibm-1252", "ibm1252"],
    ];
    CHARSETS
        .iter()
        .find(|names| names.iter().any(|n| n.eq_ignore_ascii_case(name)))
        .map(|names| names[0])
}

/// MimeTypeUtils.sortBySpecificity: a bubble sort on isLessSpecific (so stable, q first).
fn sort_by_specificity(types: &mut [Mt]) {
    let n = types.len();
    for i in 0..n {
        for j in 1..n - i {
            if types[j].more_specific(&types[j - 1]) {
                types.swap(j - 1, j);
            }
        }
    }
}

/// ProduceMediaTypeExpression.match: compatible with an accepted type whose parameters agree.
fn matches_produces(p: &Mt, accepted: &[Mt]) -> bool {
    let text = |s: &str| s.chars().any(|c| !c.is_whitespace());
    accepted.iter().any(|a| {
        p.compatible(a)
            && p.params.iter().all(|(k, v)| match a.param(k) {
                Some(av) if text(v) && text(av) => v.eq_ignore_ascii_case(av),
                _ => true,
            })
    })
}

/// ProducesRequestCondition.compareTo for one-type conditions: negative when `a` wins.
fn compare_produces(a: &Mt, b: &Mt, accepted: &[Mt]) -> i32 {
    let rank = |i1: i32, i2: i32| {
        if i1 != i2 {
            i2 - i1
        } else if i1 == -1 {
            0
        } else if a.more_specific(b) {
            -1
        } else if b.more_specific(a) {
            1
        } else {
            // MimeType.compareTo. ponytail: stops at the parameter count, enough for Rock's
            // parameterless produces types.
            match (&a.ty, &a.sub).cmp(&(&b.ty, &b.sub)) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Greater => 1,
                std::cmp::Ordering::Equal => a.params.len() as i32 - b.params.len() as i32,
            }
        }
    };
    let idx = |hit: bool| if hit { 0 } else { -1 };
    for t in accepted {
        let r = rank(idx(t.same_type(a)), idx(t.same_type(b)));
        if r != 0 {
            return r;
        }
        let r = rank(idx(t.includes(a)), idx(t.includes(b)));
        if r != 0 {
            return r;
        }
    }
    0
}

/// writeWithMessageConverters: the compatible types, most specific first, first concrete wins.
fn select(accepted: &[Mt], producible: &[Mt]) -> Option<Mt> {
    let mut compatible: Vec<Mt> = Vec::new();
    for a in accepted {
        for p in producible.iter().filter(|p| a.compatible(p)) {
            // getMostSpecificMediaType: the producible type carrying the accepted q value.
            let mut p = p.clone();
            if let Some(q) = a.param("q") {
                p.params.push(("q".into(), q.into()));
            }
            let m = if p.more_specific(a) { p } else { a.clone() };
            if !compatible.iter().any(|c| c.equals(&m)) {
                compatible.push(m);
            }
        }
    }
    sort_by_specificity(&mut compatible);
    compatible.into_iter().find_map(|m| {
        if m.concrete() {
            Some(m.without_quality())
        } else if m.sub == "*" && (m.ty == "*" || m.ty == "application") {
            Some(fixed("application/octet-stream"))
        } else {
            None
        }
    })
}

/// The first converter that can write `selected`, and the Content-Type it sets
/// (AbstractHttpMessageConverter.addDefaultHeaders and the converters' overrides).
fn write(selected: Mt, body: Body) -> Option<String> {
    match body {
        // JacksonJsonHttpMessageConverter.canWrite: a JSON type, in a charset JsonEncoding knows.
        Body::Json => {
            let json = fixed("application/json").compatible(&selected)
                || fixed("application/*+json").compatible(&selected);
            let encoding = selected.param("charset").and_then(|c| charset(&unquote(c)));
            let encodable = encoding.is_none_or(|c| {
                [
                    "UTF-8", "UTF-16BE", "UTF-16LE", "UTF-32BE", "UTF-32LE", "US-ASCII",
                ]
                .contains(&c)
            });
            (json && encodable).then(|| selected.render())
        }
        // ByteArrayHttpMessageConverter takes anything and adds nothing.
        Body::Bytes => Some(selected.render()),
        // StringHttpMessageConverter: octet-stream becomes text/plain, and every type but JSON
        // gets charset=UTF-8 when it has no charset.
        Body::Text => {
            let json = fixed("application/json").compatible(&selected)
                || fixed("application/*+json").compatible(&selected);
            let mut ct = if selected.equals(&fixed("application/octet-stream")) {
                fixed("text/plain")
            } else {
                selected
            };
            if !json && ct.param("charset").is_none() {
                ct.params.push(("charset".into(), "UTF-8".into()));
            }
            Some(ct.render())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Body::*;
    use Negotiation::*;

    #[test]
    fn rock_observed() {
        let json = |a: &str| negotiate(Some(a), &[], Json);
        assert_eq!(json("text/plain"), Err(NotAcceptable));
        assert_eq!(json("application/xml"), Err(NotAcceptable));
        assert_eq!(
            json("application/*+json").as_deref(),
            Ok("application/json")
        );
        assert_eq!(
            json("application/vnd.x+json").as_deref(),
            Ok("application/vnd.x+json")
        );
        assert_eq!(json("application/*").as_deref(), Ok("application/json"));
        assert_eq!(
            json("text/html, application/json;q=0.5").as_deref(),
            Ok("application/json")
        );
        assert_eq!(
            json("application/json;q=0").as_deref(),
            Ok("application/json")
        );
        assert_eq!(
            negotiate(Some("text/*"), &["text/plain"], Text).as_deref(),
            Ok("text/plain;charset=UTF-8")
        );
        assert_eq!(
            negotiate(Some("application/json"), &["text/plain"], Text),
            Err(NotAcceptable)
        );
        for a in ["*/*", "application/*"] {
            let ct = negotiate(Some(a), &["application/octet-stream"], Bytes);
            assert_eq!(ct.as_deref(), Ok("application/octet-stream"));
        }
        for a in [
            None,
            Some("*/*"),
            Some("application/json"),
            Some("application/*"),
            Some("application/*+json"),
        ] {
            assert_eq!(
                negotiate(a, &["application/json"], Json).as_deref(),
                Ok("application/json")
            );
        }
    }

    #[test]
    fn statuses() {
        assert_eq!(NotAcceptable.status(), 406);
        assert_eq!(InvalidAccept.status(), 406);
        assert_eq!(NotWritable.status(), 500);
    }

    fn render_all(accept: &str) -> Option<String> {
        let types = parse_accept(Some(accept)).ok()?;
        Some(format!(
            "[{}]",
            types.iter().map(Mt::render).collect::<Vec<_>>().join(", ")
        ))
    }

    /// (Accept, HeaderContentNegotiationStrategy.resolveMediaTypes as List.toString, or None
    /// when Spring throws).
    #[test]
    fn parse_vectors() {
        let mut bad = Vec::new();
        for (accept, want) in PARSE {
            let got = render_all(accept);
            if got.as_deref() != *want {
                bad.push(format!("{accept:?}: got {got:?}, Spring {want:?}"));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// (Accept, produces, body, what the real RequestResponseBodyMethodProcessor wrote).
    #[test]
    fn negotiate_vectors() {
        let mut bad = Vec::new();
        for (accept, produces, body, want) in NEGOTIATE {
            let got = negotiate(*accept, produces, *body);
            if got.as_deref().map_err(|e| *e) != *want {
                bad.push(format!(
                    "{accept:?} {produces:?} {body:?}: got {got:?}, Spring {want:?}"
                ));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// (Accept, one produces type per handler, the handler Spring's mapping picks).
    #[test]
    fn pick_vectors() {
        let mut bad = Vec::new();
        for (accept, produces, want) in PICK {
            let got = pick_handler(*accept, produces);
            if got != *want {
                bad.push(format!(
                    "{accept:?} {produces:?}: got {got:?}, Spring {want:?}"
                ));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[rustfmt::skip]
    const PARSE: &[(&str, Option<&str>)] = &[
        ("", Some("[*/*]")),
        ("   ", Some("[*/*]")),
        ("*/*", Some("[*/*]")),
        ("*", Some("[*/*]")),
        ("*;q=0.5", Some("[*/*;q=0.5]")),
        ("*/json", None),
        ("application/*", Some("[application/*]")),
        ("application/*+json", Some("[application/*+json]")),
        ("application/json", Some("[application/json]")),
        ("application/JSON", Some("[application/json]")),
        ("Application/Json", Some("[application/json]")),
        ("APPLICATION/*", Some("[application/*]")),
        ("application/vnd.x+json", Some("[application/vnd.x+json]")),
        ("application/vnd.x+json;v=1", Some("[application/vnd.x+json;v=1]")),
        ("application/json;q=0", Some("[application/json;q=0]")),
        ("application/json;q=0.0", Some("[application/json;q=0.0]")),
        ("application/json;q=1", Some("[application/json;q=1]")),
        ("application/json;q=1.0", Some("[application/json;q=1.0]")),
        ("application/json;q=1.5", None),
        ("application/json;q=-0.1", None),
        ("application/json;q=abc", None),
        ("application/json;q=", None),
        ("application/json;q", None),
        ("application/json;q=0.5f", Some("[application/json;q=0.5f]")),
        ("application/json;q=.5", Some("[application/json;q=.5]")),
        ("application/json;q=\"0.5\"", Some("[application/json;q=\"0.5\"]")),
        ("application/json;q='0.5'", Some("[application/json;q='0.5']")),
        ("application/json;Q=0.5", Some("[application/json;Q=0.5]")),
        ("application/json;q=NaN", None),
        ("application/json;q=1e-1", Some("[application/json;q=1e-1]")),
        ("text/plain", Some("[text/plain]")),
        ("text/*", Some("[text/*]")),
        ("text/html", Some("[text/html]")),
        ("application/xml", Some("[application/xml]")),
        ("image/png", Some("[image/png]")),
        ("application/octet-stream", Some("[application/octet-stream]")),
        ("text/html, application/json;q=0.5", Some("[text/html, application/json;q=0.5]")),
        ("text/html;q=0.9, application/json;q=0.5", Some("[text/html;q=0.9, application/json;q=0.5]")),
        ("application/json;q=0.1, text/plain", Some("[text/plain, application/json;q=0.1]")),
        ("application/xml, application/json", Some("[application/xml, application/json]")),
        ("application/json, application/xml", Some("[application/json, application/xml]")),
        ("text/plain, */*;q=0.1", Some("[text/plain, */*;q=0.1]")),
        ("*/*;q=0.1, text/plain", Some("[text/plain, */*;q=0.1]")),
        ("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8", Some("[text/html, application/xhtml+xml, image/avif, image/webp, application/xml;q=0.9, */*;q=0.8]")),
        ("application/json,,", Some("[application/json]")),
        (",application/json", Some("[application/json]")),
        (",,,", Some("[*/*]")),
        ("application/json, ,text/plain", Some("[application/json, text/plain]")),
        ("application/json,", Some("[application/json]")),
        (" application/json ", Some("[application/json]")),
        ("application", None),
        ("application/", None),
        ("/json", None),
        ("application/json/x", None),
        ("application/js on", None),
        ("application /json", None),
        ("application/json ;charset=UTF-8", Some("[application/json;charset=UTF-8]")),
        ("application/json; charset=UTF-8", Some("[application/json;charset=UTF-8]")),
        ("application/json;charset=UTF-8", Some("[application/json;charset=UTF-8]")),
        ("application/json;charset=utf8", Some("[application/json;charset=utf8]")),
        ("application/json;charset=utf-16", Some("[application/json;charset=utf-16]")),
        ("application/json;charset=UTF-16BE", Some("[application/json;charset=UTF-16BE]")),
        ("application/json;charset=us-ascii", Some("[application/json;charset=us-ascii]")),
        ("application/json;charset=ISO-8859-1", Some("[application/json;charset=ISO-8859-1]")),
        ("application/json;charset=latin1", Some("[application/json;charset=latin1]")),
        ("application/json;charset=windows-1252", Some("[application/json;charset=windows-1252]")),
        ("application/json;charset=foo", None),
        ("application/json;charset=\"UTF-8\"", Some("[application/json;charset=\"UTF-8\"]")),
        ("application/json;charset=", None),
        ("application/json;foo=bar", Some("[application/json;foo=bar]")),
        ("application/json;foo=bar;q=0.5", Some("[application/json;foo=bar;q=0.5]")),
        ("application/json;foo=bar;foo=baz", None),
        ("application/json;foo=bar;FOO=baz", None),
        ("application/json;foo=\"a,b\"", Some("[application/json;foo=\"a,b\"]")),
        ("application/json;foo=\"a,b\", text/plain", Some("[application/json;foo=\"a,b\", text/plain]")),
        ("application/json;foo=\"a\\\"b\"", Some("[application/json;foo=\"a\\\"b\"]")),
        ("application/json;foo=\"unterminated", None),
        ("application/json;foo=\"a\\", None),
        ("application/json;foo=a\\,text/plain", None),
        ("application/json;foo=\"x\";bar=y", Some("[application/json;foo=\"x\";bar=y]")),
        ("application/json;foo=\"x\"bar", None),
        ("application/json;=x", None),
        ("application/json;;foo=bar", Some("[application/json;foo=bar]")),
        ("application/json;", Some("[application/json]")),
        ("application/json; ;", Some("[application/json]")),
        ("application/json;foo = bar", Some("[application/json;foo=bar]")),
        ("application/json;foo= bar", Some("[application/json;foo=bar]")),
        ("application/json;foo =bar", Some("[application/json;foo=bar]")),
        ("application/json;foo bar=x", None),
        ("application/json;foo=bar baz", None),
        ("application/json;f(o)=x", None),
        ("application/json;foo=b@r", None),
        ("application/*;foo=bar", Some("[application/*;foo=bar]")),
        ("*/*;foo=bar", Some("[*/*;foo=bar]")),
        ("application/json\t;q=0.5", Some("[application/json;q=0.5]")),
        ("\tapplication/json", Some("[application/json]")),
        ("application/js\u{f6}n", None),
        ("application/json;x=\"\u{f6}\"", Some("[application/json;x=\"\u{f6}\"]")),
        ("application/problem+json", Some("[application/problem+json]")),
        ("application/*+xml", Some("[application/*+xml]")),
        ("application/x+json+xml", Some("[application/x+json+xml]")),
        ("application/+json", Some("[application/+json]")),
        ("application/*+", Some("[application/*+]")),
        ("text/plain;format=flowed", Some("[text/plain;format=flowed]")),
        ("application/json;q=0.5, application/json", Some("[application/json, application/json;q=0.5]")),
        ("application/json, application/json;q=0.5", Some("[application/json, application/json;q=0.5]")),
        ("application/json;q=0.5, application/*+json;q=0.9", Some("[application/*+json;q=0.9, application/json;q=0.5]")),
        ("application/*, application/json;q=0.1", Some("[application/*, application/json;q=0.1]")),
        ("application/*;q=0.1, application/json;q=0.2", Some("[application/json;q=0.2, application/*;q=0.1]")),
        ("application/octet-stream, application/json", Some("[application/octet-stream, application/json]")),
        ("application/json, application/octet-stream", Some("[application/json, application/octet-stream]")),
        ("application/octet-stream;q=0.9, application/json", Some("[application/json, application/octet-stream;q=0.9]")),
        ("text/*, application/*", Some("[text/*, application/*]")),
        ("text/plain;q=0, application/json;q=0", Some("[text/plain;q=0, application/json;q=0]")),
        ("*/*;q=0", Some("[*/*;q=0]")),
        ("text/plain;charset=ISO-8859-1", Some("[text/plain;charset=ISO-8859-1]")),
        ("text/plain;charset=UTF-8", Some("[text/plain;charset=UTF-8]")),
        ("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49", Some("[a/b0, a/b1, a/b2, a/b3, a/b4, a/b5, a/b6, a/b7, a/b8, a/b9, a/b10, a/b11, a/b12, a/b13, a/b14, a/b15, a/b16, a/b17, a/b18, a/b19, a/b20, a/b21, a/b22, a/b23, a/b24, a/b25, a/b26, a/b27, a/b28, a/b29, a/b30, a/b31, a/b32, a/b33, a/b34, a/b35, a/b36, a/b37, a/b38, a/b39, a/b40, a/b41, a/b42, a/b43, a/b44, a/b45, a/b46, a/b47, a/b48, a/b49]")),
        ("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49,a/b50", None),
        ("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,application/json", Some("[a/b0, a/b1, a/b2, a/b3, a/b4, a/b5, a/b6, a/b7, a/b8, a/b9, a/b10, a/b11, a/b12, a/b13, a/b14, a/b15, a/b16, a/b17, a/b18, a/b19, a/b20, a/b21, a/b22, a/b23, a/b24, a/b25, a/b26, a/b27, a/b28, a/b29, a/b30, a/b31, a/b32, a/b33, a/b34, a/b35, a/b36, a/b37, a/b38, a/b39, a/b40, a/b41, a/b42, a/b43, a/b44, a/b45, a/b46, a/b47, a/b48, application/json]")),
        ("application/json;a=1;b=2, application/json;a=1, application/json", Some("[application/json;a=1;b=2, application/json;a=1, application/json]")),
        ("application/json, application/json;a=1", Some("[application/json;a=1, application/json]")),
        ("application/vnd.x+json, application/json", Some("[application/vnd.x+json, application/json]")),
        ("application/json, application/vnd.x+json", Some("[application/json, application/vnd.x+json]")),
        ("application/*+json;q=0.9, application/vnd.y+json;q=0.9", Some("[application/vnd.y+json;q=0.9, application/*+json;q=0.9]")),
    ];

    type NegotiateCase = (
        Option<&'static str>,
        &'static [&'static str],
        Body,
        Result<&'static str, Negotiation>,
    );
    #[rustfmt::skip]
    const NEGOTIATE: &[NegotiateCase] = &[
        (None, &[], Json, Ok("application/json")),
        (None, &[], Text, Ok("text/plain;charset=UTF-8")),
        (None, &[], Bytes, Ok("application/octet-stream")),
        (None, &["application/json"], Json, Ok("application/json")),
        (None, &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (None, &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some(""), &[], Json, Ok("application/json")),
        (Some(""), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some(""), &[], Bytes, Ok("application/octet-stream")),
        (Some(""), &["application/json"], Json, Ok("application/json")),
        (Some(""), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some(""), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("   "), &[], Json, Ok("application/json")),
        (Some("   "), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("   "), &[], Bytes, Ok("application/octet-stream")),
        (Some("   "), &["application/json"], Json, Ok("application/json")),
        (Some("   "), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("   "), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("*/*"), &[], Json, Ok("application/json")),
        (Some("*/*"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*/*"), &[], Bytes, Ok("application/octet-stream")),
        (Some("*/*"), &["application/json"], Json, Ok("application/json")),
        (Some("*/*"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*/*"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("*"), &[], Json, Ok("application/json")),
        (Some("*"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*"), &[], Bytes, Ok("application/octet-stream")),
        (Some("*"), &["application/json"], Json, Ok("application/json")),
        (Some("*"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("*;q=0.5"), &[], Json, Ok("application/json")),
        (Some("*;q=0.5"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*;q=0.5"), &[], Bytes, Ok("application/octet-stream")),
        (Some("*;q=0.5"), &["application/json"], Json, Ok("application/json")),
        (Some("*;q=0.5"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*;q=0.5"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("*/json"), &[], Json, Err(InvalidAccept)),
        (Some("*/json"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/*"), &[], Json, Ok("application/json")),
        (Some("application/*"), &[], Text, Ok("application/json")),
        (Some("application/*"), &[], Bytes, Ok("application/octet-stream")),
        (Some("application/*"), &["application/json"], Json, Ok("application/json")),
        (Some("application/*"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/*"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("application/*+json"), &[], Json, Ok("application/json")),
        (Some("application/*+json"), &[], Text, Ok("application/json")),
        (Some("application/*+json"), &[], Bytes, Ok("application/json")),
        (Some("application/*+json"), &["application/json"], Json, Ok("application/json")),
        (Some("application/*+json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/*+json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json"), &[], Json, Ok("application/json")),
        (Some("application/json"), &[], Text, Ok("application/json")),
        (Some("application/json"), &[], Bytes, Ok("application/json")),
        (Some("application/json"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/JSON"), &[], Json, Ok("application/json")),
        (Some("application/JSON"), &[], Text, Ok("application/json")),
        (Some("application/JSON"), &[], Bytes, Ok("application/json")),
        (Some("application/JSON"), &["application/json"], Json, Ok("application/json")),
        (Some("application/JSON"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/JSON"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("Application/Json"), &[], Json, Ok("application/json")),
        (Some("Application/Json"), &[], Text, Ok("application/json")),
        (Some("Application/Json"), &[], Bytes, Ok("application/json")),
        (Some("Application/Json"), &["application/json"], Json, Ok("application/json")),
        (Some("Application/Json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("Application/Json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("APPLICATION/*"), &[], Json, Ok("application/json")),
        (Some("APPLICATION/*"), &[], Text, Ok("application/json")),
        (Some("APPLICATION/*"), &[], Bytes, Ok("application/octet-stream")),
        (Some("APPLICATION/*"), &["application/json"], Json, Ok("application/json")),
        (Some("APPLICATION/*"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("APPLICATION/*"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("application/vnd.x+json"), &[], Json, Ok("application/vnd.x+json")),
        (Some("application/vnd.x+json"), &[], Text, Ok("application/vnd.x+json")),
        (Some("application/vnd.x+json"), &[], Bytes, Ok("application/vnd.x+json")),
        (Some("application/vnd.x+json"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("application/vnd.x+json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/vnd.x+json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/vnd.x+json;v=1"), &[], Json, Ok("application/vnd.x+json;v=1")),
        (Some("application/vnd.x+json;v=1"), &[], Text, Ok("application/vnd.x+json;v=1")),
        (Some("application/vnd.x+json;v=1"), &[], Bytes, Ok("application/vnd.x+json;v=1")),
        (Some("application/vnd.x+json;v=1"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("application/vnd.x+json;v=1"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/vnd.x+json;v=1"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=0"), &[], Json, Ok("application/json")),
        (Some("application/json;q=0"), &[], Text, Ok("application/json")),
        (Some("application/json;q=0"), &[], Bytes, Ok("application/json")),
        (Some("application/json;q=0"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=0"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q=0"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=0.0"), &[], Json, Ok("application/json")),
        (Some("application/json;q=0.0"), &[], Text, Ok("application/json")),
        (Some("application/json;q=0.0"), &[], Bytes, Ok("application/json")),
        (Some("application/json;q=0.0"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=0.0"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q=0.0"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=1"), &[], Json, Ok("application/json")),
        (Some("application/json;q=1"), &[], Text, Ok("application/json")),
        (Some("application/json;q=1"), &[], Bytes, Ok("application/json")),
        (Some("application/json;q=1"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=1"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q=1"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=1.0"), &[], Json, Ok("application/json")),
        (Some("application/json;q=1.0"), &[], Text, Ok("application/json")),
        (Some("application/json;q=1.0"), &[], Bytes, Ok("application/json")),
        (Some("application/json;q=1.0"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=1.0"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q=1.0"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=1.5"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;q=1.5"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;q=-0.1"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;q=-0.1"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;q=abc"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;q=abc"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;q="), &[], Json, Err(InvalidAccept)),
        (Some("application/json;q="), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;q"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;q"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;q=0.5f"), &[], Json, Ok("application/json")),
        (Some("application/json;q=0.5f"), &[], Text, Ok("application/json")),
        (Some("application/json;q=0.5f"), &[], Bytes, Ok("application/json")),
        (Some("application/json;q=0.5f"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=0.5f"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q=0.5f"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=.5"), &[], Json, Ok("application/json")),
        (Some("application/json;q=.5"), &[], Text, Ok("application/json")),
        (Some("application/json;q=.5"), &[], Bytes, Ok("application/json")),
        (Some("application/json;q=.5"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=.5"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q=.5"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=\"0.5\""), &[], Json, Ok("application/json")),
        (Some("application/json;q=\"0.5\""), &[], Text, Ok("application/json")),
        (Some("application/json;q=\"0.5\""), &[], Bytes, Ok("application/json")),
        (Some("application/json;q=\"0.5\""), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=\"0.5\""), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q=\"0.5\""), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q='0.5'"), &[], Json, Ok("application/json")),
        (Some("application/json;q='0.5'"), &[], Text, Ok("application/json")),
        (Some("application/json;q='0.5'"), &[], Bytes, Ok("application/json")),
        (Some("application/json;q='0.5'"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q='0.5'"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q='0.5'"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;Q=0.5"), &[], Json, Ok("application/json")),
        (Some("application/json;Q=0.5"), &[], Text, Ok("application/json")),
        (Some("application/json;Q=0.5"), &[], Bytes, Ok("application/json")),
        (Some("application/json;Q=0.5"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;Q=0.5"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;Q=0.5"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=NaN"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;q=NaN"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;q=1e-1"), &[], Json, Ok("application/json")),
        (Some("application/json;q=1e-1"), &[], Text, Ok("application/json")),
        (Some("application/json;q=1e-1"), &[], Bytes, Ok("application/json")),
        (Some("application/json;q=1e-1"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=1e-1"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q=1e-1"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("text/plain"), &[], Json, Err(NotAcceptable)),
        (Some("text/plain"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/plain"), &[], Bytes, Ok("text/plain")),
        (Some("text/plain"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("text/plain"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/plain"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("text/*"), &[], Json, Err(NotAcceptable)),
        (Some("text/*"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/*"), &[], Bytes, Err(NotAcceptable)),
        (Some("text/*"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("text/*"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/*"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("text/html"), &[], Json, Err(NotAcceptable)),
        (Some("text/html"), &[], Text, Ok("text/html;charset=UTF-8")),
        (Some("text/html"), &[], Bytes, Ok("text/html")),
        (Some("text/html"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("text/html"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("text/html"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/xml"), &[], Json, Err(NotAcceptable)),
        (Some("application/xml"), &[], Text, Ok("application/xml;charset=UTF-8")),
        (Some("application/xml"), &[], Bytes, Ok("application/xml")),
        (Some("application/xml"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("application/xml"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/xml"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("image/png"), &[], Json, Err(NotAcceptable)),
        (Some("image/png"), &[], Text, Ok("image/png;charset=UTF-8")),
        (Some("image/png"), &[], Bytes, Ok("image/png")),
        (Some("image/png"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("image/png"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("image/png"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/octet-stream"), &[], Json, Err(NotAcceptable)),
        (Some("application/octet-stream"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("application/octet-stream"), &[], Bytes, Ok("application/octet-stream")),
        (Some("application/octet-stream"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("application/octet-stream"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/octet-stream"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("text/html, application/json;q=0.5"), &[], Json, Ok("application/json")),
        (Some("text/html, application/json;q=0.5"), &[], Text, Ok("text/html;charset=UTF-8")),
        (Some("text/html, application/json;q=0.5"), &[], Bytes, Ok("text/html")),
        (Some("text/html, application/json;q=0.5"), &["application/json"], Json, Ok("application/json")),
        (Some("text/html, application/json;q=0.5"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("text/html, application/json;q=0.5"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("text/html;q=0.9, application/json;q=0.5"), &[], Json, Ok("application/json")),
        (Some("text/html;q=0.9, application/json;q=0.5"), &[], Text, Ok("text/html;charset=UTF-8")),
        (Some("text/html;q=0.9, application/json;q=0.5"), &[], Bytes, Ok("text/html")),
        (Some("text/html;q=0.9, application/json;q=0.5"), &["application/json"], Json, Ok("application/json")),
        (Some("text/html;q=0.9, application/json;q=0.5"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("text/html;q=0.9, application/json;q=0.5"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=0.1, text/plain"), &[], Json, Ok("application/json")),
        (Some("application/json;q=0.1, text/plain"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("application/json;q=0.1, text/plain"), &[], Bytes, Ok("text/plain")),
        (Some("application/json;q=0.1, text/plain"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=0.1, text/plain"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("application/json;q=0.1, text/plain"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/xml, application/json"), &[], Json, Ok("application/json")),
        (Some("application/xml, application/json"), &[], Text, Ok("application/xml;charset=UTF-8")),
        (Some("application/xml, application/json"), &[], Bytes, Ok("application/xml")),
        (Some("application/xml, application/json"), &["application/json"], Json, Ok("application/json")),
        (Some("application/xml, application/json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/xml, application/json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json, application/xml"), &[], Json, Ok("application/json")),
        (Some("application/json, application/xml"), &[], Text, Ok("application/json")),
        (Some("application/json, application/xml"), &[], Bytes, Ok("application/json")),
        (Some("application/json, application/xml"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json, application/xml"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json, application/xml"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("text/plain, */*;q=0.1"), &[], Json, Ok("application/json")),
        (Some("text/plain, */*;q=0.1"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/plain, */*;q=0.1"), &[], Bytes, Ok("text/plain")),
        (Some("text/plain, */*;q=0.1"), &["application/json"], Json, Ok("application/json")),
        (Some("text/plain, */*;q=0.1"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/plain, */*;q=0.1"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("*/*;q=0.1, text/plain"), &[], Json, Ok("application/json")),
        (Some("*/*;q=0.1, text/plain"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*/*;q=0.1, text/plain"), &[], Bytes, Ok("text/plain")),
        (Some("*/*;q=0.1, text/plain"), &["application/json"], Json, Ok("application/json")),
        (Some("*/*;q=0.1, text/plain"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*/*;q=0.1, text/plain"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"), &[], Json, Ok("application/json")),
        (Some("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"), &[], Text, Ok("text/html;charset=UTF-8")),
        (Some("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"), &[], Bytes, Ok("text/html")),
        (Some("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"), &["application/json"], Json, Ok("application/json")),
        (Some("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("application/json,,"), &[], Json, Ok("application/json")),
        (Some("application/json,,"), &[], Text, Ok("application/json")),
        (Some("application/json,,"), &[], Bytes, Ok("application/json")),
        (Some("application/json,,"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json,,"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json,,"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some(",application/json"), &[], Json, Ok("application/json")),
        (Some(",application/json"), &[], Text, Ok("application/json")),
        (Some(",application/json"), &[], Bytes, Ok("application/json")),
        (Some(",application/json"), &["application/json"], Json, Ok("application/json")),
        (Some(",application/json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some(",application/json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some(",,,"), &[], Json, Ok("application/json")),
        (Some(",,,"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some(",,,"), &[], Bytes, Ok("application/octet-stream")),
        (Some(",,,"), &["application/json"], Json, Ok("application/json")),
        (Some(",,,"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some(",,,"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("application/json, ,text/plain"), &[], Json, Ok("application/json")),
        (Some("application/json, ,text/plain"), &[], Text, Ok("application/json")),
        (Some("application/json, ,text/plain"), &[], Bytes, Ok("application/json")),
        (Some("application/json, ,text/plain"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json, ,text/plain"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("application/json, ,text/plain"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json,"), &[], Json, Ok("application/json")),
        (Some("application/json,"), &[], Text, Ok("application/json")),
        (Some("application/json,"), &[], Bytes, Ok("application/json")),
        (Some("application/json,"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json,"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json,"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some(" application/json "), &[], Json, Ok("application/json")),
        (Some(" application/json "), &[], Text, Ok("application/json")),
        (Some(" application/json "), &[], Bytes, Ok("application/json")),
        (Some(" application/json "), &["application/json"], Json, Ok("application/json")),
        (Some(" application/json "), &["text/plain"], Text, Err(NotAcceptable)),
        (Some(" application/json "), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application"), &[], Json, Err(InvalidAccept)),
        (Some("application"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/"), &[], Json, Err(InvalidAccept)),
        (Some("application/"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("/json"), &[], Json, Err(InvalidAccept)),
        (Some("/json"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json/x"), &[], Json, Err(InvalidAccept)),
        (Some("application/json/x"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/js on"), &[], Json, Err(InvalidAccept)),
        (Some("application/js on"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application /json"), &[], Json, Err(InvalidAccept)),
        (Some("application /json"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json ;charset=UTF-8"), &[], Json, Ok("application/json;charset=UTF-8")),
        (Some("application/json ;charset=UTF-8"), &[], Text, Ok("application/json;charset=UTF-8")),
        (Some("application/json ;charset=UTF-8"), &[], Bytes, Ok("application/json;charset=UTF-8")),
        (Some("application/json ;charset=UTF-8"), &["application/json"], Json, Ok("application/json;charset=UTF-8")),
        (Some("application/json ;charset=UTF-8"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json ;charset=UTF-8"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json; charset=UTF-8"), &[], Json, Ok("application/json;charset=UTF-8")),
        (Some("application/json; charset=UTF-8"), &[], Text, Ok("application/json;charset=UTF-8")),
        (Some("application/json; charset=UTF-8"), &[], Bytes, Ok("application/json;charset=UTF-8")),
        (Some("application/json; charset=UTF-8"), &["application/json"], Json, Ok("application/json;charset=UTF-8")),
        (Some("application/json; charset=UTF-8"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json; charset=UTF-8"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;charset=UTF-8"), &[], Json, Ok("application/json;charset=UTF-8")),
        (Some("application/json;charset=UTF-8"), &[], Text, Ok("application/json;charset=UTF-8")),
        (Some("application/json;charset=UTF-8"), &[], Bytes, Ok("application/json;charset=UTF-8")),
        (Some("application/json;charset=UTF-8"), &["application/json"], Json, Ok("application/json;charset=UTF-8")),
        (Some("application/json;charset=UTF-8"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;charset=UTF-8"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;charset=utf8"), &[], Json, Ok("application/json;charset=utf8")),
        (Some("application/json;charset=utf8"), &[], Text, Ok("application/json;charset=utf8")),
        (Some("application/json;charset=utf8"), &[], Bytes, Ok("application/json;charset=utf8")),
        (Some("application/json;charset=utf8"), &["application/json"], Json, Ok("application/json;charset=utf8")),
        (Some("application/json;charset=utf8"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;charset=utf8"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;charset=utf-16"), &[], Json, Err(NotAcceptable)),
        (Some("application/json;charset=utf-16"), &[], Text, Ok("application/json;charset=utf-16")),
        (Some("application/json;charset=utf-16"), &[], Bytes, Ok("application/json;charset=utf-16")),
        (Some("application/json;charset=utf-16"), &["application/json"], Json, Err(NotWritable)),
        (Some("application/json;charset=utf-16"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;charset=utf-16"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;charset=UTF-16BE"), &[], Json, Ok("application/json;charset=UTF-16BE")),
        (Some("application/json;charset=UTF-16BE"), &[], Text, Ok("application/json;charset=UTF-16BE")),
        (Some("application/json;charset=UTF-16BE"), &[], Bytes, Ok("application/json;charset=UTF-16BE")),
        (Some("application/json;charset=UTF-16BE"), &["application/json"], Json, Ok("application/json;charset=UTF-16BE")),
        (Some("application/json;charset=UTF-16BE"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;charset=UTF-16BE"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;charset=us-ascii"), &[], Json, Ok("application/json;charset=us-ascii")),
        (Some("application/json;charset=us-ascii"), &[], Text, Ok("application/json;charset=us-ascii")),
        (Some("application/json;charset=us-ascii"), &[], Bytes, Ok("application/json;charset=us-ascii")),
        (Some("application/json;charset=us-ascii"), &["application/json"], Json, Ok("application/json;charset=us-ascii")),
        (Some("application/json;charset=us-ascii"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;charset=us-ascii"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;charset=ISO-8859-1"), &[], Json, Err(NotAcceptable)),
        (Some("application/json;charset=ISO-8859-1"), &[], Text, Ok("application/json;charset=ISO-8859-1")),
        (Some("application/json;charset=ISO-8859-1"), &[], Bytes, Ok("application/json;charset=ISO-8859-1")),
        (Some("application/json;charset=ISO-8859-1"), &["application/json"], Json, Err(NotWritable)),
        (Some("application/json;charset=ISO-8859-1"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;charset=ISO-8859-1"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;charset=latin1"), &[], Json, Err(NotAcceptable)),
        (Some("application/json;charset=latin1"), &[], Text, Ok("application/json;charset=latin1")),
        (Some("application/json;charset=latin1"), &[], Bytes, Ok("application/json;charset=latin1")),
        (Some("application/json;charset=latin1"), &["application/json"], Json, Err(NotWritable)),
        (Some("application/json;charset=latin1"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;charset=latin1"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;charset=windows-1252"), &[], Json, Err(NotAcceptable)),
        (Some("application/json;charset=windows-1252"), &[], Text, Ok("application/json;charset=windows-1252")),
        (Some("application/json;charset=windows-1252"), &[], Bytes, Ok("application/json;charset=windows-1252")),
        (Some("application/json;charset=windows-1252"), &["application/json"], Json, Err(NotWritable)),
        (Some("application/json;charset=windows-1252"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;charset=windows-1252"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;charset=foo"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;charset=foo"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;charset=\"UTF-8\""), &[], Json, Ok("application/json;charset=\"UTF-8\"")),
        (Some("application/json;charset=\"UTF-8\""), &[], Text, Ok("application/json;charset=\"UTF-8\"")),
        (Some("application/json;charset=\"UTF-8\""), &[], Bytes, Ok("application/json;charset=\"UTF-8\"")),
        (Some("application/json;charset=\"UTF-8\""), &["application/json"], Json, Ok("application/json;charset=\"UTF-8\"")),
        (Some("application/json;charset=\"UTF-8\""), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;charset=\"UTF-8\""), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;charset="), &[], Json, Err(InvalidAccept)),
        (Some("application/json;charset="), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;foo=bar"), &[], Json, Ok("application/json;foo=bar")),
        (Some("application/json;foo=bar"), &[], Text, Ok("application/json;foo=bar")),
        (Some("application/json;foo=bar"), &[], Bytes, Ok("application/json;foo=bar")),
        (Some("application/json;foo=bar"), &["application/json"], Json, Ok("application/json;foo=bar")),
        (Some("application/json;foo=bar"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;foo=bar"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;foo=bar;q=0.5"), &[], Json, Ok("application/json;foo=bar")),
        (Some("application/json;foo=bar;q=0.5"), &[], Text, Ok("application/json;foo=bar")),
        (Some("application/json;foo=bar;q=0.5"), &[], Bytes, Ok("application/json;foo=bar")),
        (Some("application/json;foo=bar;q=0.5"), &["application/json"], Json, Ok("application/json;foo=bar")),
        (Some("application/json;foo=bar;q=0.5"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;foo=bar;q=0.5"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;foo=bar;foo=baz"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;foo=bar;foo=baz"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;foo=bar;FOO=baz"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;foo=bar;FOO=baz"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;foo=\"a,b\""), &[], Json, Ok("application/json;foo=\"a,b\"")),
        (Some("application/json;foo=\"a,b\""), &[], Text, Ok("application/json;foo=\"a,b\"")),
        (Some("application/json;foo=\"a,b\""), &[], Bytes, Ok("application/json;foo=\"a,b\"")),
        (Some("application/json;foo=\"a,b\""), &["application/json"], Json, Ok("application/json;foo=\"a,b\"")),
        (Some("application/json;foo=\"a,b\""), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;foo=\"a,b\""), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;foo=\"a,b\", text/plain"), &[], Json, Ok("application/json;foo=\"a,b\"")),
        (Some("application/json;foo=\"a,b\", text/plain"), &[], Text, Ok("application/json;foo=\"a,b\"")),
        (Some("application/json;foo=\"a,b\", text/plain"), &[], Bytes, Ok("application/json;foo=\"a,b\"")),
        (Some("application/json;foo=\"a,b\", text/plain"), &["application/json"], Json, Ok("application/json;foo=\"a,b\"")),
        (Some("application/json;foo=\"a,b\", text/plain"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("application/json;foo=\"a,b\", text/plain"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;foo=\"a\\\"b\""), &[], Json, Ok("application/json;foo=\"a\\\"b\"")),
        (Some("application/json;foo=\"a\\\"b\""), &[], Text, Ok("application/json;foo=\"a\\\"b\"")),
        (Some("application/json;foo=\"a\\\"b\""), &[], Bytes, Ok("application/json;foo=\"a\\\"b\"")),
        (Some("application/json;foo=\"a\\\"b\""), &["application/json"], Json, Ok("application/json;foo=\"a\\\"b\"")),
        (Some("application/json;foo=\"a\\\"b\""), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;foo=\"a\\\"b\""), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;foo=\"unterminated"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;foo=\"unterminated"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;foo=\"a\\"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;foo=\"a\\"), &[], Text, Err(InvalidAccept)),
        (Some("application/json;foo=\"a\\"), &[], Bytes, Err(InvalidAccept)),
        (Some("application/json;foo=\"a\\"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;foo=\"a\\"), &["text/plain"], Text, Err(InvalidAccept)),
        (Some("application/json;foo=\"a\\"), &["application/octet-stream"], Bytes, Err(InvalidAccept)),
        (Some("application/json;foo=a\\,text/plain"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;foo=a\\,text/plain"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;foo=\"x\";bar=y"), &[], Json, Ok("application/json;foo=\"x\";bar=y")),
        (Some("application/json;foo=\"x\";bar=y"), &[], Text, Ok("application/json;foo=\"x\";bar=y")),
        (Some("application/json;foo=\"x\";bar=y"), &[], Bytes, Ok("application/json;foo=\"x\";bar=y")),
        (Some("application/json;foo=\"x\";bar=y"), &["application/json"], Json, Ok("application/json;foo=\"x\";bar=y")),
        (Some("application/json;foo=\"x\";bar=y"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;foo=\"x\";bar=y"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;foo=\"x\"bar"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;foo=\"x\"bar"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;=x"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;=x"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;;foo=bar"), &[], Json, Ok("application/json;foo=bar")),
        (Some("application/json;;foo=bar"), &[], Text, Ok("application/json;foo=bar")),
        (Some("application/json;;foo=bar"), &[], Bytes, Ok("application/json;foo=bar")),
        (Some("application/json;;foo=bar"), &["application/json"], Json, Ok("application/json;foo=bar")),
        (Some("application/json;;foo=bar"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;;foo=bar"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;"), &[], Json, Ok("application/json")),
        (Some("application/json;"), &[], Text, Ok("application/json")),
        (Some("application/json;"), &[], Bytes, Ok("application/json")),
        (Some("application/json;"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json; ;"), &[], Json, Ok("application/json")),
        (Some("application/json; ;"), &[], Text, Ok("application/json")),
        (Some("application/json; ;"), &[], Bytes, Ok("application/json")),
        (Some("application/json; ;"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json; ;"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json; ;"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;foo = bar"), &[], Json, Ok("application/json;foo=bar")),
        (Some("application/json;foo = bar"), &[], Text, Ok("application/json;foo=bar")),
        (Some("application/json;foo = bar"), &[], Bytes, Ok("application/json;foo=bar")),
        (Some("application/json;foo = bar"), &["application/json"], Json, Ok("application/json;foo=bar")),
        (Some("application/json;foo = bar"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;foo = bar"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;foo= bar"), &[], Json, Ok("application/json;foo=bar")),
        (Some("application/json;foo= bar"), &[], Text, Ok("application/json;foo=bar")),
        (Some("application/json;foo= bar"), &[], Bytes, Ok("application/json;foo=bar")),
        (Some("application/json;foo= bar"), &["application/json"], Json, Ok("application/json;foo=bar")),
        (Some("application/json;foo= bar"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;foo= bar"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;foo =bar"), &[], Json, Ok("application/json;foo=bar")),
        (Some("application/json;foo =bar"), &[], Text, Ok("application/json;foo=bar")),
        (Some("application/json;foo =bar"), &[], Bytes, Ok("application/json;foo=bar")),
        (Some("application/json;foo =bar"), &["application/json"], Json, Ok("application/json;foo=bar")),
        (Some("application/json;foo =bar"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;foo =bar"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;foo bar=x"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;foo bar=x"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;foo=bar baz"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;foo=bar baz"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;f(o)=x"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;f(o)=x"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;foo=b@r"), &[], Json, Err(InvalidAccept)),
        (Some("application/json;foo=b@r"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/*;foo=bar"), &[], Json, Ok("application/json")),
        (Some("application/*;foo=bar"), &[], Text, Ok("application/json")),
        (Some("application/*;foo=bar"), &[], Bytes, Ok("application/octet-stream")),
        (Some("application/*;foo=bar"), &["application/json"], Json, Ok("application/json")),
        (Some("application/*;foo=bar"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/*;foo=bar"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("*/*;foo=bar"), &[], Json, Ok("application/json")),
        (Some("*/*;foo=bar"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*/*;foo=bar"), &[], Bytes, Ok("application/octet-stream")),
        (Some("*/*;foo=bar"), &["application/json"], Json, Ok("application/json")),
        (Some("*/*;foo=bar"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*/*;foo=bar"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("application/json\t;q=0.5"), &[], Json, Ok("application/json")),
        (Some("application/json\t;q=0.5"), &[], Text, Ok("application/json")),
        (Some("application/json\t;q=0.5"), &[], Bytes, Ok("application/json")),
        (Some("application/json\t;q=0.5"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json\t;q=0.5"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json\t;q=0.5"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("\tapplication/json"), &[], Json, Ok("application/json")),
        (Some("\tapplication/json"), &[], Text, Ok("application/json")),
        (Some("\tapplication/json"), &[], Bytes, Ok("application/json")),
        (Some("\tapplication/json"), &["application/json"], Json, Ok("application/json")),
        (Some("\tapplication/json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("\tapplication/json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/js\u{f6}n"), &[], Json, Err(InvalidAccept)),
        (Some("application/js\u{f6}n"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("application/json;x=\"\u{f6}\""), &[], Json, Ok("application/json;x=\"\u{f6}\"")),
        (Some("application/json;x=\"\u{f6}\""), &[], Text, Ok("application/json;x=\"\u{f6}\"")),
        (Some("application/json;x=\"\u{f6}\""), &[], Bytes, Ok("application/json;x=\"\u{f6}\"")),
        (Some("application/json;x=\"\u{f6}\""), &["application/json"], Json, Ok("application/json;x=\"\u{f6}\"")),
        (Some("application/json;x=\"\u{f6}\""), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;x=\"\u{f6}\""), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/problem+json"), &[], Json, Ok("application/problem+json")),
        (Some("application/problem+json"), &[], Text, Ok("application/problem+json")),
        (Some("application/problem+json"), &[], Bytes, Ok("application/problem+json")),
        (Some("application/problem+json"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("application/problem+json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/problem+json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/*+xml"), &[], Json, Err(NotAcceptable)),
        (Some("application/*+xml"), &[], Text, Err(NotAcceptable)),
        (Some("application/*+xml"), &[], Bytes, Err(NotAcceptable)),
        (Some("application/*+xml"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("application/*+xml"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/*+xml"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/x+json+xml"), &[], Json, Err(NotAcceptable)),
        (Some("application/x+json+xml"), &[], Text, Ok("application/x+json+xml;charset=UTF-8")),
        (Some("application/x+json+xml"), &[], Bytes, Ok("application/x+json+xml")),
        (Some("application/x+json+xml"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("application/x+json+xml"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/x+json+xml"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/+json"), &[], Json, Ok("application/+json")),
        (Some("application/+json"), &[], Text, Ok("application/+json")),
        (Some("application/+json"), &[], Bytes, Ok("application/+json")),
        (Some("application/+json"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("application/+json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/+json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/*+"), &[], Json, Err(NotAcceptable)),
        (Some("application/*+"), &[], Text, Err(NotAcceptable)),
        (Some("application/*+"), &[], Bytes, Err(NotAcceptable)),
        (Some("application/*+"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("application/*+"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/*+"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("text/plain;format=flowed"), &[], Json, Err(NotAcceptable)),
        (Some("text/plain;format=flowed"), &[], Text, Ok("text/plain;format=flowed;charset=UTF-8")),
        (Some("text/plain;format=flowed"), &[], Bytes, Ok("text/plain;format=flowed")),
        (Some("text/plain;format=flowed"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("text/plain;format=flowed"), &["text/plain"], Text, Ok("text/plain;format=flowed;charset=UTF-8")),
        (Some("text/plain;format=flowed"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=0.5, application/json"), &[], Json, Ok("application/json")),
        (Some("application/json;q=0.5, application/json"), &[], Text, Ok("application/json")),
        (Some("application/json;q=0.5, application/json"), &[], Bytes, Ok("application/json")),
        (Some("application/json;q=0.5, application/json"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=0.5, application/json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q=0.5, application/json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json, application/json;q=0.5"), &[], Json, Ok("application/json")),
        (Some("application/json, application/json;q=0.5"), &[], Text, Ok("application/json")),
        (Some("application/json, application/json;q=0.5"), &[], Bytes, Ok("application/json")),
        (Some("application/json, application/json;q=0.5"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json, application/json;q=0.5"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json, application/json;q=0.5"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;q=0.5, application/*+json;q=0.9"), &[], Json, Ok("application/json")),
        (Some("application/json;q=0.5, application/*+json;q=0.9"), &[], Text, Ok("application/json")),
        (Some("application/json;q=0.5, application/*+json;q=0.9"), &[], Bytes, Ok("application/json")),
        (Some("application/json;q=0.5, application/*+json;q=0.9"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json;q=0.5, application/*+json;q=0.9"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;q=0.5, application/*+json;q=0.9"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/*, application/json;q=0.1"), &[], Json, Ok("application/json")),
        (Some("application/*, application/json;q=0.1"), &[], Text, Ok("application/json")),
        (Some("application/*, application/json;q=0.1"), &[], Bytes, Ok("application/octet-stream")),
        (Some("application/*, application/json;q=0.1"), &["application/json"], Json, Ok("application/json")),
        (Some("application/*, application/json;q=0.1"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/*, application/json;q=0.1"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("application/*;q=0.1, application/json;q=0.2"), &[], Json, Ok("application/json")),
        (Some("application/*;q=0.1, application/json;q=0.2"), &[], Text, Ok("application/json")),
        (Some("application/*;q=0.1, application/json;q=0.2"), &[], Bytes, Ok("application/json")),
        (Some("application/*;q=0.1, application/json;q=0.2"), &["application/json"], Json, Ok("application/json")),
        (Some("application/*;q=0.1, application/json;q=0.2"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/*;q=0.1, application/json;q=0.2"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("application/octet-stream, application/json"), &[], Json, Ok("application/json")),
        (Some("application/octet-stream, application/json"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("application/octet-stream, application/json"), &[], Bytes, Ok("application/octet-stream")),
        (Some("application/octet-stream, application/json"), &["application/json"], Json, Ok("application/json")),
        (Some("application/octet-stream, application/json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/octet-stream, application/json"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("application/json, application/octet-stream"), &[], Json, Ok("application/json")),
        (Some("application/json, application/octet-stream"), &[], Text, Ok("application/json")),
        (Some("application/json, application/octet-stream"), &[], Bytes, Ok("application/json")),
        (Some("application/json, application/octet-stream"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json, application/octet-stream"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json, application/octet-stream"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("application/octet-stream;q=0.9, application/json"), &[], Json, Ok("application/json")),
        (Some("application/octet-stream;q=0.9, application/json"), &[], Text, Ok("application/json")),
        (Some("application/octet-stream;q=0.9, application/json"), &[], Bytes, Ok("application/json")),
        (Some("application/octet-stream;q=0.9, application/json"), &["application/json"], Json, Ok("application/json")),
        (Some("application/octet-stream;q=0.9, application/json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/octet-stream;q=0.9, application/json"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("text/*, application/*"), &[], Json, Ok("application/json")),
        (Some("text/*, application/*"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/*, application/*"), &[], Bytes, Ok("application/octet-stream")),
        (Some("text/*, application/*"), &["application/json"], Json, Ok("application/json")),
        (Some("text/*, application/*"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/*, application/*"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("text/plain;q=0, application/json;q=0"), &[], Json, Ok("application/json")),
        (Some("text/plain;q=0, application/json;q=0"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/plain;q=0, application/json;q=0"), &[], Bytes, Ok("text/plain")),
        (Some("text/plain;q=0, application/json;q=0"), &["application/json"], Json, Ok("application/json")),
        (Some("text/plain;q=0, application/json;q=0"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/plain;q=0, application/json;q=0"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("*/*;q=0"), &[], Json, Ok("application/json")),
        (Some("*/*;q=0"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*/*;q=0"), &[], Bytes, Ok("application/octet-stream")),
        (Some("*/*;q=0"), &["application/json"], Json, Ok("application/json")),
        (Some("*/*;q=0"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("*/*;q=0"), &["application/octet-stream"], Bytes, Ok("application/octet-stream")),
        (Some("text/plain;charset=ISO-8859-1"), &[], Json, Err(NotAcceptable)),
        (Some("text/plain;charset=ISO-8859-1"), &[], Text, Ok("text/plain;charset=ISO-8859-1")),
        (Some("text/plain;charset=ISO-8859-1"), &[], Bytes, Ok("text/plain;charset=ISO-8859-1")),
        (Some("text/plain;charset=ISO-8859-1"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("text/plain;charset=ISO-8859-1"), &["text/plain"], Text, Ok("text/plain;charset=ISO-8859-1")),
        (Some("text/plain;charset=ISO-8859-1"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("text/plain;charset=UTF-8"), &[], Json, Err(NotAcceptable)),
        (Some("text/plain;charset=UTF-8"), &[], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/plain;charset=UTF-8"), &[], Bytes, Ok("text/plain;charset=UTF-8")),
        (Some("text/plain;charset=UTF-8"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("text/plain;charset=UTF-8"), &["text/plain"], Text, Ok("text/plain;charset=UTF-8")),
        (Some("text/plain;charset=UTF-8"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49"), &[], Json, Err(NotAcceptable)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49"), &[], Text, Ok("a/b0;charset=UTF-8")),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49"), &[], Bytes, Ok("a/b0")),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49"), &["application/json"], Json, Err(NotAcceptable)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49,a/b50"), &[], Json, Err(InvalidAccept)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49,a/b50"), &["application/json"], Json, Err(InvalidAccept)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,application/json"), &[], Json, Ok("application/json")),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,application/json"), &[], Text, Ok("a/b0;charset=UTF-8")),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,application/json"), &[], Bytes, Ok("a/b0")),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,application/json"), &["application/json"], Json, Ok("application/json")),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,application/json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,application/json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json;a=1;b=2, application/json;a=1, application/json"), &[], Json, Ok("application/json;a=1;b=2")),
        (Some("application/json;a=1;b=2, application/json;a=1, application/json"), &[], Text, Ok("application/json;a=1;b=2")),
        (Some("application/json;a=1;b=2, application/json;a=1, application/json"), &[], Bytes, Ok("application/json;a=1;b=2")),
        (Some("application/json;a=1;b=2, application/json;a=1, application/json"), &["application/json"], Json, Ok("application/json;a=1;b=2")),
        (Some("application/json;a=1;b=2, application/json;a=1, application/json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json;a=1;b=2, application/json;a=1, application/json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json, application/json;a=1"), &[], Json, Ok("application/json;a=1")),
        (Some("application/json, application/json;a=1"), &[], Text, Ok("application/json;a=1")),
        (Some("application/json, application/json;a=1"), &[], Bytes, Ok("application/json;a=1")),
        (Some("application/json, application/json;a=1"), &["application/json"], Json, Ok("application/json;a=1")),
        (Some("application/json, application/json;a=1"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json, application/json;a=1"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/vnd.x+json, application/json"), &[], Json, Ok("application/vnd.x+json")),
        (Some("application/vnd.x+json, application/json"), &[], Text, Ok("application/vnd.x+json")),
        (Some("application/vnd.x+json, application/json"), &[], Bytes, Ok("application/vnd.x+json")),
        (Some("application/vnd.x+json, application/json"), &["application/json"], Json, Ok("application/json")),
        (Some("application/vnd.x+json, application/json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/vnd.x+json, application/json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/json, application/vnd.x+json"), &[], Json, Ok("application/json")),
        (Some("application/json, application/vnd.x+json"), &[], Text, Ok("application/json")),
        (Some("application/json, application/vnd.x+json"), &[], Bytes, Ok("application/json")),
        (Some("application/json, application/vnd.x+json"), &["application/json"], Json, Ok("application/json")),
        (Some("application/json, application/vnd.x+json"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/json, application/vnd.x+json"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
        (Some("application/*+json;q=0.9, application/vnd.y+json;q=0.9"), &[], Json, Ok("application/vnd.y+json")),
        (Some("application/*+json;q=0.9, application/vnd.y+json;q=0.9"), &[], Text, Ok("application/vnd.y+json")),
        (Some("application/*+json;q=0.9, application/vnd.y+json;q=0.9"), &[], Bytes, Ok("application/vnd.y+json")),
        (Some("application/*+json;q=0.9, application/vnd.y+json;q=0.9"), &["application/json"], Json, Ok("application/json")),
        (Some("application/*+json;q=0.9, application/vnd.y+json;q=0.9"), &["text/plain"], Text, Err(NotAcceptable)),
        (Some("application/*+json;q=0.9, application/vnd.y+json;q=0.9"), &["application/octet-stream"], Bytes, Err(NotAcceptable)),
    ];

    type PickCase = (
        Option<&'static str>,
        &'static [&'static str],
        Result<usize, Negotiation>,
    );
    #[rustfmt::skip]
    const PICK: &[PickCase] = &[
        (None, &["application/octet-stream", "application/json"], Ok(1)),
        (None, &["text/plain", "application/json"], Ok(1)),
        (Some(""), &["application/octet-stream", "application/json"], Ok(1)),
        (Some(""), &["text/plain", "application/json"], Ok(1)),
        (Some("   "), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("   "), &["text/plain", "application/json"], Ok(1)),
        (Some("*/*"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("*/*"), &["text/plain", "application/json"], Ok(1)),
        (Some("*"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("*"), &["text/plain", "application/json"], Ok(1)),
        (Some("*;q=0.5"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("*;q=0.5"), &["text/plain", "application/json"], Ok(1)),
        (Some("*/json"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/*"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/*"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/*+json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/*+json"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/JSON"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/JSON"), &["text/plain", "application/json"], Ok(1)),
        (Some("Application/Json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("Application/Json"), &["text/plain", "application/json"], Ok(1)),
        (Some("APPLICATION/*"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("APPLICATION/*"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/vnd.x+json"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("application/vnd.x+json"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("application/vnd.x+json;v=1"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("application/vnd.x+json;v=1"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("application/json;q=0"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=0"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;q=0.0"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=0.0"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;q=1"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=1"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;q=1.0"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=1.0"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;q=1.5"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;q=-0.1"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;q=abc"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;q="), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;q"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;q=0.5f"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=0.5f"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;q=.5"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=.5"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;q=\"0.5\""), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=\"0.5\""), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;q='0.5'"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q='0.5'"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;Q=0.5"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;Q=0.5"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;q=NaN"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;q=1e-1"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=1e-1"), &["text/plain", "application/json"], Ok(1)),
        (Some("text/plain"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("text/plain"), &["text/plain", "application/json"], Ok(0)),
        (Some("text/*"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("text/*"), &["text/plain", "application/json"], Ok(0)),
        (Some("text/html"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("text/html"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("application/xml"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("application/xml"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("image/png"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("image/png"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("application/octet-stream"), &["application/octet-stream", "application/json"], Ok(0)),
        (Some("application/octet-stream"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("text/html, application/json;q=0.5"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("text/html, application/json;q=0.5"), &["text/plain", "application/json"], Ok(1)),
        (Some("text/html;q=0.9, application/json;q=0.5"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("text/html;q=0.9, application/json;q=0.5"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;q=0.1, text/plain"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=0.1, text/plain"), &["text/plain", "application/json"], Ok(0)),
        (Some("application/xml, application/json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/xml, application/json"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json, application/xml"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json, application/xml"), &["text/plain", "application/json"], Ok(1)),
        (Some("text/plain, */*;q=0.1"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("text/plain, */*;q=0.1"), &["text/plain", "application/json"], Ok(0)),
        (Some("*/*;q=0.1, text/plain"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("*/*;q=0.1, text/plain"), &["text/plain", "application/json"], Ok(0)),
        (Some("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json,,"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json,,"), &["text/plain", "application/json"], Ok(1)),
        (Some(",application/json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some(",application/json"), &["text/plain", "application/json"], Ok(1)),
        (Some(",,,"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some(",,,"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json, ,text/plain"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json, ,text/plain"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json,"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json,"), &["text/plain", "application/json"], Ok(1)),
        (Some(" application/json "), &["application/octet-stream", "application/json"], Ok(1)),
        (Some(" application/json "), &["text/plain", "application/json"], Ok(1)),
        (Some("application"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("/json"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json/x"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/js on"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application /json"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json ;charset=UTF-8"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json ;charset=UTF-8"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json; charset=UTF-8"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json; charset=UTF-8"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;charset=UTF-8"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;charset=UTF-8"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;charset=utf8"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;charset=utf8"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;charset=utf-16"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;charset=utf-16"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;charset=UTF-16BE"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;charset=UTF-16BE"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;charset=us-ascii"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;charset=us-ascii"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;charset=ISO-8859-1"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;charset=ISO-8859-1"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;charset=latin1"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;charset=latin1"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;charset=windows-1252"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;charset=windows-1252"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;charset=foo"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;charset=\"UTF-8\""), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;charset=\"UTF-8\""), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;charset="), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;foo=bar"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;foo=bar"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;foo=bar;q=0.5"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;foo=bar;q=0.5"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;foo=bar;foo=baz"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;foo=bar;FOO=baz"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;foo=\"a,b\""), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;foo=\"a,b\""), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;foo=\"a,b\", text/plain"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;foo=\"a,b\", text/plain"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;foo=\"a\\\"b\""), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;foo=\"a\\\"b\""), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;foo=\"unterminated"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;foo=\"a\\"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;foo=\"a\\"), &["text/plain", "application/json"], Err(InvalidAccept)),
        (Some("application/json;foo=a\\,text/plain"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;foo=\"x\";bar=y"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;foo=\"x\";bar=y"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;foo=\"x\"bar"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;=x"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;;foo=bar"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;;foo=bar"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json; ;"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json; ;"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;foo = bar"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;foo = bar"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;foo= bar"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;foo= bar"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;foo =bar"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;foo =bar"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;foo bar=x"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;foo=bar baz"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;f(o)=x"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;foo=b@r"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/*;foo=bar"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/*;foo=bar"), &["text/plain", "application/json"], Ok(1)),
        (Some("*/*;foo=bar"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("*/*;foo=bar"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json\t;q=0.5"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json\t;q=0.5"), &["text/plain", "application/json"], Ok(1)),
        (Some("\tapplication/json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("\tapplication/json"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/js\u{f6}n"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("application/json;x=\"\u{f6}\""), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;x=\"\u{f6}\""), &["text/plain", "application/json"], Ok(1)),
        (Some("application/problem+json"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("application/problem+json"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("application/*+xml"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("application/*+xml"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("application/x+json+xml"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("application/x+json+xml"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("application/+json"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("application/+json"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("application/*+"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("application/*+"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("text/plain;format=flowed"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("text/plain;format=flowed"), &["text/plain", "application/json"], Ok(0)),
        (Some("application/json;q=0.5, application/json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=0.5, application/json"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json, application/json;q=0.5"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json, application/json;q=0.5"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;q=0.5, application/*+json;q=0.9"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;q=0.5, application/*+json;q=0.9"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/*, application/json;q=0.1"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/*, application/json;q=0.1"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/*;q=0.1, application/json;q=0.2"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/*;q=0.1, application/json;q=0.2"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/octet-stream, application/json"), &["application/octet-stream", "application/json"], Ok(0)),
        (Some("application/octet-stream, application/json"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json, application/octet-stream"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json, application/octet-stream"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/octet-stream;q=0.9, application/json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/octet-stream;q=0.9, application/json"), &["text/plain", "application/json"], Ok(1)),
        (Some("text/*, application/*"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("text/*, application/*"), &["text/plain", "application/json"], Ok(0)),
        (Some("text/plain;q=0, application/json;q=0"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("text/plain;q=0, application/json;q=0"), &["text/plain", "application/json"], Ok(0)),
        (Some("*/*;q=0"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("*/*;q=0"), &["text/plain", "application/json"], Ok(1)),
        (Some("text/plain;charset=ISO-8859-1"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("text/plain;charset=ISO-8859-1"), &["text/plain", "application/json"], Ok(0)),
        (Some("text/plain;charset=UTF-8"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("text/plain;charset=UTF-8"), &["text/plain", "application/json"], Ok(0)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49"), &["application/octet-stream", "application/json"], Err(NotAcceptable)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49"), &["text/plain", "application/json"], Err(NotAcceptable)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,a/b49,a/b50"), &["application/octet-stream", "application/json"], Err(InvalidAccept)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,application/json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("a/b0,a/b1,a/b2,a/b3,a/b4,a/b5,a/b6,a/b7,a/b8,a/b9,a/b10,a/b11,a/b12,a/b13,a/b14,a/b15,a/b16,a/b17,a/b18,a/b19,a/b20,a/b21,a/b22,a/b23,a/b24,a/b25,a/b26,a/b27,a/b28,a/b29,a/b30,a/b31,a/b32,a/b33,a/b34,a/b35,a/b36,a/b37,a/b38,a/b39,a/b40,a/b41,a/b42,a/b43,a/b44,a/b45,a/b46,a/b47,a/b48,application/json"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json;a=1;b=2, application/json;a=1, application/json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json;a=1;b=2, application/json;a=1, application/json"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json, application/json;a=1"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json, application/json;a=1"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/vnd.x+json, application/json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/vnd.x+json, application/json"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/json, application/vnd.x+json"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/json, application/vnd.x+json"), &["text/plain", "application/json"], Ok(1)),
        (Some("application/*+json;q=0.9, application/vnd.y+json;q=0.9"), &["application/octet-stream", "application/json"], Ok(1)),
        (Some("application/*+json;q=0.9, application/vnd.y+json;q=0.9"), &["text/plain", "application/json"], Ok(1)),
    ];
}

/// Extensions Spring's reflected-file-download check lets through (AbstractMessageConverter-
/// MethodProcessor.safeExtension: its whitelist, then Jetty's and Spring Boot's MIME mappings,
/// then Spring's mime.types: audio, image, video, `+xml`). Probed on Rock for every extension of
/// those tables; any other extension is unsafe.
const RFD_SAFE: &str = include_str!("rfd-safe-extensions.txt");

/// Whether Spring adds `Content-Disposition: inline;filename=f.txt` to a body written for
/// `path`: the extension of its last segment, or of that segment's `;` parameters, is unsafe.
pub fn rfd_unsafe(path: &str) -> bool {
    let last = &path[path.rfind('/').map_or(0, |i| i + 1)..];
    let (file, params) = last.split_at(last.find(';').unwrap_or(last.len()));
    let unsafe_ext = |part: &str| {
        let part = uri_decode(part);
        // StringUtils.getFilenameExtension; an empty one is safe.
        let ext = part
            .rfind('.')
            .map_or("", |i| &part[i + 1..])
            .to_lowercase();
        !ext.is_empty() && !RFD_SAFE.lines().any(|e| e == ext)
    };
    unsafe_ext(file) || unsafe_ext(params)
}

/// UriUtils.decode (UTF-8): `%XX` escapes only (`+` stays); Jetty already refused bad escapes.
fn uri_decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = |at: usize| b.get(at).and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod rfd_tests {
    #[test]
    fn rfd_as_rock_probed() {
        for (path, unsafe_) in [
            ("/rserver/package/data.table", true),
            ("/rserver/package/jsonlite", false),
            ("/r/session/x.png", false),
            ("/r/session/x.PNG", false),
            ("/r/session/x.html", true),
            ("/r/session/x%2Eexe", true),
            ("/r/session/x.", false),
            ("/r/session/a.b;c.exe", true),
            ("/r/session/a.json;c", false),
        ] {
            assert_eq!(super::rfd_unsafe(path), unsafe_, "{path}");
        }
    }
}
