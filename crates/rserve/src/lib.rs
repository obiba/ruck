//! The subset of the Rserve QAP1 client Rock uses (research/rserve-qap1.md), behaving as Rock's
//! REngine/Rserve 0.6-8.1 Java client: the same commands, decoded values and error messages.
//! Blocking I/O: Rock runs one operation at a time per connection.

use std::fmt;
use std::io::{Read, Write};
use std::net::TcpStream;

const CMD_LOGIN: u32 = 0x001;
const CMD_EVAL: u32 = 0x003;
const CMD_SHUTDOWN: u32 = 0x004;
const CMD_OPEN_FILE: u32 = 0x010;
const CMD_CREATE_FILE: u32 = 0x011;
const CMD_CLOSE_FILE: u32 = 0x012;
const CMD_READ_FILE: u32 = 0x013;
const CMD_WRITE_FILE: u32 = 0x014;
const CMD_SET_SEXP: u32 = 0x020;
const CMD_SET_ENCODING: u32 = 0x082;

const DT_INT: u8 = 1;
const DT_STRING: u8 = 4;
const DT_BYTESTREAM: u8 = 5;
const DT_SEXP: u8 = 10;
const DT_LARGE: u8 = 0x40;

const XT_NULL: u8 = 0;
const XT_STR: u8 = 3;
const XT_VECTOR: u8 = 16;
const XT_CLOS: u8 = 18;
const XT_SYMNAME: u8 = 19;
const XT_LIST_NOTAG: u8 = 20;
const XT_LIST_TAG: u8 = 21;
const XT_LANG_NOTAG: u8 = 22;
const XT_LANG_TAG: u8 = 23;
const XT_VECTOR_EXP: u8 = 26;
const XT_ARRAY_INT: u8 = 32;
const XT_ARRAY_DOUBLE: u8 = 33;
const XT_ARRAY_STR: u8 = 34;
const XT_ARRAY_BOOL: u8 = 36;
const XT_ARRAY_CPLX: u8 = 38;
const XT_RAW: u8 = 37;
const XT_LARGE: u8 = 0x40;
const XT_HAS_ATTR: u8 = 0x80;

/// Deeper values are refused, where Java's parser hits a StackOverflowError (some thousand
/// levels). A release build decodes 1000 levels within tokio's 2 MiB blocking-thread stack.
const MAX_DEPTH: usize = 1000;

/// File commands take no large packets: keep write chunks under this (Rserv.c:56-59).
const MAX_SMALL: usize = 0xfffff0;

/// R's integer NA.
pub const NA_INTEGER: i32 = i32::MIN;
/// The bits of R's double NA.
pub const NA_REAL_BITS: u64 = 0x7ff0_0000_0000_07a2;

/// An error as the Java client reports it: `getMessage()` is [`fmt::Display`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// RserveException: `<op> failed`, plus `, request status: …` when the server answered
    /// (`status` is -1 when the connection failed).
    Rserve { message: String, status: i32 },
    /// IOException from the file streams.
    Stream(String),
}

impl Error {
    fn rserve(message: impl Into<String>, status: i32) -> Error {
        Error::Rserve {
            message: message.into(),
            status,
        }
    }

    /// The Rserve status code, -1 when there is none.
    pub fn status(&self) -> i32 {
        match self {
            Error::Rserve { status, .. } => *status,
            Error::Stream(_) => -1,
        }
    }
}

/// RserveException.getRequestErrorDescription.
fn describe(status: i32) -> String {
    match status {
        0 => "no error".into(),
        2 => "R parser: input incomplete".into(),
        3 => "R parser: syntax error".into(),
        65 => "authorization failed".into(),
        66 => "connection broken".into(),
        67 => "invalid command".into(),
        68 => "invalid parameter".into(),
        70 => "I/O error on the server".into(),
        71 => "connection is not open".into(),
        72 => "access denied (local to the server)".into(),
        73 => "unsupported command".into(),
        74 => "unknown command".into(),
        75 => "data overflow, incoming data too big".into(),
        76 => "evaluation successful, but returned object is too big to transport".into(),
        77 => "FATAL: Rserve ran out of memory, closing connection".into(),
        78 => "control pipe to master process is closed/broken".into(),
        80 => "session is busy".into(),
        81 => "session detach failed".into(),
        other => format!("error code: {other}"),
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Rserve {
                message,
                status: -1,
            } => write!(f, "{message}"),
            Error::Rserve { message, status } => {
                write!(f, "{message}, request status: {}", describe(*status))
            }
            Error::Stream(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for Error {}

/// A decoded R value (REngine's REXP), its attributes first as on the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct Rexp {
    pub value: Value,
    /// The attribute pairlist (`names`, `class`, `dim`…), in order.
    pub attrs: Vec<(String, Rexp)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Int(Vec<i32>),
    Double(Vec<f64>),
    /// `None` is NA.
    Str(Vec<Option<String>>),
    /// `None` is NA.
    Bool(Vec<Option<bool>>),
    Raw(Vec<u8>),
    /// A generic vector (R list); its names are the `names` attribute.
    Vector(Vec<Rexp>),
    /// A pairlist or a call: items with their optional tags.
    List(Vec<(Option<String>, Rexp)>),
    Symbol(String),
    /// A closure or a complex vector: REngine 0.6-8.1 returns `null` for them.
    Unhandled(u8),
    /// Any other type (environment, S4…): REngine's REXPUnknown.
    Unknown(u8),
}

impl Rexp {
    /// REXP.getAttribute: the first attribute with that name.
    pub fn attr(&self, name: &str) -> Option<&Rexp> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    /// REXP.inherits: whether the explicit `class` attribute holds `class`.
    pub fn inherits(&self, class: &str) -> bool {
        self.attr("class")
            .and_then(Rexp::as_strings)
            .is_some_and(|cs| cs.iter().any(|c| c.as_deref() == Some(class)))
    }

    /// REXPString.asStrings, `None` when this is not a character vector.
    pub fn as_strings(&self) -> Option<&[Option<String>]> {
        match &self.value {
            Value::Str(v) => Some(v),
            _ => None,
        }
    }

    /// REXP.asString: the first string.
    pub fn as_string(&self) -> Option<&str> {
        self.as_strings()?.first()?.as_deref()
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match &self.value {
            Value::Raw(v) => Some(v),
            _ => None,
        }
    }

    /// The items of a generic vector, with their names (`names` attribute).
    pub fn named_items(&self) -> Option<Vec<(Option<&str>, &Rexp)>> {
        let Value::Vector(items) = &self.value else {
            return None;
        };
        let names = self.attr("names").and_then(Rexp::as_strings);
        Some(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (names.and_then(|n| n.get(i)?.as_deref()), v))
                .collect(),
        )
    }
}

fn le32(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| "truncated".into())
}

/// A REXP header at `at`: (type byte, payload start, payload end).
fn header(b: &[u8], at: usize, large_flag: u8) -> Result<(u8, usize, usize), String> {
    let h = le32(b, at)?;
    let t = (h & 0xff) as u8;
    let mut len = (h >> 8) as usize;
    let mut start = at + 4;
    if t & large_flag != 0 {
        len |= (le32(b, at + 4)? as usize) << 24;
        start += 4;
    }
    let end = start
        .checked_add(len)
        .filter(|e| *e <= b.len())
        .ok_or("length past the end of the message")?;
    Ok((t, start, end))
}

/// An I/O error's text without Rust's " (os error N)" suffix, as Java's message reads.
fn java_io_message(e: &std::io::Error) -> String {
    let text = e.to_string();
    match text.find(" (os error ") {
        Some(i) => text[..i].to_string(),
        None => text,
    }
}

/// A C string up to its NUL (SYMNAME, old XT_STR), UTF-8 decoded as Java does.
fn c_string(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// Decodes the REXP at `at` (REXPFactory.parseREXP), `depth` levels down.
fn decode(b: &[u8], at: usize, depth: usize) -> Result<(Rexp, usize), String> {
    if depth > MAX_DEPTH {
        return Err("value nested too deeply".into());
    }
    let (t, mut p, end) = header(b, at, XT_LARGE)?;
    let mut attrs = vec![];
    if t & XT_HAS_ATTR != 0 {
        let (a, next) = decode(b, p, depth + 1)?;
        if next > end {
            return Err("attributes past the end of the value".into());
        }
        if let Value::List(items) = a.value {
            attrs = items
                .into_iter()
                .map(|(k, v)| (k.unwrap_or_default(), v))
                .collect();
        }
        p = next;
    }
    let data = &b[p..end];
    let value = match t & 0x3f {
        XT_NULL => Value::Null,
        XT_ARRAY_INT => Value::Int(
            data.as_chunks::<4>()
                .0
                .iter()
                .map(|c| i32::from_le_bytes(*c))
                .collect(),
        ),
        XT_ARRAY_DOUBLE => Value::Double(
            data.as_chunks::<8>()
                .0
                .iter()
                .map(|c| f64::from_bits(u64::from_le_bytes(*c)))
                .collect(),
        ),
        XT_ARRAY_STR => {
            // Elements end with NUL; what follows the last NUL is padding (0x01). NA is 0xFF,
            // and a string that starts with 0xFF has it doubled.
            let mut items = vec![];
            let mut rest = data;
            while let Some(nul) = rest.iter().position(|c| *c == 0) {
                let s = &rest[..nul];
                items.push(match s {
                    [0xff] => None,
                    [0xff, tail @ ..] => Some(String::from_utf8_lossy(tail).into_owned()),
                    _ => Some(String::from_utf8_lossy(s).into_owned()),
                });
                rest = &rest[nul + 1..];
            }
            Value::Str(items)
        }
        XT_ARRAY_BOOL => {
            let n = le32(data, 0)? as usize;
            let bytes = data.get(4..4 + n).ok_or("truncated logical")?;
            Value::Bool(
                bytes
                    .iter()
                    .map(|v| match v {
                        0 => Some(false),
                        1 => Some(true),
                        _ => None,
                    })
                    .collect(),
            )
        }
        XT_RAW => {
            let n = le32(data, 0)? as usize;
            Value::Raw(data.get(4..4 + n).ok_or("truncated raw")?.to_vec())
        }
        XT_VECTOR | XT_VECTOR_EXP => {
            let mut items = vec![];
            let mut q = p;
            while q < end {
                let (v, next) = decode(b, q, depth + 1)?;
                items.push(v);
                q = next;
            }
            Value::Vector(items)
        }
        XT_LIST_TAG | XT_LANG_TAG => {
            let mut items = vec![];
            let mut q = p;
            while q < end {
                let (v, next) = decode(b, q, depth + 1)?;
                let (tag, after) = decode(b, next, depth + 1)?;
                let tag = match tag.value {
                    Value::Symbol(s) => Some(s),
                    Value::Str(s) => s.into_iter().next().flatten(),
                    _ => None,
                };
                // RList.put: a repeated tag replaces the earlier value in place.
                match items
                    .iter_mut()
                    .find(|(k, _): &&mut (Option<String>, Rexp)| tag.is_some() && *k == tag)
                {
                    Some(item) => item.1 = v,
                    None => items.push((tag, v)),
                }
                q = after;
            }
            Value::List(items)
        }
        XT_LIST_NOTAG | XT_LANG_NOTAG => {
            let mut items = vec![];
            let mut q = p;
            while q < end {
                let (v, next) = decode(b, q, depth + 1)?;
                items.push((None, v));
                q = next;
            }
            Value::List(items)
        }
        XT_SYMNAME => Value::Symbol(c_string(data)),
        XT_STR => Value::Str(vec![Some(c_string(data))]),
        XT_CLOS | XT_ARRAY_CPLX => Value::Unhandled(t & 0x3f),
        other => Value::Unknown(other),
    };
    Ok((Rexp { value, attrs }, end))
}

/// A parameter header: 4 bytes, or 8 with DT_LARGE past 0xfffff0 (as the Java client).
fn param_header(out: &mut Vec<u8>, t: u8, len: usize) {
    if len > MAX_SMALL {
        out.push(t | DT_LARGE);
        out.extend_from_slice(&(len as u32).to_le_bytes()[..3]);
        out.extend_from_slice(&((len >> 24) as u32).to_le_bytes());
    } else {
        out.push(t);
        out.extend_from_slice(&(len as u32).to_le_bytes()[..3]);
    }
}

/// DT_STRING: UTF-8, NUL, zero padding to 4.
fn dt_string(out: &mut Vec<u8>, s: &str) {
    let len = (s.len() + 1).next_multiple_of(4);
    param_header(out, DT_STRING, len);
    out.extend_from_slice(s.as_bytes());
    out.resize(out.len() + len - s.len(), 0);
}

/// DT_SEXP holding an XT_RAW without attributes.
fn dt_sexp_raw(out: &mut Vec<u8>, bytes: &[u8]) {
    let padded = bytes.len().next_multiple_of(4);
    let xt_len = 4 + padded;
    let xt_header = if xt_len > MAX_SMALL { 8 } else { 4 };
    param_header(out, DT_SEXP, xt_header + xt_len);
    if xt_len > MAX_SMALL {
        out.push(XT_RAW | XT_LARGE);
        out.extend_from_slice(&(xt_len as u32).to_le_bytes()[..3]);
        out.extend_from_slice(&((xt_len >> 24) as u32).to_le_bytes());
    } else {
        out.push(XT_RAW);
        out.extend_from_slice(&(xt_len as u32).to_le_bytes()[..3]);
    }
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
    out.resize(out.len() + padded - bytes.len(), 0);
}

/// A connection to Rserve (RConnection).
pub struct Connection {
    stream: TcpStream,
    auth_required: bool,
    /// Crypt salt when the server offers `ARuc`.
    salt: Option<String>,
    /// Set by an I/O error: the stream may be mid-message, so no further command is sent.
    broken: bool,
}

/// A response: `Ok(body)` or `Err(status)`.
type Answer = Result<Vec<u8>, i32>;

impl Connection {
    /// Connects and reads the 32-byte ID string.
    pub fn connect(host: &str, port: u16) -> Result<Connection, Error> {
        let mut stream = TcpStream::connect((host, port))
            .map_err(|e| Error::rserve(format!("Cannot connect: {}", java_io_message(&e)), -1))?;
        let _ = stream.set_nodelay(true);
        let mut id = [0u8; 32];
        stream
            .read_exact(&mut id)
            .map_err(|_| Error::rserve("Handshake failed: expected 32 bytes header, got -1", -1))?;
        if &id[..4] != b"Rsrv" {
            return Err(Error::rserve(
                format!(
                    "Handshake failed: Rsrv signature expected, but received \"{}\" instead.",
                    String::from_utf8_lossy(&id)
                ),
                -1,
            ));
        }
        let version: i32 = String::from_utf8_lossy(&id[4..8]).parse().unwrap_or(0);
        if version > 103 {
            return Err(Error::rserve(
                "Handshake failed: The server uses more recent protocol than this client.",
                -1,
            ));
        }
        if &id[8..12] != b"QAP1" {
            return Err(Error::rserve(
                format!(
                    "Handshake failed: unupported transfer protocol ({}), I talk only QAP1.",
                    String::from_utf8_lossy(&id[8..12])
                ),
                -1,
            ));
        }
        let (mut auth_required, mut crypt, mut salt) = (false, false, None);
        for attr in id[12..].chunks(4) {
            match attr {
                b"ARpt" if !crypt => auth_required = true,
                b"ARuc" => {
                    auth_required = true;
                    crypt = true;
                }
                [b'K', a, b, _] => salt = Some(String::from_utf8_lossy(&[*a, *b]).into_owned()),
                _ => {}
            }
        }
        Ok(Connection {
            stream,
            auth_required,
            // Java's default salt when the server sends none.
            salt: crypt.then(|| salt.unwrap_or_else(|| "rs".into())),
            broken: false,
        })
    }

    /// RConnection.needLogin.
    pub fn need_login(&self) -> bool {
        self.auth_required
    }

    /// Sends one command and reads its response (RTalk.request).
    fn request(&mut self, cmd: u32, payload: &[u8]) -> Result<Answer, std::io::Error> {
        if self.broken {
            return Err(std::io::ErrorKind::NotConnected.into());
        }
        let answer = self.exchange(cmd, payload);
        self.broken = answer.is_err();
        answer
    }

    fn exchange(&mut self, cmd: u32, payload: &[u8]) -> Result<Answer, std::io::Error> {
        let len = payload.len() as u64;
        let mut h = [0u8; 16];
        h[..4].copy_from_slice(&cmd.to_le_bytes());
        h[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        h[12..].copy_from_slice(&((len >> 32) as u32).to_le_bytes());
        self.stream.write_all(&h)?;
        self.stream.write_all(payload)?;
        self.stream.read_exact(&mut h)?;
        let rcmd = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
        let rlen = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64
            | (u32::from_le_bytes([h[12], h[13], h[14], h[15]]) as u64) << 32;
        // Read as it arrives: a bogus length must not allocate up front.
        let mut body = vec![];
        (&mut self.stream).take(rlen).read_to_end(&mut body)?;
        if (body.len() as u64) < rlen {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        let status = ((rcmd >> 24) & 127) as i32;
        Ok(if rcmd & 15 == 1 {
            Ok(body)
        } else {
            Err(status)
        })
    }

    /// A command whose OK response carries nothing Rock reads.
    fn command(&mut self, cmd: u32, payload: &[u8], op: &str) -> Result<Vec<u8>, Error> {
        match self.request(cmd, payload) {
            Ok(Ok(body)) => Ok(body),
            Ok(Err(status)) => Err(Error::rserve(op, status)),
            Err(_) => Err(Error::rserve(op, -1)),
        }
    }

    /// RConnection.login: crypt when the server offers it, else plain text.
    pub fn login(&mut self, user: &str, password: &str) -> Result<(), Error> {
        if !self.auth_required {
            return Ok(());
        }
        let secret = match &self.salt {
            #[expect(deprecated, reason = "Rserve's ARuc auth is DES crypt(3)")]
            Some(salt) => pwhash::unix_crypt::hash_with(salt, password)
                .map_err(|_| Error::rserve("login failed", -1))?,
            None => password.to_string(),
        };
        let mut p = vec![];
        dt_string(&mut p, &format!("{user}\n{secret}"));
        let result = self.command(CMD_LOGIN, &p, "login failed").map(drop);
        if result.is_err() {
            // Java closes the connection on a failed login.
            let _ = self.stream.shutdown(std::net::Shutdown::Both);
            self.broken = true;
        }
        result
    }

    /// RConnection.setStringEncoding: `native`, `latin1` or `utf8`.
    pub fn set_string_encoding(&mut self, encoding: &str) -> Result<(), Error> {
        let mut p = vec![];
        dt_string(&mut p, encoding);
        self.command(CMD_SET_ENCODING, &p, "setStringEncoding failed")
            .map(drop)
    }

    /// RConnection.eval: parses and evaluates `expr` in `.GlobalEnv`, returning the last value.
    /// `Ok(None)` is REngine's `null` (a closure or a complex vector).
    pub fn eval(&mut self, expr: &str) -> Result<Option<Rexp>, Error> {
        let mut p = vec![];
        dt_string(&mut p, &format!("{expr}\n"));
        let body = self.command(CMD_EVAL, &p, "eval failed")?;
        let (t, start, _) = header(&body, 0, DT_LARGE)
            .map_err(|e| Error::rserve(format!("Error when parsing response: {e}"), -1))?;
        if t & !DT_LARGE != DT_SEXP {
            return Err(Error::rserve(
                format!(
                    "Error while processing eval output: SEXP (type 10) expected but found result type {}.",
                    t as i8
                ),
                -1,
            ));
        }
        let (rexp, _) = decode(&body, start, 0)
            .map_err(|e| Error::rserve(format!("Error when parsing response: {e}"), -1))?;
        Ok((!matches!(rexp.value, Value::Unhandled(_))).then_some(rexp))
    }

    /// RConnection.assign(String, String): a length-1 character vector, not parsed.
    pub fn assign_string(&mut self, symbol: &str, value: &str) -> Result<(), Error> {
        let mut p = vec![];
        dt_string(&mut p, symbol);
        dt_string(&mut p, value);
        self.command(CMD_SET_SEXP, &p, "assign failed").map(drop)
    }

    /// RConnection.assign(String, REXPRaw).
    pub fn assign_raw(&mut self, symbol: &str, bytes: &[u8]) -> Result<(), Error> {
        let mut p = vec![];
        dt_string(&mut p, symbol);
        dt_sexp_raw(&mut p, bytes);
        self.command(CMD_SET_SEXP, &p, "assign failed").map(drop)
    }

    /// A file command as RFileInputStream/RFileOutputStream send it: IOException on failure.
    fn file_command(&mut self, cmd: u32, payload: &[u8]) -> Result<Vec<u8>, Error> {
        match self.request(cmd, payload) {
            Ok(Ok(body)) => Ok(body),
            Ok(Err(status)) => Err(Error::Stream(format!("Request return code: {status}"))),
            Err(_) => Err(Error::Stream("Connection to Rserve failed".into())),
        }
    }

    /// Writes `from` to file `name` in the R working directory (createFile + write + close).
    pub fn write_file(&mut self, name: &str, mut from: impl Read) -> Result<(), Error> {
        let mut p = vec![];
        dt_string(&mut p, name);
        self.file_command(CMD_CREATE_FILE, &p)?;
        // The size of Rock's BufferedOutputStream.
        let mut chunk = vec![0u8; 8192];
        let written = (|| loop {
            // Fill the chunk, as Java's BufferedOutputStream does, before sending it.
            let mut n = 0;
            while n < chunk.len() {
                match from.read(&mut chunk[n..]) {
                    Ok(0) => break,
                    Ok(k) => n += k,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(Error::Stream(e.to_string())),
                }
            }
            if n == 0 {
                return Ok(());
            }
            let mut p = Vec::with_capacity(n + 4);
            param_header(&mut p, DT_BYTESTREAM, n);
            p.extend_from_slice(&chunk[..n]);
            self.file_command(CMD_WRITE_FILE, &p)?;
        })();
        let closed = self.file_command(CMD_CLOSE_FILE, &[]);
        written.and(closed.map(drop))
    }

    /// Reads file `name` from the R working directory into `to` (openFile + read + close).
    pub fn read_file(&mut self, name: &str, mut to: impl Write) -> Result<(), Error> {
        let mut p = vec![];
        dt_string(&mut p, name);
        self.file_command(CMD_OPEN_FILE, &p)?;
        let read = (|| loop {
            let mut p = vec![];
            param_header(&mut p, DT_INT, 4);
            // The size of Rock's BufferedInputStream.
            p.extend_from_slice(&81920i32.to_le_bytes());
            let data = self.file_command(CMD_READ_FILE, &p)?;
            if data.is_empty() {
                return Ok(());
            }
            to.write_all(&data)
                .map_err(|e| Error::Stream(e.to_string()))?;
        })();
        let closed = self.file_command(CMD_CLOSE_FILE, &[]);
        read.and(closed.map(drop))
    }

    /// RConnection.shutdown: stops the Rserve daemon this connection belongs to.
    pub fn shutdown(&mut self) -> Result<(), Error> {
        self.command(CMD_SHUTDOWN, &[], "shutdown failed").map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_with_na_padding_and_ff() {
        // "a", NA, "\xffb" (doubled 0xFF), padding 0x01.
        let mut b = vec![XT_ARRAY_STR, 12, 0, 0];
        b.extend_from_slice(b"a\0\xff\0\xff\xffb\0\x01\x01\x01\x01");
        let (r, end) = decode(&b, 0, 0).unwrap();
        assert_eq!(end, 16);
        assert_eq!(
            r.as_strings().unwrap(),
            [Some("a".into()), None, Some("\u{fffd}b".into())]
        );
    }

    #[test]
    fn raw_encoding_round_trip() {
        let mut p = vec![];
        dt_sexp_raw(&mut p, &[1, 2, 3, 4, 5]);
        assert_eq!(p[0], DT_SEXP);
        let (r, _) = decode(&p, 4, 0).unwrap();
        assert_eq!(r.as_bytes().unwrap(), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn large_raw_header() {
        let bytes = vec![9u8; MAX_SMALL + 1];
        let mut p = vec![];
        dt_sexp_raw(&mut p, &bytes);
        assert_eq!(p[0], DT_SEXP | DT_LARGE);
        let (t, start, end) = header(&p, 0, DT_LARGE).unwrap();
        assert_eq!((t, end), (DT_SEXP | DT_LARGE, p.len()));
        let (r, _) = decode(&p, start, 0).unwrap();
        assert_eq!(r.as_bytes().unwrap().len(), MAX_SMALL + 1);
    }

    #[test]
    fn dt_string_padding() {
        for (s, len) in [("", 4), ("abc", 4), ("abcd", 8)] {
            let mut p = vec![];
            dt_string(&mut p, s);
            assert_eq!(p.len(), 4 + len, "{s}");
        }
    }

    #[test]
    fn truncated_input_is_an_error() {
        assert!(decode(&[XT_RAW, 8, 0, 0, 5, 0, 0, 0], 0, 0).is_err());
        assert!(decode(&[XT_ARRAY_BOOL, 4, 0, 0, 9, 0, 0, 0], 0, 0).is_err());
    }

    #[test]
    fn deep_nesting_is_an_error() {
        // 10_000 nested one-item lists, then NULL.
        let depth = 10_000usize;
        let mut b = vec![];
        for i in 0..depth {
            let len = 4 * (depth - i);
            b.extend_from_slice(&[XT_VECTOR, len as u8, (len >> 8) as u8, (len >> 16) as u8]);
        }
        b.extend_from_slice(&[XT_NULL, 0, 0, 0]);
        let r = std::thread::Builder::new()
            // Debug frames are several times larger than release ones.
            .stack_size(if cfg!(debug_assertions) {
                64 << 20
            } else {
                2 << 20
            })
            .spawn(move || decode(&b, 0, 0).map(drop))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(r, Err("value nested too deeply".into()));
    }

    #[test]
    fn attributes_past_the_value() {
        // A value of length 8 whose attribute claims 12 bytes.
        let mut b = vec![XT_NULL | XT_HAS_ATTR, 8, 0, 0, XT_LIST_TAG, 8, 0, 0];
        b.extend_from_slice(&[0; 12]);
        assert!(decode(&b, 0, 0).is_err());
    }

    #[test]
    fn repeated_tags_replace() {
        // pairlist(a = 1L, a = 2L) as LIST_TAG of (INT, SYMNAME "a") pairs.
        let mut b = vec![XT_LIST_TAG, 32, 0, 0];
        for v in [1u8, 2] {
            b.extend_from_slice(&[
                XT_ARRAY_INT,
                4,
                0,
                0,
                v,
                0,
                0,
                0,
                XT_SYMNAME,
                4,
                0,
                0,
                b'a',
                0,
                0,
                0,
            ]);
        }
        let (r, _) = decode(&b, 0, 0).unwrap();
        assert_eq!(
            r.value,
            Value::List(vec![(
                Some("a".into()),
                Rexp {
                    value: Value::Int(vec![2]),
                    attrs: vec![]
                }
            )])
        );
    }

    #[test]
    fn messages() {
        assert_eq!(
            Error::rserve("eval failed", 127).to_string(),
            "eval failed, request status: error code: 127"
        );
        assert_eq!(
            Error::rserve("eval failed", 3).to_string(),
            "eval failed, request status: R parser: syntax error"
        );
        assert_eq!(Error::rserve("eval failed", -1).to_string(), "eval failed");
    }
}
