//! Building outgoing RFC 5322 messages, byte for byte as the Go app did.

use base64::Engine;

use super::signature::{compose_html, signature_image_parts};
use super::{Account, OutgoingAttachment};

/// The raw message to send (and keep in Sent).
pub fn build_message(
    a: &Account,
    to: &str,
    cc: &str,
    subject: &str,
    body: &str,
    attachments: &[OutgoingAttachment],
) -> Vec<u8> {
    build_plain_message(a, to, cc, subject, body, attachments)
}

fn headers(a: &Account, to: &str, cc: &str, subject: &str) -> String {
    let mut b = String::new();
    b.push_str(&format!("From: {}\r\n", format_address(&a.name, &a.email)));
    let to = to.trim();
    if !to.is_empty() {
        b.push_str(&format!("To: {to}\r\n"));
    }
    let cc = cc.trim();
    if !cc.is_empty() {
        b.push_str(&format!("Cc: {cc}\r\n"));
    }
    b.push_str(&format!("Subject: {}\r\n", q_encode(subject)));
    let now = jiff::ZonedDateTime::now();
    b.push_str(&format!("Date: {}\r\n", now.strftime("%a, %d %b %Y %H:%M:%S %z")));
    b.push_str(&format!("Message-ID: {}\r\n", message_id(&a.email)));
    b.push_str("MIME-Version: 1.0\r\n");
    b
}

/// A message from an editor's rendered body, whose `html` may refer to
/// inline images as `cid:signature-image-N`.
#[allow(clippy::too_many_arguments)]
pub fn build_rich_message(
    a: &Account,
    to: &str,
    cc: &str,
    subject: &str,
    plain: &str,
    html: &str,
    inline: &[Vec<u8>],
    inline_types: &[String],
    attachments: &[OutgoingAttachment],
) -> Vec<u8> {
    let mut b = headers(a, to, cc, subject);
    let text = plain.replace('\n', "\r\n");
    write_body(&mut b, &text, html, inline, inline_types, attachments);
    b.into_bytes()
}

/// A message from a plain body; the account's rich signature, if any,
/// makes it multipart with an HTML alternative.
pub fn build_plain_message(
    a: &Account,
    to: &str,
    cc: &str,
    subject: &str,
    body: &str,
    attachments: &[OutgoingAttachment],
) -> Vec<u8> {
    let (img_data, img_types) = signature_image_parts(a);
    let mut b = headers(a, to, cc, subject);
    let text = body.replace('\n', "\r\n");
    let (html, rich_sig) = compose_html(a, body);
    if img_data.is_empty() && !rich_sig && attachments.is_empty() {
        b.push_str("Content-Type: text/plain; charset=UTF-8\r\n");
        b.push_str("Content-Transfer-Encoding: 8bit\r\n");
        b.push_str("\r\n");
        b.push_str(&text);
        return b.into_bytes();
    }
    write_body(&mut b, &text, &html, &img_data, &img_types, attachments);
    b.into_bytes()
}

fn write_body(
    b: &mut String,
    text: &str,
    html: &str,
    inline: &[Vec<u8>],
    inline_types: &[String],
    attachments: &[OutgoingAttachment],
) {
    if !attachments.is_empty() {
        let top = new_boundary();
        b.push_str(&format!("Content-Type: multipart/mixed; boundary=\"{top}\"\r\n\r\n"));
        b.push_str(&format!("--{top}\r\n"));
        if inline.is_empty() {
            write_alternative(b, text, html);
        } else {
            write_related(b, text, html, inline, inline_types);
        }
        for att in attachments {
            write_file_attachment(b, &top, att);
        }
        b.push_str(&format!("--{top}--\r\n"));
    } else if !inline.is_empty() {
        write_related(b, text, html, inline, inline_types);
    } else {
        write_alternative(b, text, html);
    }
}

fn write_text_parts(b: &mut String, alt: &str, plain: &str, html: &str) {
    b.push_str(&format!("--{alt}\r\n"));
    b.push_str("Content-Type: text/plain; charset=UTF-8\r\n");
    b.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
    b.push_str(plain);
    b.push_str("\r\n");
    b.push_str(&format!("--{alt}\r\n"));
    b.push_str("Content-Type: text/html; charset=UTF-8\r\n");
    b.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
    b.push_str(html);
    b.push_str("\r\n");
    b.push_str(&format!("--{alt}--\r\n"));
}

fn write_alternative(b: &mut String, plain: &str, html: &str) {
    let alt = new_boundary();
    b.push_str(&format!("Content-Type: multipart/alternative; boundary=\"{alt}\"\r\n\r\n"));
    write_text_parts(b, &alt, plain, html);
}

fn write_related(b: &mut String, plain: &str, html: &str, data: &[Vec<u8>], types: &[String]) {
    let rel = new_boundary();
    b.push_str(&format!("Content-Type: multipart/related; boundary=\"{rel}\"\r\n\r\n"));
    let alt = new_boundary();
    b.push_str(&format!("--{rel}\r\n"));
    b.push_str(&format!("Content-Type: multipart/alternative; boundary=\"{alt}\"\r\n\r\n"));
    write_text_parts(b, &alt, plain, html);
    for (i, d) in data.iter().enumerate() {
        let ct = types.get(i).map(String::as_str).unwrap_or("application/octet-stream");
        b.push_str(&format!("--{rel}\r\n"));
        b.push_str(&format!("Content-Type: {ct}; name=\"signature-image-{i}\"\r\n"));
        b.push_str("Content-Transfer-Encoding: base64\r\n");
        b.push_str(&format!("Content-ID: <signature-image-{i}>\r\n"));
        b.push_str(&format!("Content-Location: signature-image-{i}\r\n"));
        b.push_str(&format!("Content-Disposition: inline; filename=\"signature-image-{i}\"\r\n\r\n"));
        write_base64(b, d);
        b.push_str("\r\n");
    }
    b.push_str(&format!("--{rel}--\r\n"));
}

fn write_file_attachment(b: &mut String, boundary: &str, att: &OutgoingAttachment) {
    let mut ct = att.mime_type.trim().to_string();
    if ct.is_empty() {
        ct = "application/octet-stream".into();
    }
    let ct = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    b.push_str(&format!("--{boundary}\r\n"));
    b.push_str(&format!("Content-Type: {}\r\n", format_media_type(&ct, "name", &att.name)));
    b.push_str(&format!(
        "Content-Disposition: {}\r\n",
        format_media_type("attachment", "filename", &att.name)
    ));
    b.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
    write_base64(b, &att.data);
    b.push_str("\r\n");
}

fn is_tspecial(c: u8) -> bool {
    b"()<>@,;:\\\"/[]?=".contains(&c)
}

fn is_token_char(c: u8) -> bool {
    c > 0x20 && c < 0x7f && !is_tspecial(c)
}

/// Go's mime.FormatMediaType with one parameter.
fn format_media_type(t: &str, key: &str, value: &str) -> String {
    let mut s = format!("{t}; ");
    if value.bytes().any(|c| c >= 0x80 || (c < 0x20 && c != b'\t') || c == 0x7f) {
        s.push_str(&format!("{key}*=utf-8''"));
        for c in value.bytes() {
            if is_token_char(c) && c != b'*' && c != b'\'' && c != b'%' {
                s.push(c as char);
            } else {
                s.push_str(&format!("%{c:02X}"));
            }
        }
    } else if !value.is_empty() && value.bytes().all(is_token_char) {
        s.push_str(&format!("{key}={value}"));
    } else {
        s.push_str(&format!("{key}=\""));
        for c in value.chars() {
            if c == '"' || c == '\\' {
                s.push('\\');
            }
            s.push(c);
        }
        s.push('"');
    }
    s
}

/// Go's mail.Address.String.
pub(crate) fn format_address(name: &str, addr: &str) -> String {
    let a = format!("<{addr}>");
    if name.is_empty() {
        return a;
    }
    if name.chars().all(|c| c == ' ' || c == '\t' || ('!'..='~').contains(&c)) {
        let mut q = String::from("\"");
        for c in name.chars() {
            if c == '"' || c == '\\' {
                q.push('\\');
            }
            q.push(c);
        }
        q.push('"');
        return format!("{q} {a}");
    }
    if name.contains(|c: char| "\"#$%&'(),.:;<>@[]^`{|}~".contains(c)) {
        return format!("{} {a}", b_encode(name));
    }
    format!("{} {a}", q_encode(name))
}

fn needs_encoding(s: &str) -> bool {
    s.bytes().any(|b| (b < b' ' || b > b'~') && b != b'\t')
}

/// Splits `s` into chunks whose encoded length stays within `max`,
/// never inside a character.
fn split_words(s: &str, max: usize, enc_len: impl Fn(&str) -> usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut end = 0;
    for (i, c) in s.char_indices() {
        let next = i + c.len_utf8();
        if end > start && enc_len(&s[start..next]) > max {
            out.push(&s[start..end]);
            start = end;
        }
        end = next;
    }
    if end > start {
        out.push(&s[start..end]);
    }
    out
}

/// Go's mime.QEncoding.Encode("utf-8", s).
pub(crate) fn q_encode(s: &str) -> String {
    if !needs_encoding(s) {
        return s.to_string();
    }
    let keep = |b: u8| b > b' ' && b <= b'~' && b != b'=' && b != b'?' && b != b'_';
    let enc_len = |w: &str| w.bytes().map(|b| if keep(b) || b == b' ' { 1 } else { 3 }).sum();
    split_words(s, 75 - "=?utf-8?q??=".len(), enc_len)
        .into_iter()
        .map(|w| {
            let mut e = String::from("=?utf-8?q?");
            for b in w.bytes() {
                if b == b' ' {
                    e.push('_');
                } else if keep(b) {
                    e.push(b as char);
                } else {
                    e.push_str(&format!("={b:02X}"));
                }
            }
            e + "?="
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Go's mime.BEncoding.Encode("utf-8", s).
fn b_encode(s: &str) -> String {
    if !needs_encoding(s) {
        return s.to_string();
    }
    let enc_len = |w: &str| w.len().div_ceil(3) * 4;
    split_words(s, 75 - "=?utf-8?b??=".len(), enc_len)
        .into_iter()
        .map(|w| format!("=?utf-8?b?{}?=", base64::engine::general_purpose::STANDARD.encode(w)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn random_hex(n: usize) -> String {
    let mut out = String::new();
    while out.len() < n * 2 {
        out.push_str(&uuid::Uuid::new_v4().simple().to_string());
    }
    out.truncate(n * 2);
    out
}

fn new_boundary() -> String {
    format!("oxide-mail-{}", random_hex(16))
}

/// Base64 wrapped at 76 columns.
fn write_base64(b: &mut String, data: &[u8]) {
    let enc = base64::engine::general_purpose::STANDARD.encode(data);
    let mut rest = enc.as_str();
    while rest.len() > 76 {
        b.push_str(&rest[..76]);
        b.push_str("\r\n");
        rest = &rest[76..];
    }
    b.push_str(rest);
}

fn message_id(email: &str) -> String {
    let domain = email.rfind('@').map(|i| &email[i + 1..]).unwrap_or(email);
    let nanos = jiff::Timestamp::now().as_nanosecond();
    format!("<{nanos}.{}@{domain}>", random_hex(8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::parse_body;

    fn acct() -> Account {
        Account { name: "Alex Doe".into(), email: "alex@example.com".into(), ..Default::default() }
    }

    #[test]
    fn test_build_message() {
        let raw = String::from_utf8(build_plain_message(&acct(), "bob@example.com", "", "Grüße", "line one\nline two", &[])).unwrap();
        for want in [
            "From: \"Alex Doe\" <alex@example.com>",
            "To: bob@example.com",
            "MIME-Version: 1.0",
            "Content-Type: text/plain; charset=UTF-8",
            "line one\r\nline two",
        ] {
            assert!(raw.contains(want), "message lacks {want:?}:\n{raw}");
        }
        assert!(raw.contains("Subject: =?utf-8?"), "subject not encoded: {raw}");
        assert!(raw.contains("Subject: =?utf-8?q?Gr=C3=BC=C3=9Fe?=\r\n"), "{raw}");
    }

    #[test]
    fn test_build_message_cc() {
        let raw = String::from_utf8(build_plain_message(&acct(), "bob@example.com", "carol@example.com", "subj", "hello", &[])).unwrap();
        for want in ["To: bob@example.com", "Cc: carol@example.com", "Subject: subj\r\n"] {
            assert!(raw.contains(want), "message lacks {want:?}:\n{raw}");
        }
        let plain = String::from_utf8(build_plain_message(&acct(), "bob@example.com", "", "subj", "hello", &[])).unwrap();
        assert!(!plain.contains("Cc:"), "empty cc should not add a header:\n{plain}");
    }

    #[test]
    fn attachments_and_rich_messages_round_trip() {
        let att = OutgoingAttachment { name: "räport.pdf".into(), mime_type: "application/PDF".into(), data: vec![1; 100] };
        let raw = build_message(&acct(), "b@x", "", "s", "hello\nthere", std::slice::from_ref(&att));
        let s = String::from_utf8(raw.clone()).unwrap();
        assert!(s.contains("Content-Type: multipart/mixed; boundary=\"oxide-mail-"));
        assert!(s.contains("Content-Type: application/pdf; name*=utf-8''r%C3%A4port.pdf"), "{s}");
        assert!(s.contains("Content-Disposition: attachment; filename*=utf-8''r%C3%A4port.pdf"));
        assert!(s.lines().all(|l| l.len() <= 998));
        assert_eq!(parse_body(&raw).0, "hello\nthere");

        let raw = build_rich_message(&acct(), "b@x", "", "s", "hi", "<p>hi<img src=\"cid:signature-image-0\"></p>", &[vec![0x89, b'P']], &["image/png".into()], &[]);
        let s = String::from_utf8(raw.clone()).unwrap();
        assert!(s.contains("Content-Type: multipart/related; boundary="));
        assert!(s.contains("Content-ID: <signature-image-0>"));
        let (plain, html) = parse_body(&raw);
        assert_eq!(plain, "hi");
        assert!(html.contains("data:image/png;base64,"), "{html}");
    }

    #[test]
    fn header_encodings() {
        assert_eq!(format_address("", "a@x"), "<a@x>");
        assert_eq!(format_address("A \"B\"", "a@x"), "\"A \\\"B\\\"\" <a@x>");
        assert_eq!(format_address("Jürgen", "a@x"), "=?utf-8?q?J=C3=BCrgen?= <a@x>");
        assert_eq!(format_address("Doe, Jürgen", "a@x"), "=?utf-8?b?RG9lLCBKw7xyZ2Vu?= <a@x>");
        let long = q_encode(&"é".repeat(40));
        assert!(long.split(' ').all(|w| w.len() <= 75 && w.starts_with("=?utf-8?q?")), "{long}");
        assert_eq!(format_media_type("text/plain", "name", "a b.txt"), "text/plain; name=\"a b.txt\"");
        assert_eq!(format_media_type("attachment", "filename", "a.txt"), "attachment; filename=a.txt");
    }
}
