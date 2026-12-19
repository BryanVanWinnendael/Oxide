//! A small blocking IMAP4rev1 client: just the wire protocol (commands,
//! literals, responses parsed into a value tree). The session builds the
//! mail operations on top of it.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const IO_TIMEOUT: Duration = Duration::from_secs(120);

/// A parsed IMAP data item.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Atom(String),
    Str(Vec<u8>),
    List(Vec<Value>),
    Nil,
}

impl Value {
    /// The text of an atom or string; `None` for NIL and lists.
    pub fn text(&self) -> Option<String> {
        match self {
            Value::Atom(s) => Some(s.clone()),
            Value::Str(b) => Some(String::from_utf8_lossy(b).into_owned()),
            _ => None,
        }
    }

    pub fn text_or_empty(&self) -> String {
        self.text().unwrap_or_default()
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Str(b) => Some(b),
            Value::Atom(s) => Some(s.as_bytes()),
            _ => None,
        }
    }

    pub fn list(&self) -> &[Value] {
        match self {
            Value::List(v) => v,
            _ => &[],
        }
    }

    pub fn is_list(&self) -> bool {
        matches!(self, Value::List(_))
    }

    pub fn number(&self) -> Option<u64> {
        self.text()?.trim().parse().ok()
    }
}

/// A response from the server.
#[derive(Debug, PartialEq)]
pub enum Response {
    /// "+ ..." continuation request.
    Continue,
    /// Untagged OK/NO/BAD/BYE/PREAUTH, with its response code.
    Status { status: String, code: String, text: String },
    /// Untagged data, as "* 3 EXISTS" → [3, EXISTS].
    Data(Vec<Value>),
    Tagged { tag: String, status: String, code: String, text: String },
}

/// One argument of a command.
pub enum Arg {
    /// Written as is.
    Raw(String),
    /// Sent as a synchronizing literal.
    Literal(Vec<u8>),
}

/// An astring argument: quoted, or a literal when it cannot be quoted.
pub fn astring(s: &str) -> Arg {
    if s.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0 || b >= 0x80) {
        return Arg::Literal(s.as_bytes().to_vec());
    }
    Arg::Raw(quote(s))
}

pub fn quote(s: &str) -> String {
    let mut q = String::with_capacity(s.len() + 2);
    q.push('"');
    for c in s.chars() {
        if c == '"' || c == '\\' {
            q.push('\\');
        }
        q.push(c);
    }
    q.push('"');
    q
}

/// The result of a completed command.
#[derive(Debug, Default)]
pub struct Done {
    pub data: Vec<Vec<Value>>,
    /// Response codes of untagged statuses and of the tagged reply.
    pub codes: Vec<String>,
}

pub enum Stream {
    Plain(TcpStream),
    Tls(Box<native_tls::TlsStream<TcpStream>>),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(buf),
            Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(buf),
            Stream::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

pub struct Conn<S: Read + Write = Stream> {
    r: BufReader<S>,
    next_tag: u32,
}

fn tcp(host: &str, port: &str) -> Result<TcpStream> {
    let port: u16 = port.parse().map_err(|_| anyhow!("invalid port {port:?}"))?;
    let mut last = anyhow!("no address for {host}");
    for addr in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(s) => {
                s.set_read_timeout(Some(IO_TIMEOUT))?;
                s.set_write_timeout(Some(IO_TIMEOUT))?;
                return Ok(s);
            }
            Err(e) => last = e.into(),
        }
    }
    Err(last)
}

fn tls(host: &str, s: TcpStream) -> Result<native_tls::TlsStream<TcpStream>> {
    let connector = native_tls::TlsConnector::new()?;
    connector.connect(host, s).map_err(|e| anyhow!("TLS handshake failed: {e}"))
}

impl Conn<Stream> {
    /// Connects with implicit TLS (port 993).
    pub fn dial_tls(host: &str, port: &str) -> Result<Self> {
        let s = tls(host, tcp(host, port)?)?;
        let mut c = Conn::new(Stream::Tls(Box::new(s)));
        c.greeting()?;
        Ok(c)
    }

    /// Connects in plain text and upgrades with STARTTLS.
    pub fn dial_starttls(host: &str, port: &str) -> Result<Self> {
        let mut c = Conn::new(Stream::Plain(tcp(host, port)?));
        c.greeting()?;
        c.command(vec![Arg::Raw("STARTTLS".into())])?;
        let next_tag = c.next_tag;
        let Stream::Plain(s) = c.r.into_inner() else { unreachable!() };
        let mut c = Conn::new(Stream::Tls(Box::new(tls(host, s)?)));
        c.next_tag = next_tag;
        Ok(c)
    }
}

impl<S: Read + Write> Conn<S> {
    pub fn new(s: S) -> Self {
        Conn { r: BufReader::new(s), next_tag: 1 }
    }

    fn greeting(&mut self) -> Result<()> {
        match self.read_response()? {
            Response::Status { status, text, .. } if status == "BYE" => bail!("server closed: {text}"),
            Response::Status { .. } => Ok(()),
            other => bail!("unexpected greeting {other:?}"),
        }
    }

    /// Reads one full response, literals included.
    pub fn read_response(&mut self) -> Result<Response> {
        let mut buf = Vec::new();
        loop {
            let start = buf.len();
            let n = self.r.read_until(b'\n', &mut buf)?;
            if n == 0 {
                bail!("connection closed by server");
            }
            match literal_len(&buf[start..]) {
                Some(len) => {
                    let at = buf.len();
                    buf.resize(at + len, 0);
                    self.r.read_exact(&mut buf[at..])?;
                }
                None => break,
            }
        }
        parse_response(&buf)
    }

    /// Sends a command and reads until its tagged reply. A NO or BAD reply
    /// is an error carrying the server's text.
    pub fn command(&mut self, args: Vec<Arg>) -> Result<Done> {
        let tag = format!("A{}", self.next_tag);
        self.next_tag += 1;
        let mut done = Done::default();
        let mut line = tag.clone().into_bytes();
        for arg in args {
            line.push(b' ');
            match arg {
                Arg::Raw(s) => line.extend_from_slice(s.as_bytes()),
                Arg::Literal(b) => {
                    line.extend_from_slice(format!("{{{}}}\r\n", b.len()).as_bytes());
                    self.r.get_mut().write_all(&line)?;
                    self.r.get_mut().flush()?;
                    line.clear();
                    self.wait_continue(&tag, &mut done)?;
                    line.extend_from_slice(&b);
                }
            }
        }
        line.extend_from_slice(b"\r\n");
        self.r.get_mut().write_all(&line)?;
        self.r.get_mut().flush()?;
        loop {
            match self.read_response()? {
                Response::Tagged { tag: t, status, code, text } if t == tag => {
                    return finish(done, status, code, text);
                }
                r => collect(&mut done, r),
            }
        }
    }

    fn wait_continue(&mut self, tag: &str, done: &mut Done) -> Result<()> {
        loop {
            match self.read_response()? {
                Response::Continue => return Ok(()),
                Response::Tagged { tag: t, status, code, text } if t == tag => {
                    finish(std::mem::take(done), status, code, text)?;
                    bail!("server refused literal");
                }
                r => collect(done, r),
            }
        }
    }
}

fn collect(done: &mut Done, r: Response) {
    match r {
        Response::Data(v) => done.data.push(v),
        Response::Status { code, .. } if !code.is_empty() => done.codes.push(code),
        _ => {}
    }
}

fn finish(mut done: Done, status: String, code: String, text: String) -> Result<Done> {
    if status != "OK" {
        let code = if code.is_empty() { String::new() } else { format!("[{code}] ") };
        bail!("imap: {status} {code}{text}");
    }
    if !code.is_empty() {
        done.codes.push(code);
    }
    Ok(done)
}

/// The length of the literal a response line ends with ("{12}\r\n").
fn literal_len(line: &[u8]) -> Option<usize> {
    let line = line.strip_suffix(b"\n")?;
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let line = line.strip_suffix(b"}")?;
    let open = line.iter().rposition(|&b| b == b'{')?;
    let digits = &line[open + 1..];
    let digits = digits.strip_suffix(b"+").unwrap_or(digits);
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// Splits "[CODE] text" into its code and text.
fn split_code(rest: &str) -> (String, String) {
    let rest = rest.trim_start();
    if let Some(inner) = rest.strip_prefix('[')
        && let Some(end) = inner.find(']')
    {
        return (inner[..end].to_string(), inner[end + 1..].trim().to_string());
    }
    (String::new(), rest.trim().to_string())
}

fn first_word(s: &str) -> (&str, &str) {
    match s.find(' ') {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s.trim_end(), ""),
    }
}

pub fn parse_response(buf: &[u8]) -> Result<Response> {
    if buf.starts_with(b"+") {
        return Ok(Response::Continue);
    }
    if let Some(rest) = buf.strip_prefix(b"* ") {
        let head = String::from_utf8_lossy(&rest[..rest.len().min(16)]).to_string();
        let (word, _) = first_word(&head);
        let word = word.trim().to_ascii_uppercase();
        if matches!(word.as_str(), "OK" | "NO" | "BAD" | "BYE" | "PREAUTH") {
            let line = String::from_utf8_lossy(rest);
            let (_, after) = first_word(line.trim_end());
            let (code, text) = split_code(after);
            return Ok(Response::Status { status: word, code, text });
        }
        return Ok(Response::Data(parse_values(rest)?));
    }
    let line = String::from_utf8_lossy(buf);
    let line = line.trim_end();
    let (tag, rest) = first_word(line);
    let (status, rest) = first_word(rest);
    let (code, text) = split_code(rest);
    Ok(Response::Tagged {
        tag: tag.to_string(),
        status: status.to_ascii_uppercase(),
        code,
        text,
    })
}

/// Parses the values of an untagged data response.
pub fn parse_values(b: &[u8]) -> Result<Vec<Value>> {
    let mut p = Parser { b, i: 0 };
    p.items(false)
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn items(&mut self, nested: bool) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        loop {
            while self.i < self.b.len() && self.b[self.i] == b' ' {
                self.i += 1;
            }
            let Some(&c) = self.b.get(self.i) else { return Ok(out) };
            match c {
                b'\r' | b'\n' => return Ok(out),
                b')' => {
                    self.i += 1;
                    if nested {
                        return Ok(out);
                    }
                }
                b'(' => {
                    self.i += 1;
                    out.push(Value::List(self.items(true)?));
                }
                b'"' => out.push(self.quoted()?),
                b'{' => out.push(self.literal()?),
                _ => out.push(self.atom()),
            }
        }
    }

    fn quoted(&mut self) -> Result<Value> {
        self.i += 1;
        let mut s = Vec::new();
        while let Some(&c) = self.b.get(self.i) {
            self.i += 1;
            match c {
                b'\\' => {
                    if let Some(&n) = self.b.get(self.i) {
                        s.push(n);
                        self.i += 1;
                    }
                }
                b'"' => return Ok(Value::Str(s)),
                _ => s.push(c),
            }
        }
        bail!("unterminated quoted string")
    }

    fn literal(&mut self) -> Result<Value> {
        let close = self.b[self.i..]
            .iter()
            .position(|&c| c == b'}')
            .context("bad literal")?;
        let digits = String::from_utf8_lossy(&self.b[self.i + 1..self.i + close]).to_string();
        let n: usize = digits.trim_end_matches('+').parse().context("bad literal length")?;
        self.i += close + 1;
        if self.b[self.i..].starts_with(b"\r\n") {
            self.i += 2;
        } else if self.b[self.i..].starts_with(b"\n") {
            self.i += 1;
        }
        let end = (self.i + n).min(self.b.len());
        let v = self.b[self.i..end].to_vec();
        self.i = end;
        Ok(Value::Str(v))
    }

    fn atom(&mut self) -> Value {
        let start = self.i;
        while let Some(&c) = self.b.get(self.i) {
            match c {
                b' ' | b'(' | b')' | b'\r' | b'\n' | b'"' | b'{' => break,
                b'[' => {
                    // BODY[1.2] and the like: keep the section in the atom.
                    let mut depth = 0;
                    while let Some(&c) = self.b.get(self.i) {
                        self.i += 1;
                        match c {
                            b'[' => depth += 1,
                            b']' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => self.i += 1,
            }
        }
        let s = String::from_utf8_lossy(&self.b[start..self.i]).into_owned();
        if s.eq_ignore_ascii_case("NIL") { Value::Nil } else { Value::Atom(s) }
    }
}

/// Encodes a mailbox name in IMAP's modified UTF-7 (RFC 3501 §5.1.3).
pub fn encode_mailbox(name: &str) -> String {
    use base64::Engine;
    let mut out = String::new();
    let mut pending: Vec<u16> = Vec::new();
    let flush = |pending: &mut Vec<u16>, out: &mut String| {
        if pending.is_empty() {
            return;
        }
        let bytes: Vec<u8> = pending.iter().flat_map(|u| u.to_be_bytes()).collect();
        let enc = base64::engine::general_purpose::STANDARD_NO_PAD.encode(bytes);
        out.push('&');
        out.push_str(&enc.replace('/', ","));
        out.push('-');
        pending.clear();
    };
    for c in name.chars() {
        if (' '..='~').contains(&c) {
            flush(&mut pending, &mut out);
            if c == '&' {
                out.push_str("&-");
            } else {
                out.push(c);
            }
        } else {
            let mut buf = [0u16; 2];
            pending.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    flush(&mut pending, &mut out);
    out
}

/// Decodes a mailbox name from modified UTF-7; invalid input stays as is.
pub fn decode_mailbox(name: &str) -> String {
    use base64::Engine;
    let mut out = String::new();
    let mut rest = name;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let Some(end) = after.find('-') else { return name.to_string() };
        let chunk = &after[..end];
        if chunk.is_empty() {
            out.push('&');
        } else {
            let Ok(bytes) =
                base64::engine::general_purpose::STANDARD_NO_PAD.decode(chunk.replace(',', "/"))
            else {
                return name.to_string();
            };
            let units: Vec<u16> =
                bytes.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            match String::from_utf16(&units) {
                Ok(s) => out.push_str(&s),
                Err(_) => return name.to_string(),
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A fake server: reads from a script, records what the client wrote.
    struct Fake {
        input: Cursor<Vec<u8>>,
        written: Vec<u8>,
    }

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.written.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn parses_fetch_with_literal() {
        let raw = b"5 FETCH (UID 42 FLAGS (\\Seen \\Flagged) BODY[1.2] {5}\r\nhello INTERNALDATE \"17-Jul-1996 02:44:25 -0700\")\r\n";
        let v = parse_values(raw).unwrap();
        assert_eq!(v[0], Value::Atom("5".into()));
        let items = v[2].list();
        assert_eq!(items[0].text().unwrap(), "UID");
        assert_eq!(items[3].list().len(), 2);
        assert_eq!(items[4].text().unwrap(), "BODY[1.2]");
        assert_eq!(items[5], Value::Str(b"hello".to_vec()));
        assert_eq!(items[7].text().unwrap(), "17-Jul-1996 02:44:25 -0700");
    }

    #[test]
    fn parses_statuses() {
        assert_eq!(
            parse_response(b"A3 OK [COPYUID 1 5 9] done\r\n").unwrap(),
            Response::Tagged {
                tag: "A3".into(),
                status: "OK".into(),
                code: "COPYUID 1 5 9".into(),
                text: "done".into()
            }
        );
        assert!(matches!(parse_response(b"* OK IMAP ready\r\n").unwrap(), Response::Status { .. }));
        assert_eq!(parse_response(b"+ go ahead\r\n").unwrap(), Response::Continue);
        let r = parse_response(b"* LIST (\\HasNoChildren \\Sent) \"/\" \"Sent\"\r\n").unwrap();
        let Response::Data(v) = r else { panic!() };
        assert_eq!(v[3], Value::Str(b"Sent".to_vec()));
        assert_eq!(literal_len(b"* 1 FETCH (BODY[] {12}\r\n"), Some(12));
        assert_eq!(literal_len(b"A1 OK done\r\n"), None);
    }

    #[test]
    fn command_round_trip_with_literals() {
        let script = b"+ ready\r\n* 1 EXISTS\r\n* 1 FETCH (BODY[] {4}\r\nab\r\n)\r\nA1 OK [APPENDUID 3 9] done\r\n";
        let mut c = Conn::new(Fake { input: Cursor::new(script.to_vec()), written: vec![] });
        let done = c
            .command(vec![Arg::Raw("LOGIN".into()), astring("bryanü"), astring("p\"w")])
            .unwrap();
        assert_eq!(done.data.len(), 2);
        assert_eq!(done.data[1][2].list()[1], Value::Str(b"ab\r\n".to_vec()));
        assert_eq!(done.codes, ["APPENDUID 3 9"]);
        let written = String::from_utf8(c.r.get_ref().written.clone()).unwrap();
        assert_eq!(written, "A1 LOGIN {7}\r\nbryanü \"p\\\"w\"\r\n");

        let mut c = Conn::new(Fake { input: Cursor::new(b"A1 NO [AUTHENTICATIONFAILED] bad\r\n".to_vec()), written: vec![] });
        let err = c.command(vec![Arg::Raw("NOOP".into())]).unwrap_err();
        assert_eq!(err.to_string(), "imap: NO [AUTHENTICATIONFAILED] bad");
    }

    #[test]
    fn modified_utf7() {
        for (plain, enc) in [
            ("INBOX", "INBOX"),
            ("Entwürfe", "Entw&APw-rfe"),
            ("A&B", "A&-B"),
            ("日本語", "&ZeVnLIqe-"),
        ] {
            assert_eq!(encode_mailbox(plain), enc);
            assert_eq!(decode_mailbox(enc), plain);
        }
    }
}
