//! Decoding received mail: bodies, HTML to text, encoded header words.

use std::collections::HashMap;
use std::sync::LazyLock;

use base64::Engine;
use mail_parser::{MessageParser, MimeHeaders, PartType};
use regex::Regex;

const PART_LIMIT: usize = 4 << 20;

static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
static BLOCK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)</?(p|div|br|tr|li|h[1-6]|blockquote|table)[^>]*>").unwrap()
});
static SCRIPT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<script\b[^>]*>.*?</script>").unwrap());
static STYLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<style\b[^>]*>.*?</style>").unwrap());
static HEAD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<head\b[^>]*>.*?</head>").unwrap());
static SPACE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t\x{00a0}]+").unwrap());
static BLANK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());

/// Decodes a raw RFC 5322 message into its plain text (for quoting) and
/// its HTML body (for rich rendering, "" when there is none). The plain
/// text falls back to the HTML as text, then to the raw body.
pub fn parse_body(raw: &[u8]) -> (String, String) {
    let Some(msg) = MessageParser::default().parse(raw) else {
        return (tidy_text(&raw_body(raw)), String::new());
    };
    let mut plain = String::new();
    let mut html = String::new();
    let mut images: HashMap<String, String> = HashMap::new();
    for part in &msg.parts {
        if matches!(part.body, PartType::Multipart(_) | PartType::Message(_)) {
            continue;
        }
        let ct = part
            .content_type()
            .map(|c| match c.subtype() {
                Some(sub) => format!("{}/{}", c.ctype(), sub),
                None => c.ctype().to_string(),
            })
            .unwrap_or_else(|| "text/plain".into())
            .to_ascii_lowercase();
        let disp = part
            .content_disposition()
            .map(|d| d.ctype().to_ascii_lowercase())
            .unwrap_or_default();
        let data = part.contents();
        let data = &data[..data.len().min(PART_LIMIT)];
        let inline = disp == "inline" || (disp != "attachment" && ct.starts_with("text/"));
        if inline {
            if ct.starts_with("text/plain") && plain.trim().is_empty() {
                plain = String::from_utf8_lossy(data).into_owned();
            } else if ct.starts_with("text/html") && html.is_empty() {
                html = String::from_utf8_lossy(data).into_owned();
            }
        }
        if ct.starts_with("image/")
            && let Some(cid) = part.content_id()
        {
            let cid = cid.trim().trim_matches(['<', '>']);
            if !cid.is_empty() {
                let uri = format!(
                    "data:{ct};base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(data)
                );
                images.insert(cid.to_string(), uri);
            }
        }
    }
    for (cid, uri) in &images {
        html = html.replace(&format!("cid:{cid}"), uri);
    }
    let html = SCRIPT_RE.replace_all(&html, "").into_owned();
    if !plain.trim().is_empty() {
        return (tidy_text(&plain), html);
    }
    if !html.is_empty() {
        return (tidy_text(&html_to_text(&html)), html);
    }
    (tidy_text(&raw_body(raw)), String::new())
}

/// Everything after the header block, as text.
fn raw_body(raw: &[u8]) -> String {
    let body = if let Some(i) = find(raw, b"\r\n\r\n") {
        &raw[i + 4..]
    } else if let Some(i) = find(raw, b"\n\n") {
        &raw[i + 2..]
    } else {
        raw
    };
    String::from_utf8_lossy(body).into_owned()
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// Strips HTML down to its text, as the Go app did.
pub fn html_to_text(s: &str) -> String {
    let s = SCRIPT_RE.replace_all(s, " ");
    let s = STYLE_RE.replace_all(&s, " ");
    let s = HEAD_RE.replace_all(&s, " ");
    let s = BLOCK_RE.replace_all(&s, "\n");
    let s = TAG_RE.replace_all(&s, " ");
    html_escape::decode_html_entities(&s).into_owned()
}

pub(crate) fn tidy_text(s: &str) -> String {
    let s = s.replace("\r\n", "\n");
    let lines: Vec<String> = s
        .split('\n')
        .map(|l| SPACE_RE.replace_all(l, " ").trim_end_matches(' ').to_string())
        .collect();
    let s = lines.join("\n");
    BLANK_RE.replace_all(&s, "\n\n").trim().to_string()
}

/// Decodes RFC 2047 encoded words ("=?utf-8?q?...?=") in a header value.
pub(crate) fn decode_words(raw: &str) -> String {
    if !raw.contains("=?") {
        return raw.to_string();
    }
    let clean = raw.replace(['\r', '\n'], " ");
    let fake = format!("Subject: {clean}\r\n\r\n");
    MessageParser::default()
        .parse(fake.as_bytes())
        .and_then(|m| m.subject().map(str::to_string))
        .unwrap_or_else(|| raw.to_string())
}

/// Parses an RFC 5322 date.
pub(crate) fn parse_date(raw: &str) -> Option<jiff::Timestamp> {
    let clean = raw.replace(['\r', '\n'], " ");
    let fake = format!("Date: {clean}\r\n\r\n");
    let msg = MessageParser::default().parse(fake.as_bytes())?;
    let dt = msg.date()?;
    if !dt.is_valid() {
        return None;
    }
    jiff::Timestamp::from_second(dt.to_timestamp()).ok()
}

/// Decodes an RFC 2231 extended value ("utf-8''%E2%82%AC").
pub(crate) fn decode_rfc2231(v: &str) -> String {
    let mut parts = v.splitn(3, '\'');
    let (charset, _lang, text) = match (parts.next(), parts.next(), parts.next()) {
        (Some(c), Some(l), Some(t)) => (c, l, t),
        _ => ("utf-8", "", v),
    };
    let mut bytes = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(hex) = std::str::from_utf8(&b[i + 1..i + 3])
            && let Ok(x) = u8::from_str_radix(hex, 16)
        {
            bytes.push(x);
            i += 3;
            continue;
        }
        bytes.push(b[i]);
        i += 1;
    }
    if charset.eq_ignore_ascii_case("utf-8") || charset.eq_ignore_ascii_case("us-ascii") || charset.is_empty() {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        // Latin-1 and friends: map bytes to code points.
        bytes.iter().map(|&b| b as char).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_body_prefers_plain_text() {
        let raw = [
            "From: Alice <alice@example.com>",
            "Subject: Hi",
            "MIME-Version: 1.0",
            r#"Content-Type: multipart/alternative; boundary="x""#,
            "",
            "--x",
            "Content-Type: text/plain; charset=utf-8",
            "",
            "Hello world",
            "--x",
            "Content-Type: text/html; charset=utf-8",
            "",
            "<p>Hello <b>world</b></p>",
            "--x--",
            "",
        ]
        .join("\r\n");
        let (plain, html) = parse_body(raw.as_bytes());
        assert_eq!(plain, "Hello world");
        assert!(html.contains("<b>world</b>"));
    }

    #[test]
    fn parse_body_falls_back_to_html() {
        let raw = [
            "From: Alice <alice@example.com>",
            "MIME-Version: 1.0",
            "Content-Type: text/html; charset=utf-8",
            "",
            "<div>Hello&nbsp;<b>world</b></div><br><div>Second line</div>",
            "",
        ]
        .join("\r\n");
        let (plain, _) = parse_body(raw.as_bytes());
        assert!(plain.contains("Hello") && plain.contains("world") && plain.contains("Second line"), "{plain:?}");
        assert!(!plain.contains('<'), "{plain:?}");
    }

    #[test]
    fn parse_body_decodes_charsets_and_inline_images() {
        let raw = [
            "MIME-Version: 1.0",
            r#"Content-Type: multipart/related; boundary="r""#,
            "",
            "--r",
            "Content-Type: text/html; charset=iso-8859-1",
            "Content-Transfer-Encoding: quoted-printable",
            "",
            "<p>Gr=FC=DFe <img src=3D\"cid:logo@x\"></p><script>alert(1)</script>",
            "--r",
            "Content-Type: image/png",
            "Content-Transfer-Encoding: base64",
            "Content-ID: <logo@x>",
            "",
            "iVBORw0KGgo=",
            "--r",
            "Content-Type: application/pdf; name=\"a.pdf\"",
            "Content-Disposition: attachment; filename=\"a.pdf\"",
            "Content-Transfer-Encoding: base64",
            "",
            "JVBERi0=",
            "--r--",
            "",
        ]
        .join("\r\n");
        let (plain, html) = parse_body(raw.as_bytes());
        assert_eq!(plain, "Grüße");
        assert!(html.contains("data:image/png;base64,iVBORw0KGgo="), "{html}");
        assert!(!html.contains("<script"));
    }

    #[test]
    fn parse_body_without_mime() {
        let (plain, html) = parse_body(b"Subject: x\r\n\r\nline  one\t\r\n\r\n\r\n\r\nline two\r\n");
        assert_eq!(plain, "line one\n\nline two");
        assert_eq!(html, "");
    }

    #[test]
    fn decodes_headers() {
        assert_eq!(decode_words("=?utf-8?q?Gr=C3=BC=C3=9Fe?="), "Grüße");
        assert_eq!(decode_words("plain"), "plain");
        let t = parse_date("Tue, 2 Jan 2024 03:04:05 +0100").unwrap();
        assert_eq!(t.as_second(), 1704161045);
        assert!(parse_date("garbage").is_none());
        assert_eq!(decode_rfc2231("utf-8''%E2%82%AC.txt"), "€.txt");
    }
}
