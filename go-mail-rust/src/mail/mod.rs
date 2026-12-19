//! The mail engine: IMAP sessions, SMTP delivery, MIME building and
//! parsing, signatures and password protection. It knows nothing about the
//! UI. Everything is blocking; call it from background threads. A
//! [`Session`] is `Send` but not `Sync`: keep it behind a mutex (the app
//! serialises access, as the Go app did).

mod compose;
mod imap;
mod parse;
mod secret;
mod session;
mod signature;
mod smtp;

// The public API; the app may not use every item yet.
#[allow(unused_imports)]
pub use compose::{build_message, build_plain_message, build_rich_message};
#[allow(unused_imports)]
pub use parse::{html_to_text, parse_body};
#[allow(unused_imports)]
pub use secret::{decrypt_secret, encrypt_secret};
#[allow(unused_imports)]
pub use session::Session;
#[allow(unused_imports)]
pub use signature::{
    compose_html, decode_signature_image, inline_image_count, legacy_signature_images,
    renumber_signature_attachments, rich_signature_html, signature_html, signature_image_parts,
    text_to_html, RichAttachment, RichAttributes, RichParagraph, RichRun, RichText,
    RichParagraphStyle,
};
#[allow(unused_imports)]
pub use smtp::send;

use jiff::Timestamp;
use serde::{Deserialize, Deserializer, Serialize};

/// The persisted types live in `crate::core`; the engine uses them as is.
#[allow(unused_imports)]
pub use crate::core::{Account, Attachment, Message, SignatureImage, ThemeSettings};

/// An IMAP UID.
pub type Uid = u32;

/// A mailbox shown in the sidebar. `kind` is one of inbox, sent, drafts,
/// junk, flagged, archive, trash or folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Label")]
    pub label: String,
    #[serde(rename = "Kind")]
    pub kind: String,
    #[serde(rename = "Unread")]
    pub unread: i64,
}

/// A file to include when sending a message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutgoingAttachment {
    pub name: String,
    pub mime_type: String,
    pub data: Vec<u8>,
}

/// A decoded message body.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Body {
    /// Plain text, for quoting and the plain reader.
    pub plain: String,
    /// HTML (scripts removed, `cid:` images inlined as data URIs), or "".
    pub html: String,
    pub attachments: Vec<Attachment>,
}

/// A mail provider preset for the setup screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Provider {
    pub name: &'static str,
    pub imap_host: &'static str,
    pub imap_port: &'static str,
    pub smtp_host: &'static str,
    pub smtp_port: &'static str,
}

pub const PROVIDERS: &[Provider] = &[
    Provider { name: "Gmail", imap_host: "imap.gmail.com", imap_port: "993", smtp_host: "smtp.gmail.com", smtp_port: "587" },
    Provider { name: "Outlook", imap_host: "outlook.office365.com", imap_port: "993", smtp_host: "smtp.office365.com", smtp_port: "587" },
    Provider { name: "iCloud", imap_host: "imap.mail.me.com", imap_port: "993", smtp_host: "smtp.mail.me.com", smtp_port: "587" },
    Provider { name: "Yahoo", imap_host: "imap.mail.yahoo.com", imap_port: "993", smtp_host: "smtp.mail.yahoo.com", smtp_port: "465" },
    Provider { name: "Fastmail", imap_host: "imap.fastmail.com", imap_port: "993", smtp_host: "smtp.fastmail.com", smtp_port: "465" },
];

/// Maps a mailbox name to one of the standard folder kinds, or "".
pub fn folder_kind(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    let leaf = match lower.rfind(['/', '.']) {
        Some(i) => &lower[i + 1..],
        None => lower.as_str(),
    };
    if lower == "inbox" {
        return "inbox";
    }
    match leaf {
        "sent" | "sent mail" | "sent items" | "sent messages" | "sent e-mail" => "sent",
        "drafts" | "draft" | "draft messages" => "drafts",
        "trash" | "deleted items" | "deleted messages" | "bin" => "trash",
        "junk" | "spam" | "junk e-mail" | "junk email" | "bulk mail" => "junk",
        "starred" | "flagged" | "starred messages" => "flagged",
        "archive" | "archives" | "all mail" => "archive",
        _ => "",
    }
}

/// Sidebar order of a folder kind.
pub fn folder_rank(kind: &str) -> i32 {
    match kind {
        "inbox" => 0,
        "sent" => 1,
        "drafts" => 2,
        "junk" => 3,
        "flagged" => 4,
        "archive" => 5,
        "trash" => 6,
        _ => 100,
    }
}

/// The sidebar label of a standard folder kind.
pub fn kind_label(kind: &str) -> String {
    match kind {
        "inbox" => "Inbox",
        "sent" => "Sent",
        "drafts" => "Drafts",
        "junk" => "Junk",
        "flagged" => "Flagged",
        "trash" => "Trash",
        "archive" => "Archive",
        other => other,
    }
    .to_string()
}

/// A sender's name from an address when the envelope has none.
pub fn display_name(addr: &str) -> String {
    if addr.is_empty() {
        return "Unknown sender".into();
    }
    let name = match addr.find('@') {
        Some(i) if i > 0 => &addr[..i],
        _ => addr,
    };
    let name = name.replace(['.', '_'], " ");
    let mut chars = name.chars();
    match chars.next() {
        None => addr.to_string(),
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

/// Explains the usual fix when a provider rejects the password.
pub fn auth_hint(a: &Account, err: &str) -> &'static str {
    let msg = err.to_lowercase();
    if !msg.contains("auth") && !msg.contains("credential") && !msg.contains("password") {
        return "";
    }
    let host = a.imap_host.to_lowercase();
    if host.contains("gmail") || host.contains("google") {
        " — Gmail needs an App Password, not your normal password. Turn on 2-Step Verification, create one at https://myaccount.google.com/apppasswords, then paste the 16-character password here (no spaces). Also enable IMAP in Gmail: Settings → Forwarding and POP/IMAP → Enable IMAP."
    } else if host.contains("icloud") || host.contains("me.com") || host.contains("mac.com") {
        " — iCloud needs an App Password from https://account.apple.com (Sign-In and Security → App-Specific Passwords)."
    } else if host.contains("yahoo") {
        " — Yahoo needs an App Password from https://login.yahoo.com/account/security (Generate app password)."
    } else {
        ""
    }
}

/// Formats a date as the Go app's quote headers do ("Mon, 2 Jan 2006 at
/// 15:04"), in local time.
pub fn quote_date(date: Option<Timestamp>) -> String {
    let t = date.unwrap_or(Timestamp::UNIX_EPOCH);
    t.to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%a, %-d %b %Y at %H:%M")
        .to_string()
}

/// "Re: subject" unless it already starts with "re:".
pub fn reply_subject(subject: &str) -> String {
    if subject.to_lowercase().starts_with("re:") {
        subject.to_string()
    } else {
        format!("Re: {subject}")
    }
}

/// "Fwd: subject" unless it already starts with "fwd:".
pub fn forward_subject(subject: &str) -> String {
    if subject.to_lowercase().starts_with("fwd:") {
        subject.to_string()
    } else {
        format!("Fwd: {subject}")
    }
}

/// The quoted original appended to a reply; `body` is the plain text.
pub fn reply_quote(m: &Message, body: &str) -> String {
    format!("\n\nOn {}, {} wrote:\n{}", quote_date(m.timestamp()), m.from_name, body)
}

/// The quoted original appended to a forward; `body` is the plain text.
pub fn forward_quote(m: &Message, body: &str) -> String {
    format!(
        "\n\n---------- Forwarded message ----------\nFrom: {} <{}>\nDate: {}\nSubject: {}\n\n{}",
        m.from_name,
        m.from_addr,
        quote_date(m.timestamp()),
        m.subject,
        body
    )
}

/// Reply-all recipients: sender, To and Cc, deduplicated, without `own`.
pub fn reply_all_recipients(m: &Message, own: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in std::iter::once(&m.from_addr).chain(&m.to).chain(&m.cc) {
        if r.is_empty() || r == own || out.contains(r) {
            continue;
        }
        out.push(r.clone());
    }
    out
}

/// Reads a JSON `null` (Go's nil slice) as the default value.
fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// A time as Go writes it into JSON (RFC 3339 in local time).
pub fn go_date(t: Option<Timestamp>) -> String {
    t.map(|t| crate::core::format_go_time(&t.to_zoned_datetime(jiff::tz::TimeZone::system()))).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_folder_kind() {
        let cases = [
            ("INBOX", "inbox"),
            ("[Gmail]/Sent Mail", "sent"),
            ("[Gmail]/All Mail", "archive"),
            ("[Gmail]/Trash", "trash"),
            ("[Gmail]/Spam", "junk"),
            ("[Gmail]/Drafts", "drafts"),
            ("Sent Items", "sent"),
            ("Deleted Items", "trash"),
            ("Junk Email", "junk"),
            ("Sent Messages", "sent"),
            ("Archive", "archive"),
            ("Projects", ""),
            ("INBOX.Archive", "archive"),
            ("Something/Trash Bin", ""),
        ];
        for (name, want) in cases {
            assert_eq!(folder_kind(name), want, "folder_kind({name:?})");
        }
    }

    #[test]
    fn test_display_name() {
        assert_eq!(display_name(""), "Unknown sender");
        assert_eq!(display_name("john.doe@x.com"), "John doe");
        assert_eq!(display_name("a_b@x"), "A b");
    }

    #[test]
    fn test_reply_helpers() {
        assert_eq!(reply_subject("Hi"), "Re: Hi");
        assert_eq!(reply_subject("RE: Hi"), "RE: Hi");
        assert_eq!(forward_subject("Fwd: x"), "Fwd: x");
        let m = Message {
            from_addr: "a@x".into(),
            to: vec!["me@x".into(), "b@x".into()],
            cc: vec!["a@x".into(), "c@x".into()],
            ..Default::default()
        };
        assert_eq!(reply_all_recipients(&m, "me@x"), ["a@x", "b@x", "c@x"]);
        assert!(forward_quote(&m, "body").contains("From:  <a@x>\nDate: "));
    }

    #[test]
    fn test_auth_hint() {
        let a = Account { imap_host: "imap.gmail.com".into(), ..Default::default() };
        assert!(auth_hint(&a, "NO [AUTHENTICATIONFAILED] Invalid").contains("App Password"));
        assert_eq!(auth_hint(&a, "connection reset"), "");
    }

    #[test]
    fn test_json_compat() {
        let go = r#"{"name":"A","email":"a@x","imap_host":"h","imap_port":"993","smtp_host":"s","smtp_port":"587","password":"dpapi:xx","theme":{"theme":"dark","accent":"","compact":false,"fontSize":14,"radius":6},"folderOrder":["INBOX"],"signatureCanvas":[{"data":"abc","x":1.5}]}"#;
        let a: Account = serde_json::from_str(go).unwrap();
        assert_eq!(a.theme.font_size, 14.0);
        assert_eq!(a.folder_order, ["INBOX"]);
        assert_eq!(a.signature_canvas[0].x, 1.5);
        let back = serde_json::to_string(&a).unwrap();
        assert!(back.contains(r#""imap_host":"h""#) && !back.contains("signatureRich"));

        let m: Message = serde_json::from_str(
            r#"{"UID":7,"Folder":"INBOX","To":null,"Cc":null,"Date":"2024-01-02T03:04:05+01:00","Read":true}"#,
        )
        .unwrap();
        assert_eq!(m.uid, 7);
        assert!(m.to.is_empty() && m.read);
        assert_eq!(m.timestamp().unwrap().as_second(), 1704161045);
        let zero: Message = serde_json::from_str(r#"{"Date":"0001-01-01T00:00:00Z"}"#).unwrap();
        assert!(zero.timestamp().is_none());
    }
}
