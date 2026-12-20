//! Sends a request and reads the response, as the Go build's httpclient.go.
//! Blocking: call it from a background thread.

use super::certs::ClientIdentity;
use super::model::*;
use super::query::apply_query_params;
use super::store::Store;
use std::collections::HashMap;
use std::io::Read;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeaderLine {
    pub key: String,
    pub value: String,
}

/// The outcome of a send. `error` is set (and the rest mostly empty) when no
/// response arrived.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SendResult {
    pub status_code: i32,
    /// "200 OK".
    pub status: String,
    /// Sorted by key; keys in Go's canonical casing.
    pub headers: Vec<HeaderLine>,
    /// Text as shown (JSON indented), or a `[binary response: N bytes]` marker.
    pub body: String,
    pub duration_ms: i64,
    /// Decoded body bytes read (at most 8 MB).
    pub size: i64,
    pub error: String,
    pub final_url: String,
    /// The body is JSON that was indented for reading.
    pub json: bool,
    /// A binary body's bytes; empty for text. In memory only.
    pub bytes: Vec<u8>,
    /// Media type without parameters, lowercase.
    pub mime: String,
    /// A name for saving the body.
    pub filename: String,
}

impl SendResult {
    fn err(msg: impl Into<String>) -> SendResult {
        SendResult { error: msg.into(), ..Default::default() }
    }

    /// A binary body the UI can try to show as an image.
    pub fn is_image(&self) -> bool {
        !self.bytes.is_empty() && self.mime.starts_with("image/")
    }
}

const MAX_BODY: usize = 8 << 20;

impl Store {
    /// Sends `req` (authorization already applied, see `Workspace::apply_auth`)
    /// with `vars` interpolated, and the certificate when the URL is https.
    pub fn send(&self, req: &Request, vars: &Vars, settings: &Settings, cert: Option<&Certificate>) -> SendResult {
        let identity = match cert {
            Some(c) if url_is_https(&interpolate(&req.url, vars)) => match self.client_identity(c) {
                Ok(id) => Some(id),
                Err(e) => return SendResult::err(format!("Certificate: {e}")),
            },
            _ => None,
        };
        send_with(req, vars, settings, identity)
    }
}

fn url_is_https(raw: &str) -> bool {
    let raw = raw.trim();
    !raw.contains("://") || raw.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))
}

/// Sends without a certificate store; `identity` is an already loaded one.
pub fn send_with(req: &Request, vars: &Vars, settings: &Settings, identity: Option<ClientIdentity>) -> SendResult {
    let start = Instant::now();
    let elapsed = || start.elapsed().as_millis() as i64;
    let mut raw_url = interpolate(&req.url, vars).trim().to_string();
    if raw_url.is_empty() {
        return SendResult::err("Enter a URL to send this request");
    }
    if !raw_url.contains("://") {
        raw_url = format!("https://{raw_url}");
    }
    let method = match req.method.trim().to_uppercase() {
        m if m.is_empty() => "GET".to_string(),
        m => m,
    };
    let body_text = interpolate(&req.body, vars);
    let has_body = req.body_type != "none" && !body_text.is_empty();
    let raw_url = apply_query_params(&raw_url, &req.query, vars);
    let url = match reqwest::Url::parse(&raw_url) {
        Ok(u) => u,
        Err(e) => return SendResult::err(format!("That URL is not valid: {e}")),
    };
    let method = match reqwest::Method::from_bytes(method.as_bytes()) {
        Ok(m) => m,
        Err(_) => return SendResult::err(format!("That URL is not valid: net/http: invalid method {method:?}")),
    };

    let mut headers = reqwest::header::HeaderMap::new();
    let mut has_ct = false;
    for h in req.headers.iter().filter(|h| h.enabled && !h.key.trim().is_empty()) {
        let key = interpolate(&h.key, vars);
        has_ct |= key.trim().eq_ignore_ascii_case("content-type");
        if let Err(e) = set_header(&mut headers, &key, &interpolate(&h.value, vars)) {
            return SendResult { error: e, duration_ms: elapsed(), final_url: raw_url, ..Default::default() };
        }
    }
    let mut defaults = vec![];
    if has_body && !has_ct {
        let ct = match req.body_type.as_str() {
            "json" => "application/json",
            "xml" => "application/xml",
            _ => "text/plain; charset=utf-8",
        };
        defaults.push(("Content-Type".to_string(), ct.to_string()));
    }
    if headers.get("user-agent").is_none_or(|v| v.is_empty()) {
        defaults.push(("User-Agent".into(), "Oxide Post/1.0".into()));
    }
    match req.auth_type.as_str() {
        "bearer" => defaults.push(("Authorization".into(), format!("Bearer {}", interpolate(&req.bearer, vars)))),
        "basic" => {
            use base64::Engine;
            let creds = format!("{}:{}", interpolate(&req.username, vars), interpolate(&req.password, vars));
            defaults.push(("Authorization".into(), format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(creds))));
        }
        _ => {}
    }
    for (k, v) in defaults {
        if let Err(e) = set_header(&mut headers, &k, &v) {
            return SendResult { error: e, duration_ms: elapsed(), final_url: raw_url, ..Default::default() };
        }
    }

    let is_https = url.scheme().eq_ignore_ascii_case("https");
    let mut builder = reqwest::blocking::Client::builder()
        .min_tls_version(reqwest::tls::Version::TLS_1_2)
        .danger_accept_invalid_certs(settings.skip_verify)
        .http1_title_case_headers()
        .redirect(if settings.follow_redirects { reqwest::redirect::Policy::limited(10) } else { reqwest::redirect::Policy::none() })
        .timeout(if settings.timeout_ms > 0 { Some(Duration::from_millis(settings.timeout_ms as u64)) } else { None });
    if let Some(id) = identity.filter(|_| is_https) {
        builder = builder.identity(id.identity);
        for c in id.chain {
            builder = builder.add_root_certificate(c);
        }
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(e) => return SendResult::err(error_chain(&e)),
    };
    let mut rb = client.request(method, url).headers(headers);
    if has_body {
        rb = rb.body(body_text);
    }
    let resp = match rb.send() {
        Ok(r) => r,
        Err(e) => {
            let msg = if e.is_timeout() {
                format!("The request timed out after {:.0}s", settings.timeout_ms as f64 / 1000.0)
            } else {
                error_chain(&e)
            };
            return SendResult { error: msg, duration_ms: elapsed(), final_url: raw_url, ..Default::default() };
        }
    };
    let final_url = resp.url().to_string();
    let code = resp.status();
    let mut out = SendResult {
        status_code: code.as_u16() as i32,
        status: format!("{} {}", code.as_u16(), code.canonical_reason().unwrap_or("")).trim_end().to_string(),
        final_url,
        ..Default::default()
    };
    for (k, v) in resp.headers() {
        out.headers.push(HeaderLine { key: canonical_header_key(k.as_str()), value: String::from_utf8_lossy(v.as_bytes()).into_owned() });
    }
    out.headers.sort_by(|a, b| a.key.cmp(&b.key));
    let content_type = resp.headers().get("content-type").map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()).unwrap_or_default();
    let disposition = resp.headers().get("content-disposition").map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
    let url_path = resp.url().path().to_string();

    let mut data = Vec::new();
    if let Err(e) = resp.take(MAX_BODY as u64 + 1).read_to_end(&mut data) {
        let msg = if is_timeout(&e) {
            format!("The request timed out after {:.0}s", settings.timeout_ms as f64 / 1000.0)
        } else {
            format!("Could not read the response: {}", error_chain(&e))
        };
        return SendResult { error: msg, duration_ms: elapsed(), final_url: out.final_url, ..Default::default() };
    }
    let truncated = data.len() > MAX_BODY;
    data.truncate(MAX_BODY);
    out.duration_ms = elapsed();
    out.size = data.len() as i64;

    let mut mime = response_media_type(&content_type);
    if mime.is_empty() {
        mime = response_media_type(detect_content_type(&data));
    }
    out.filename = response_filename(disposition.as_deref(), &url_path, &mime);
    out.mime = mime;

    // Text keeps its readable form, JSON indented. Anything else is binary:
    // the bytes stay so the pane can show an image or a file card.
    if response_is_text(&data, &out.mime) {
        let (mut text, json) = display_body(&data, &content_type);
        if truncated {
            text.push_str("\n\n\u{2026} response cut off after 8 MB");
        }
        out.body = text;
        out.json = json;
    } else {
        out.body = format!("[binary response: {} bytes]", data.len());
        out.bytes = data;
    }
    out
}

/// Sets a header like Go's `Header.Set`, replacing earlier values.
fn set_header(headers: &mut reqwest::header::HeaderMap, key: &str, value: &str) -> Result<(), String> {
    let name = reqwest::header::HeaderName::from_bytes(key.trim().as_bytes())
        .map_err(|_| format!("net/http: invalid header field name {key:?}"))?;
    let value =
        reqwest::header::HeaderValue::from_str(value).map_err(|_| format!("net/http: invalid header field value for {key:?}"))?;
    headers.insert(name, value);
    Ok(())
}

fn is_timeout(e: &std::io::Error) -> bool {
    let mut src: Option<&(dyn std::error::Error + 'static)> = e.get_ref().map(|e| e as _);
    while let Some(s) = src {
        if s.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_timeout()) {
            return true;
        }
        src = s.source();
    }
    e.kind() == std::io::ErrorKind::TimedOut
}

/// An error and its causes, "a: b: c", skipping repeats.
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut parts = vec![e.to_string()];
    let mut src = e.source();
    while let Some(s) = src {
        let t = s.to_string();
        if !parts.iter().any(|p| p.contains(&t)) {
            parts.push(t);
        }
        src = s.source();
    }
    parts.join(": ")
}

/// Go's `textproto.CanonicalMIMEHeaderKey`: "content-type" → "Content-Type".
pub fn canonical_header_key(k: &str) -> String {
    if !k.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)) {
        return k.to_string();
    }
    let mut upper = true;
    k.chars()
        .map(|c| {
            let out = if upper { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() };
            upper = c == '-';
            out
        })
        .collect()
}

/// Splits `type/subtype; a=b; c="d"` into the lowercase type and parameters,
/// like Go's `mime.ParseMediaType` (RFC 2231 `name*=` values decoded).
pub fn parse_media_type(v: &str) -> Option<(String, HashMap<String, String>)> {
    let (mt, mut rest) = v.split_once(';').unwrap_or((v, ""));
    let mt = mt.trim().to_lowercase();
    if mt.is_empty() || !mt.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~/".contains(&b)) {
        return None;
    }
    let mut params = HashMap::new();
    loop {
        rest = rest.trim_start_matches([' ', '\t', ';']);
        if rest.is_empty() {
            break;
        }
        let (key, after) = rest.split_once('=')?;
        let key = key.trim().to_lowercase();
        let after = after.trim_start();
        let (value, next) = if let Some(q) = after.strip_prefix('"') {
            let mut val = String::new();
            let mut chars = q.char_indices();
            let mut end = None;
            while let Some((i, c)) = chars.next() {
                match c {
                    '\\' => val.extend(chars.next().map(|(_, c)| c)),
                    '"' => {
                        end = Some(i + 1);
                        break;
                    }
                    c => val.push(c),
                }
            }
            (val, &q[end?..])
        } else {
            let end = after.find(';').unwrap_or(after.len());
            (after[..end].trim().to_string(), &after[end..])
        };
        if let Some(base) = key.strip_suffix('*') {
            // charset'lang'percent-encoded
            let enc = value.splitn(3, '\'').nth(2).unwrap_or(&value);
            if let Ok(dec) = super::query::query_unescape(&enc.replace('+', "%2B")) {
                params.insert(base.to_string(), dec);
            }
        } else {
            params.entry(key).or_insert(value);
        }
        rest = next;
    }
    Some((mt, params))
}

/// The media type without parameters, lowercase, or "".
pub fn response_media_type(content_type: &str) -> String {
    match parse_media_type(content_type) {
        Some((mt, _)) => mt,
        None => content_type.split(';').next().unwrap_or("").trim().to_lowercase(),
    }
}

/// A body reads as text even when its bytes could decode as an image (SVG).
pub fn textual_media_type(mt: &str) -> bool {
    mt.starts_with("text/")
        || mt.ends_with("+json")
        || mt.ends_with("+xml")
        || matches!(
            mt,
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/x-javascript"
                | "application/ecmascript"
                | "application/graphql"
                | "application/x-www-form-urlencoded"
                | "image/svg+xml"
        )
}

/// A body meant to be downloaded rather than read, whatever its bytes.
pub fn binary_media_type(mt: &str) -> bool {
    ["image/", "audio/", "video/", "font/"].iter().any(|p| mt.starts_with(p))
        || matches!(
            mt,
            "application/pdf"
                | "application/zip"
                | "application/gzip"
                | "application/x-gzip"
                | "application/x-tar"
                | "application/x-7z-compressed"
                | "application/x-rar-compressed"
                | "application/msword"
                | "application/vnd.ms-excel"
                | "application/vnd.ms-powerpoint"
                | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
                | "application/octet-stream"
                | "application/wasm"
        )
}

pub fn response_is_text(data: &[u8], mt: &str) -> bool {
    std::str::from_utf8(data).is_ok() && (textual_media_type(mt) || !binary_media_type(mt))
}

/// Content-Disposition first, then the last URL path segment when it has an
/// extension, then "response" plus an extension for the type.
pub fn response_filename(disposition: Option<&str>, url_path: &str, mt: &str) -> String {
    if let Some((_, params)) = disposition.and_then(parse_media_type)
        && let Some(name) = params.get("filename").and_then(|n| safe_filename(n)) {
            return name;
        }
    let path = super::query::query_unescape(&url_path.replace('+', "%2B")).unwrap_or_else(|_| url_path.to_string());
    if let Some(base) = safe_filename(&path)
        && base.contains('.') {
            return base;
        }
    format!("response{}", response_extension(mt))
}

/// Keeps a server-provided name to a single harmless file name.
fn safe_filename(name: &str) -> Option<String> {
    let name = name.trim().replace('\\', "/");
    let base = name.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if base.is_empty() || base == "." || base == ".." {
        return None;
    }
    Some(base.to_string())
}

pub fn response_extension(mt: &str) -> &'static str {
    match mt {
        "image/jpeg" => ".jpg",
        "image/png" => ".png",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/bmp" => ".bmp",
        "image/svg+xml" => ".svg",
        "image/avif" => ".avif",
        "image/x-icon" | "image/vnd.microsoft.icon" => ".ico",
        "application/pdf" => ".pdf",
        "application/zip" => ".zip",
        "application/gzip" | "application/x-gzip" => ".gz",
        "application/json" => ".json",
        "application/xml" | "text/xml" => ".xml",
        "application/javascript" | "text/javascript" => ".js",
        "application/wasm" => ".wasm",
        "text/plain" => ".txt",
        "text/html" => ".html",
        "text/css" => ".css",
        "text/csv" => ".csv",
        "audio/mpeg" => ".mp3",
        "video/mp4" => ".mp4",
        "application/octet-stream" => ".bin",
        _ => "",
    }
}

/// A subset of Go's `http.DetectContentType` (the WHATWG sniffing table).
pub fn detect_content_type(data: &[u8]) -> &'static str {
    let data = &data[..data.len().min(512)];
    let ws = data.iter().position(|b| !matches!(b, b'\t' | b'\n' | 0x0c | b'\r' | b' ')).unwrap_or(data.len());
    let trimmed = &data[ws..];
    let html_tags: [&[u8]; 17] = [
        b"<!DOCTYPE HTML", b"<HTML", b"<HEAD", b"<SCRIPT", b"<IFRAME", b"<H1", b"<DIV", b"<FONT", b"<TABLE", b"<A", b"<STYLE",
        b"<TITLE", b"<B", b"<BODY", b"<BR", b"<P", b"<!--",
    ];
    for tag in html_tags {
        if trimmed.len() > tag.len()
            && trimmed[..tag.len()].eq_ignore_ascii_case(tag)
            && matches!(trimmed[tag.len()], b' ' | b'>')
        {
            return "text/html; charset=utf-8";
        }
    }
    if trimmed.starts_with(b"<?xml") {
        return "text/xml; charset=utf-8";
    }
    let sigs: [(&[u8], &str); 14] = [
        (b"%PDF-", "application/pdf"),
        (b"%!PS-Adobe-", "application/postscript"),
        (b"\xFE\xFF", "text/plain; charset=utf-16be"),
        (b"\xFF\xFE", "text/plain; charset=utf-16le"),
        (b"\xEF\xBB\xBF", "text/plain; charset=utf-8"),
        (b"GIF87a", "image/gif"),
        (b"GIF89a", "image/gif"),
        (b"\x89PNG\r\n\x1a\n", "image/png"),
        (b"\xFF\xD8\xFF", "image/jpeg"),
        (b"BM", "image/bmp"),
        (b"\x00\x00\x01\x00", "image/x-icon"),
        (b"PK\x03\x04", "application/zip"),
        (b"\x1F\x8B\x08", "application/x-gzip"),
        (b"\x00asm", "application/wasm"),
    ];
    for (sig, ct) in sigs {
        if data.starts_with(sig) {
            return ct;
        }
    }
    if data.len() >= 14 && &data[..4] == b"RIFF" && &data[8..14] == b"WEBPVP" {
        return "image/webp";
    }
    if data.iter().any(|&b| matches!(b, 0x00..=0x08 | 0x0B | 0x0E..=0x1A | 0x1C..=0x1F)) {
        "application/octet-stream"
    } else {
        "text/plain; charset=utf-8"
    }
}

/// The body as shown, and whether it is JSON that was indented for reading.
pub fn display_body(data: &[u8], content_type: &str) -> (String, bool) {
    let Ok(s) = std::str::from_utf8(data) else { return (String::new(), false) };
    let trimmed = s.trim();
    if (content_type.to_lowercase().contains("json") || trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde::de::IgnoredAny>(trimmed).is_ok()
    {
        return (indent_json(trimmed), true);
    }
    (s.to_string(), false)
}

/// Go's `json.Indent(dst, src, "", "  ")` for valid JSON: whitespace is
/// rewritten, everything else (key order, numbers, escapes) kept byte for byte.
pub fn indent_json(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = Vec::with_capacity(b.len() * 2);
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    let newline = |out: &mut Vec<u8>, depth: usize| {
        out.push(b'\n');
        out.extend(std::iter::repeat_n(b' ', depth * 2));
    };
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            b' ' | b'\t' | b'\n' | b'\r' => {}
            b'"' => {
                in_str = true;
                out.push(c);
            }
            b'{' | b'[' => {
                out.push(c);
                let close = if c == b'{' { b'}' } else { b']' };
                let next = b[i + 1..].iter().position(|x| !matches!(x, b' ' | b'\t' | b'\n' | b'\r'));
                if let Some(n) = next.filter(|&n| b[i + 1 + n] == close) {
                    out.push(close);
                    i += n + 2;
                    continue;
                }
                depth += 1;
                newline(&mut out, depth);
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            b',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            b':' => out.extend_from_slice(b": "),
            _ => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| src.to_string())
}

/// "Key: value" lines.
pub fn headers_text(h: &[HeaderLine]) -> String {
    h.iter().map(|l| format!("{}: {}", l.key, l.value)).collect::<Vec<_>>().join("\n")
}

/// "idle", "ok", "redirect", "warn" or "error".
pub fn status_kind(code: i32) -> &'static str {
    match code {
        0 => "idle",
        c if c < 300 => "ok",
        c if c < 400 => "redirect",
        c if c < 500 => "warn",
        _ => "error",
    }
}

pub fn short_size(n: i64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

pub fn short_duration(ms: i64) -> String {
    if ms < 1000 { format!("{ms} ms") } else { format!("{:.2} s", ms as f64 / 1000.0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// A one-shot HTTP server: answers each connection with `response` and
    /// reports the request head it read.
    fn serve(responses: Vec<Vec<u8>>) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for response in responses {
                let Ok((mut s, _)) = listener.accept() else { return };
                let mut head = Vec::new();
                let mut buf = [0u8; 4096];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&head).into_owned();
                let len: usize = text
                    .lines()
                    .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                    .unwrap_or(0);
                let body_start = text.find("\r\n\r\n").map(|i| i + 4).unwrap_or(head.len());
                while head.len() < body_start + len {
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&head).into_owned());
                let _ = s.write_all(&response);
            }
        });
        (addr, rx)
    }

    fn ok(headers: &str, body: &[u8]) -> Vec<u8> {
        let mut r = format!("HTTP/1.1 200 OK\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
        r.extend_from_slice(body);
        r
    }

    fn settings() -> Settings {
        Settings { timeout_ms: 5000, ..default_data().settings }
    }

    fn get(url: &str) -> Request {
        Request { method: "GET".into(), url: url.into(), ..Default::default() }
    }

    fn row(key: &str, value: &str, enabled: bool) -> KV {
        KV { id: new_id("q"), key: key.into(), value: value.into(), enabled, secret: false }
    }

    #[test]
    fn sends_enabled_query_params_once() {
        let (addr, rx) = serve(vec![ok("", b""), ok("", b"")]);
        let mut req = get(&format!("{addr}/search"));
        req.query = vec![row("q", "{{term}}", true), row("limit", "10", true), row("off", "x", false), row("", "ignored", true)];
        let vars: Vars = [("term".to_string(), "a b&c".to_string())].into();
        let res = send_with(&req, &vars, &settings(), None);
        assert_eq!(res.error, "");
        let head = rx.recv().unwrap();
        let line = head.lines().next().unwrap();
        assert!(line.contains("/search?") && line.contains("q=a+b%26c") && line.contains("limit=10"), "{line}");
        assert!(!line.contains("off="), "{line}");

        let mut req = get(&format!("{addr}/search?q=one"));
        req.query = vec![row("q", "one", true)];
        assert_eq!(send_with(&req, &Vars::new(), &settings(), None).error, "");
        assert!(rx.recv().unwrap().starts_with("GET /search?q=one HTTP/1.1"));
    }

    #[test]
    fn sends_headers_auth_and_body() {
        let (addr, rx) = serve(vec![ok("Content-Type: application/json\r\nX-Two: b\r\nX-Two: a\r\n", br#"{"a":[1,2],"b":{}}"#)]);
        let mut req = Request {
            method: "post".into(),
            url: format!("{addr}/p"),
            body_type: "json".into(),
            body: r#"{"n":"{{name}}"}"#.into(),
            auth_type: "bearer".into(),
            bearer: "folder-{{token}}".into(),
            headers: vec![row("X-Off", "no", false), row("x-custom", "{{name}}", true)],
            ..Default::default()
        };
        let vars: Vars = [("token", "secret"), ("name", "ada")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        let res = send_with(&req, &vars, &settings(), None);
        assert_eq!(res.error, "");
        let head = rx.recv().unwrap();
        assert!(head.starts_with("POST /p HTTP/1.1"));
        assert!(head.contains("Authorization: Bearer folder-secret"), "{head}");
        assert!(head.contains("Content-Type: application/json"), "{head}");
        assert!(head.contains("User-Agent: Oxide Post/1.0"), "{head}");
        assert!(head.contains("X-Custom: ada"), "{head}");
        assert!(!head.contains("X-Off"));
        assert!(head.ends_with(r#"{"n":"ada"}"#));
        assert_eq!((res.status_code, res.status.as_str()), (200, "200 OK"));
        assert!(res.json);
        assert_eq!(res.body, "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": {}\n}");
        assert_eq!(res.mime, "application/json");
        let keys: Vec<_> = res.headers.iter().map(|h| h.key.as_str()).collect();
        assert!(keys.windows(2).all(|w| w[0] <= w[1]) && keys.contains(&"Content-Type"), "{keys:?}");

        req.auth_type = "basic".into();
        req.username = "ada".into();
        req.password = "pw".into();
        let (addr, rx) = serve(vec![ok("", b"")]);
        req.url = addr;
        send_with(&req, &Vars::new(), &settings(), None);
        assert!(rx.recv().unwrap().contains("Authorization: Basic YWRhOnB3"));
    }

    #[test]
    fn reads_image_and_binary_responses() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x04\x00\x00\x00\x03\x08\x06\x00\x00\x00";
        let (addr, _rx) = serve(vec![
            ok("Content-Type: image/png\r\nContent-Disposition: inline; filename=\"chart.png\"\r\n", png),
            ok("Content-Type: application/pdf\r\n", b"%PDF-1.4\nnot really a pdf"),
            ok("Content-Type: text/plain; charset=utf-8\r\n", b"hello"),
            ok("", b"\x89PNG\r\n\x1a\n\x00\x00"),
        ]);
        let res = send_with(&get(&format!("{addr}/render")), &Vars::new(), &settings(), None);
        assert_eq!(res.error, "");
        assert!(res.is_image());
        assert_eq!((res.mime.as_str(), res.filename.as_str(), res.json), ("image/png", "chart.png", false));
        assert_eq!(res.bytes, png);

        let res = send_with(&get(&format!("{addr}/files/report.pdf")), &Vars::new(), &settings(), None);
        assert_eq!(res.bytes, b"%PDF-1.4\nnot really a pdf");
        assert!(!res.is_image());
        assert_eq!(res.filename, "report.pdf");
        assert!(res.body.starts_with('['));

        let res = send_with(&get(&format!("{addr}/greeting")), &Vars::new(), &settings(), None);
        assert_eq!((res.body.as_str(), res.bytes.len()), ("hello", 0));
        assert_eq!(res.filename, "response.txt");

        // No Content-Type: the bytes are sniffed.
        let res = send_with(&get(&format!("{addr}/x")), &Vars::new(), &settings(), None);
        assert_eq!(res.mime, "image/png");
    }

    #[test]
    fn decodes_gzip_and_follows_redirects() {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(b"plain text after gzip").unwrap();
        let gz = gz.finish().unwrap();
        let redirect = b"HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
        let (addr, rx) =
            serve(vec![redirect.clone(), ok("Content-Type: text/plain\r\nContent-Encoding: gzip\r\n", &gz), redirect]);
        let res = send_with(&get(&format!("{addr}/start")), &Vars::new(), &settings(), None);
        assert_eq!(res.error, "");
        assert_eq!(res.body, "plain text after gzip");
        assert!(res.final_url.ends_with("/final"), "{}", res.final_url);
        assert!(rx.recv().unwrap().to_lowercase().contains("accept-encoding: gzip"));

        let no_follow = Settings { follow_redirects: false, ..settings() };
        let res = send_with(&get(&format!("{addr}/start")), &Vars::new(), &no_follow, None);
        assert_eq!((res.status_code, res.status.as_str()), (302, "302 Found"));
    }

    #[test]
    fn reports_user_facing_errors() {
        assert_eq!(send_with(&get("  "), &Vars::new(), &settings(), None).error, "Enter a URL to send this request");
        assert!(send_with(&get("http://exa mple.com"), &Vars::new(), &settings(), None).error.starts_with("That URL is not valid: "));
        // A server that never answers times out.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let _keep = listener.accept();
            std::thread::sleep(Duration::from_secs(3));
        });
        let quick = Settings { timeout_ms: 300, ..settings() };
        let res = send_with(&get(&format!("http://{addr}/")), &Vars::new(), &quick, None);
        assert_eq!(res.error, "The request timed out after 0s");
        assert_eq!(res.final_url, format!("http://{addr}/"));
    }

    #[test]
    fn media_helpers() {
        assert_eq!(response_media_type("Text/HTML; charset=utf-8"), "text/html");
        assert_eq!(response_media_type("bogus;"), "bogus");
        assert!(response_is_text(b"<svg/>", "image/svg+xml"));
        assert!(!response_is_text(b"abc", "image/png"));
        assert!(!response_is_text(b"\xff\xfe", "text/plain"));
        assert_eq!(response_filename(Some("attachment; filename*=UTF-8''r%C3%A9sum%C3%A9.pdf"), "/", "application/pdf"), "résumé.pdf");
        assert_eq!(response_filename(Some(r#"attachment; filename="../../evil.exe""#), "/", ""), "evil.exe");
        assert_eq!(response_filename(None, "/api/users", "application/json"), "response.json");
        assert_eq!(canonical_header_key("x-request-id"), "X-Request-Id");
        assert_eq!(detect_content_type(b"  <html><body>"), "text/html; charset=utf-8");
        assert_eq!(detect_content_type(b"{\"a\":1}"), "text/plain; charset=utf-8");
        assert_eq!(indent_json(r#"{"a" : [ ], "b":"x,\"y"}"#), "{\n  \"a\": [],\n  \"b\": \"x,\\\"y\"\n}");
        assert_eq!(display_body(b"[1, 2]", ""), ("[\n  1,\n  2\n]".to_string(), true));
        assert_eq!(display_body(b"not json", "application/json"), ("not json".to_string(), false));
        assert_eq!(status_kind(404), "warn");
        assert_eq!(short_size(2048), "2.0 KB");
        assert_eq!(short_duration(1234), "1.23 s");
        assert_eq!(headers_text(&[HeaderLine { key: "A".into(), value: "1".into() }, HeaderLine { key: "B".into(), value: "2".into() }]), "A: 1\nB: 2");
    }
}
