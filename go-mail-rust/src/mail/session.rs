//! A logged-in IMAP session and the mail operations the app uses.

use std::collections::HashSet;

use anyhow::{Result, anyhow};
use base64::Engine;

use super::imap::{Arg, Conn, Done, Value, astring, decode_mailbox, encode_mailbox};
use super::parse::{decode_rfc2231, decode_words, parse_body, parse_date};
use super::{Account, Attachment, Body, Folder, Message, Uid, auth_hint, go_date, display_name, folder_kind, folder_rank, kind_label};

/// One logged-in IMAP connection. Methods take `&mut self`; the session is
/// `Send`, so it can live behind a mutex used from background threads.
pub struct Session {
    conn: Conn,
    acct: Account,
    trash: String,
}

fn mailbox(name: &str) -> Arg {
    astring(&encode_mailbox(name))
}

fn raw(s: impl Into<String>) -> Arg {
    Arg::Raw(s.into())
}

fn dial(a: &Account) -> Result<Conn> {
    let host = a.imap_host.trim();
    let mut port = a.imap_port.trim();
    if port.is_empty() {
        port = "993";
    }
    if port == "143" {
        return Conn::dial_starttls(host, port);
    }
    match Conn::dial_tls(host, port) {
        Ok(c) => Ok(c),
        // A server on a non-standard port may offer STARTTLS instead.
        Err(e) => Conn::dial_starttls(host, port).map_err(|_| e),
    }
}

impl Session {
    /// Connects, logs in and returns the session with its folders.
    pub fn open(a: &Account) -> Result<(Session, Vec<Folder>)> {
        let mut conn = dial(a).map_err(|e| anyhow!("cannot reach {}:{}: {e}", a.imap_host, a.imap_port))?;
        if let Err(e) = conn.command(vec![raw("LOGIN"), astring(&a.email), astring(&a.password)]) {
            let msg = e.to_string();
            return Err(anyhow!("login failed: {msg}{}", auth_hint(a, &msg)));
        }
        let mut s = Session { conn, acct: a.clone(), trash: String::new() };
        let folders = s.folders().map_err(|e| anyhow!("cannot list mailboxes: {e}"))?;
        Ok((s, folders))
    }

    /// The account the session logged in with.
    pub fn account(&self) -> &Account {
        &self.acct
    }

    /// Keeps the connection alive.
    pub fn noop(&mut self) -> Result<()> {
        self.conn.command(vec![raw("NOOP")]).map(|_| ())
    }

    /// Logs out; errors are ignored.
    pub fn close(mut self) {
        let _ = self.conn.command(vec![raw("LOGOUT")]);
    }

    fn list(&mut self) -> Result<Vec<(String, Vec<String>)>> {
        let done = self.conn.command(vec![raw("LIST"), raw("\"\""), raw("\"*\"")])?;
        Ok(done
            .data
            .iter()
            .filter(|d| d.first().and_then(Value::text).is_some_and(|w| w.eq_ignore_ascii_case("LIST")))
            .filter_map(|d| {
                let attrs = d.get(1)?.list().iter().filter_map(Value::text).collect();
                let name = decode_mailbox(&d.get(3)?.text()?);
                Some((name, attrs))
            })
            .collect())
    }

    /// Lists the mailboxes worth showing with their unread counts.
    pub fn folders(&mut self) -> Result<Vec<Folder>> {
        let list = self.list()?;
        let mut seen: HashSet<String> = HashSet::from(["INBOX".to_string()]);
        let mut seen_kind: HashSet<&str> = HashSet::from(["inbox"]);
        let mut out = vec![Folder { name: "INBOX".into(), label: "Inbox".into(), kind: "inbox".into(), unread: 0 }];
        for (name, attrs) in list {
            if has_attr(&attrs, "\\Noselect") || has_attr(&attrs, "\\NonExistent") || seen.contains(&name) {
                continue;
            }
            let mut kind = kind_from_attrs(&attrs);
            if kind.is_empty() {
                kind = folder_kind(&name);
            }
            if kind == "inbox" {
                continue;
            }
            seen.insert(name.clone());
            let mut label = name.clone();
            if !kind.is_empty() {
                if !seen_kind.contains(kind) {
                    label = kind_label(kind);
                }
                seen_kind.insert(kind);
            }
            let kind = if kind.is_empty() { "folder" } else { kind };
            out.push(Folder { name, label, kind: kind.into(), unread: 0 });
        }
        out.sort_by(|a, b| folder_rank(&a.kind).cmp(&folder_rank(&b.kind)).then_with(|| a.label.cmp(&b.label)));
        for f in &mut out {
            if f.kind == "trash" && self.trash.is_empty() {
                self.trash = f.name.clone();
            }
            if let Ok(done) = self.conn.command(vec![raw("STATUS"), mailbox(&f.name), raw("(UNSEEN)")]) {
                for d in &done.data {
                    let items = d.get(2).map(Value::list).unwrap_or(&[]);
                    for pair in items.chunks(2) {
                        if pair.len() == 2 && pair[0].text().is_some_and(|k| k.eq_ignore_ascii_case("UNSEEN")) {
                            f.unread = pair[1].number().unwrap_or(0) as i64;
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Selects a mailbox and returns its message count.
    fn select(&mut self, name: &str) -> Result<u32> {
        let done = self.conn.command(vec![raw("SELECT"), mailbox(name)])?;
        Ok(done
            .data
            .iter()
            .filter(|d| d.get(1).and_then(Value::text).is_some_and(|w| w.eq_ignore_ascii_case("EXISTS")))
            .filter_map(|d| d[0].number())
            .next_back()
            .unwrap_or(0) as u32)
    }

    /// The newest messages of a mailbox, newest first. `limit` is the page
    /// size (0 = all); `offset` skips that many newest messages.
    pub fn messages(&mut self, name: &str, limit: usize, offset: usize) -> Result<Vec<Message>> {
        let total = self.select(name)? as usize;
        if total == 0 || offset >= total {
            return Ok(Vec::new());
        }
        let limit = if limit == 0 { total } else { limit };
        let end = total - offset;
        let start = end.saturating_sub(limit) + 1;
        self.fetch_envelopes(name, false, &format!("{start}:{end}"))
    }

    fn fetch_envelopes(&mut self, name: &str, by_uid: bool, set: &str) -> Result<Vec<Message>> {
        let mut args = Vec::new();
        if by_uid {
            args.push(raw("UID"));
        }
        args.extend([raw("FETCH"), raw(set), raw("(UID FLAGS ENVELOPE INTERNALDATE BODYSTRUCTURE)")]);
        let done = self.conn.command(args)?;
        let mut msgs: Vec<Message> = fetches(&done)
            .filter(|f| f.envelope.is_some())
            .map(|f| f.into_message(name))
            .collect();
        msgs.reverse();
        Ok(msgs)
    }

    /// The messages of one mailbox matching `query` (server-side SEARCH
    /// TEXT), newest first.
    pub fn search(&mut self, name: &str, query: &str) -> Result<Vec<Message>> {
        self.search_mailbox(name, query, false)
    }

    /// Every flagged message across all mailboxes, newest first, narrowed
    /// by `query` like [`Session::search`].
    pub fn search_flagged(&mut self, query: &str) -> Result<Vec<Message>> {
        let list = self.list()?;
        let mut out: Vec<Message> = Vec::new();
        let mut seen = HashSet::new();
        for (name, attrs) in list {
            if name.is_empty() || has_attr(&attrs, "\\Noselect") || has_attr(&attrs, "\\NonExistent") {
                continue;
            }
            let Ok(msgs) = self.search_mailbox(&name, query, true) else { continue };
            for m in msgs {
                let key = if m.message_id.is_empty() {
                    format!("{}|{}", m.folder, m.uid)
                } else {
                    format!("id:{}", m.message_id)
                };
                if seen.insert(key) {
                    out.push(m);
                }
            }
        }
        out.sort_by_key(|m| std::cmp::Reverse(m.timestamp()));
        Ok(out)
    }

    fn search_mailbox(&mut self, name: &str, query: &str, flagged_only: bool) -> Result<Vec<Message>> {
        self.select(name)?;
        let mut args = vec![raw("UID"), raw("SEARCH")];
        let q = query.trim();
        if !q.is_ascii() {
            args.extend([raw("CHARSET"), raw("UTF-8")]);
        }
        if flagged_only {
            args.push(raw("FLAGGED"));
        }
        if !q.is_empty() {
            args.push(raw("TEXT"));
            args.push(astring(q));
        }
        if !flagged_only && q.is_empty() {
            args.push(raw("ALL"));
        }
        let done = self.conn.command(args)?;
        let uids: Vec<String> = done
            .data
            .iter()
            .filter(|d| d.first().and_then(Value::text).is_some_and(|w| w.eq_ignore_ascii_case("SEARCH")))
            .flat_map(|d| d[1..].iter().filter_map(Value::number))
            .map(|n| n.to_string())
            .collect();
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        self.fetch_envelopes(name, true, &uids.join(","))
    }

    /// Fetches and decodes one message (without marking it read).
    pub fn body(&mut self, name: &str, uid: Uid) -> Result<Body> {
        self.select(name)?;
        let done = self.conn.command(vec![
            raw("UID"),
            raw("FETCH"),
            raw(uid.to_string()),
            raw("(UID BODY.PEEK[] BODYSTRUCTURE)"),
        ])?;
        let f = fetches(&done)
            .find(|f| f.uid == uid && f.section.is_some())
            .ok_or_else(|| anyhow!("no body returned"))?;
        let (plain, html) = parse_body(f.section.as_deref().unwrap_or_default());
        let attachments = f.structure.as_ref().map(attachments_of).unwrap_or_default();
        Ok(Body { plain, html, attachments })
    }

    /// Fetches one attachment's decoded bytes.
    pub fn attachment(&mut self, name: &str, uid: Uid, att: &Attachment) -> Result<Vec<u8>> {
        self.select(name)?;
        let part: Vec<String> = att.part.iter().map(u32::to_string).collect();
        let done = self.conn.command(vec![
            raw("UID"),
            raw("FETCH"),
            raw(uid.to_string()),
            raw(format!("(BODY[{}])", part.join("."))),
        ])?;
        let data = fetches(&done)
            .find_map(|f| f.section)
            .ok_or_else(|| anyhow!("no attachment data"))?;
        decode_transfer(&att.encoding, &data)
    }

    fn store(&mut self, uid: Uid, add: bool, flag: &str) -> Result<()> {
        let op = if add { "+FLAGS.SILENT" } else { "-FLAGS.SILENT" };
        self.conn
            .command(vec![raw("UID"), raw("STORE"), raw(uid.to_string()), raw(op), raw(format!("({flag})"))])
            .map(|_| ())
    }

    pub fn set_flagged(&mut self, name: &str, uid: Uid, flagged: bool) -> Result<()> {
        self.select(name)?;
        self.store(uid, flagged, "\\Flagged")
    }

    pub fn set_seen(&mut self, name: &str, uid: Uid, seen: bool) -> Result<()> {
        self.select(name)?;
        self.store(uid, seen, "\\Seen")
    }

    fn expunge_uid(&mut self, uid: Uid) -> Result<()> {
        self.store(uid, true, "\\Deleted")?;
        self.conn.command(vec![raw("EXPUNGE")]).map(|_| ())
    }

    /// MOVE, or COPY + delete when the server has no MOVE. Returns the UID
    /// in `dest` when the server reports it.
    fn move_uid(&mut self, uid: Uid, dest: &str) -> Result<Uid> {
        if let Ok(done) = self.conn.command(vec![raw("UID"), raw("MOVE"), raw(uid.to_string()), mailbox(dest)]) {
            return Ok(copy_uid(&done).unwrap_or(uid));
        }
        let done = self.conn.command(vec![raw("UID"), raw("COPY"), raw(uid.to_string()), mailbox(dest)])?;
        let new_uid = copy_uid(&done).unwrap_or(uid);
        self.expunge_uid(uid)?;
        Ok(new_uid)
    }

    /// Moves a message to Trash and returns its UID there, or removes it
    /// for good (returning 0) when it is already in Trash or there is none.
    pub fn delete(&mut self, name: &str, uid: Uid) -> Result<Uid> {
        self.select(name)?;
        if !self.trash.is_empty() && !name.eq_ignore_ascii_case(&self.trash) {
            let trash = self.trash.clone();
            if let Ok(nu) = self.move_uid(uid, &trash) {
                return Ok(nu);
            }
        }
        self.expunge_uid(uid)?;
        Ok(0)
    }

    /// Moves a message to `dest` (archive, junk, any folder) and returns
    /// its UID there (or the original UID when the server reports none).
    pub fn move_message(&mut self, name: &str, uid: Uid, dest: &str) -> Result<Uid> {
        if dest.is_empty() || name.eq_ignore_ascii_case(dest) {
            return Ok(uid);
        }
        self.select(name)?;
        self.move_uid(uid, dest)
    }

    /// Appends a raw message to a mailbox (Sent, Drafts). No-op for "".
    pub fn append(&mut self, name: &str, raw_msg: &[u8]) -> Result<()> {
        if name.is_empty() {
            return Ok(());
        }
        self.conn
            .command(vec![raw("APPEND"), mailbox(name), Arg::Literal(raw_msg.to_vec())])
            .map(|_| ())
    }
}

fn has_attr(attrs: &[String], want: &str) -> bool {
    attrs.iter().any(|a| a.eq_ignore_ascii_case(want))
}

/// The folder kind from RFC 6154 special-use attributes.
fn kind_from_attrs(attrs: &[String]) -> &'static str {
    for a in attrs {
        match a.to_ascii_lowercase().as_str() {
            "\\sent" => return "sent",
            "\\drafts" => return "drafts",
            "\\trash" => return "trash",
            "\\junk" => return "junk",
            "\\flagged" => return "flagged",
            "\\archive" | "\\all" => return "archive",
            _ => {}
        }
    }
    ""
}

/// The first destination UID of a COPYUID response code.
fn copy_uid(done: &Done) -> Option<Uid> {
    done.codes.iter().find_map(|c| {
        let mut w = c.split_whitespace();
        if !w.next()?.eq_ignore_ascii_case("COPYUID") {
            return None;
        }
        let dst = w.nth(2)?;
        let first = dst.split([',', ':']).next()?;
        first.parse().ok().filter(|&n: &Uid| n != 0)
    })
}

fn decode_transfer(encoding: &str, data: &[u8]) -> Result<Vec<u8>> {
    match encoding.to_ascii_lowercase().as_str() {
        "base64" => {
            let clean: Vec<u8> = data.iter().copied().filter(|b| !b" \t\r\n".contains(b)).collect();
            Ok(base64::engine::general_purpose::STANDARD.decode(clean)?)
        }
        "quoted-printable" => Ok(decode_qp(data)),
        _ => Ok(data.to_vec()),
    }
}

fn decode_qp(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i] == b'=' {
            let rest = &data[i + 1..];
            if rest.starts_with(b"\r\n") {
                i += 3;
                continue;
            }
            if rest.starts_with(b"\n") {
                i += 2;
                continue;
            }
            if rest.len() >= 2
                && let Ok(h) = std::str::from_utf8(&rest[..2])
                && let Ok(b) = u8::from_str_radix(h, 16)
            {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(data[i]);
        i += 1;
    }
    out
}

/// One FETCH response.
#[derive(Default)]
struct Fetch {
    uid: Uid,
    flags: Vec<String>,
    envelope: Option<Vec<Value>>,
    internal_date: Option<jiff::Timestamp>,
    structure: Option<Value>,
    section: Option<Vec<u8>>,
}

fn fetches(done: &Done) -> impl Iterator<Item = Fetch> + '_ {
    done.data.iter().filter_map(|d| {
        if !d.get(1)?.text()?.eq_ignore_ascii_case("FETCH") {
            return None;
        }
        let items = d.get(2)?.list();
        let mut f = Fetch::default();
        for pair in items.chunks(2) {
            let [k, v] = pair else { continue };
            let key = k.text_or_empty().to_ascii_uppercase();
            match key.as_str() {
                "UID" => f.uid = v.number().unwrap_or(0) as Uid,
                "FLAGS" => f.flags = v.list().iter().filter_map(Value::text).collect(),
                "ENVELOPE" => f.envelope = Some(v.list().to_vec()),
                "INTERNALDATE" => f.internal_date = v.text().and_then(|s| parse_internal_date(&s)),
                "BODYSTRUCTURE" | "BODY" => f.structure = Some(v.clone()),
                k if k.starts_with("BODY[") => f.section = v.bytes().map(<[u8]>::to_vec),
                _ => {}
            }
        }
        Some(f)
    })
}

fn parse_internal_date(s: &str) -> Option<jiff::Timestamp> {
    jiff::fmt::strtime::parse("%d-%b-%Y %H:%M:%S %z", s.trim())
        .ok()?
        .to_timestamp()
        .ok()
}

/// The address "mailbox@host" of an envelope address, or "".
fn addr_of(a: &Value) -> (String, String) {
    let l = a.list();
    let name = l.first().and_then(Value::text).map(|n| decode_words(&n)).unwrap_or_default();
    let mbox = l.get(2).and_then(Value::text).unwrap_or_default();
    let host = l.get(3).and_then(Value::text).unwrap_or_default();
    let addr = if mbox.is_empty() || host.is_empty() { String::new() } else { format!("{mbox}@{host}") };
    (name.trim().to_string(), addr)
}

impl Fetch {
    fn into_message(self, folder: &str) -> Message {
        let mut m = Message {
            uid: self.uid,
            folder: folder.to_string(),
            read: has_attr(&self.flags, "\\Seen"),
            flagged: has_attr(&self.flags, "\\Flagged"),
            ..Default::default()
        };
        if let Some(env) = &self.envelope {
            let text = |i: usize| env.get(i).and_then(Value::text).unwrap_or_default();
            m.date = go_date(parse_date(&text(0)));
            m.subject = decode_words(&text(1)).trim().to_string();
            if let Some(from) = env.get(2).and_then(|v| v.list().first()) {
                (m.from_name, m.from_addr) = addr_of(from);
            }
            for (i, dst) in [(5, &mut m.to), (6, &mut m.cc)] {
                for a in env.get(i).map(Value::list).unwrap_or(&[]) {
                    let (_, addr) = addr_of(a);
                    if !addr.is_empty() {
                        dst.push(addr);
                    }
                }
            }
            m.message_id = text(9).trim().trim_start_matches('<').trim_end_matches('>').to_string();
        }
        if m.date.is_empty() {
            m.date = go_date(self.internal_date);
        }
        if m.from_name.is_empty() {
            m.from_name = display_name(&m.from_addr);
        }
        if m.subject.is_empty() {
            m.subject = "(no subject)".into();
        }
        if let Some(bs) = &self.structure {
            m.attachments = attachments_of(bs);
        }
        m
    }
}

/// Every part of a BODYSTRUCTURE that has a file name, with its section
/// path. A non-multipart message's single part is section 1.
fn attachments_of(bs: &Value) -> Vec<Attachment> {
    let mut out = Vec::new();
    if is_multipart(bs) {
        walk(bs, &mut Vec::new(), &mut out);
    } else {
        walk(bs, &mut vec![1], &mut out);
    }
    out
}

fn is_multipart(v: &Value) -> bool {
    v.list().first().is_some_and(Value::is_list)
}

fn walk(v: &Value, path: &mut Vec<u32>, out: &mut Vec<Attachment>) {
    let l = v.list();
    if is_multipart(v) {
        for (i, child) in l.iter().take_while(|c| c.is_list()).enumerate() {
            path.push(i as u32 + 1);
            walk(child, path, out);
            path.pop();
        }
        return;
    }
    let text = |i: usize| l.get(i).and_then(Value::text).unwrap_or_default();
    let (t, sub) = (text(0).to_ascii_lowercase(), text(1).to_ascii_lowercase());
    let params = l.get(2).map(params_of).unwrap_or_default();
    let ext = if t == "text" {
        8
    } else if t == "message" && sub == "rfc822" {
        10
    } else {
        7
    };
    // Disposition is the list after the MD5 field; some servers shift it,
    // so take the first (atom (params)) list among the extension fields.
    let disp_params = l
        .iter()
        .skip(ext)
        .find(|v| {
            let d = v.list();
            d.len() >= 2 && d[0].text().is_some() && (d[1].is_list() || d[1] == Value::Nil)
        })
        .and_then(|v| v.list().get(1))
        .map(params_of)
        .unwrap_or_default();
    let filename = param(&disp_params, "filename").or_else(|| param(&params, "name")).unwrap_or_default();
    if filename.is_empty() {
        return;
    }
    out.push(Attachment {
        part: path.clone(),
        name: filename,
        mime_type: format!("{t}/{sub}"),
        size: l.get(6).and_then(Value::number).unwrap_or(0) as u32,
        encoding: text(5),
    });
}

fn params_of(v: &Value) -> Vec<(String, String)> {
    v.list()
        .chunks(2)
        .filter_map(|p| Some((p.first()?.text()?.to_ascii_lowercase(), p.get(1)?.text()?)))
        .collect()
}

/// A parameter's value, from `key`, `key*` (RFC 2231) or `key*0...`
/// continuations, with encoded words decoded.
fn param(params: &[(String, String)], key: &str) -> Option<String> {
    if let Some((_, v)) = params.iter().find(|(k, _)| k == key) {
        return Some(decode_words(v)).filter(|s| !s.is_empty());
    }
    if let Some((_, v)) = params.iter().find(|(k, _)| *k == format!("{key}*")) {
        return Some(decode_rfc2231(v)).filter(|s| !s.is_empty());
    }
    let mut joined = String::new();
    let mut extended = false;
    for i in 0.. {
        if let Some((_, v)) = params.iter().find(|(k, _)| *k == format!("{key}*{i}")) {
            joined.push_str(v);
        } else if let Some((_, v)) = params.iter().find(|(k, _)| *k == format!("{key}*{i}*")) {
            extended = true;
            joined.push_str(v);
        } else {
            break;
        }
    }
    if joined.is_empty() {
        return None;
    }
    Some(if extended { decode_rfc2231(&joined) } else { decode_words(&joined) })
}

#[allow(dead_code)]
fn _assert_send() {
    fn is_send<T: Send>() {}
    is_send::<Session>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::imap::parse_values;

    fn done(lines: &[&[u8]]) -> Done {
        Done { data: lines.iter().map(|l| parse_values(l).unwrap()).collect(), codes: vec![] }
    }

    #[test]
    fn parses_envelope_and_structure() {
        let d = done(&[b"12 FETCH (UID 345 FLAGS (\\Seen) INTERNALDATE \"02-Jan-2024 03:04:05 +0100\" ENVELOPE (NIL \"=?utf-8?q?Gr=C3=BC=C3=9Fe?=\" ((\"=?iso-8859-1?q?J=FCrgen?=\" NIL \"j\" \"x.com\")) NIL NIL ((NIL NIL \"me\" \"y.com\") (NIL NIL \"grp\" NIL)) ((\"C\" NIL \"c\" \"z.com\")) NIL NIL \"<id@x>\") BODYSTRUCTURE ((\"text\" \"plain\" (\"charset\" \"utf-8\") NIL NIL \"7bit\" 5 1 NIL NIL NIL NIL)(\"application\" \"pdf\" (\"name\" \"a.pdf\") NIL NIL \"base64\" 1234 NIL (\"attachment\" (\"filename*\" \"utf-8''r%C3%A4.pdf\")) NIL NIL) \"mixed\" (\"boundary\" \"b\") NIL NIL NIL))\r\n"]);
        let f: Vec<_> = fetches(&d).collect();
        let m = f.into_iter().next().unwrap().into_message("INBOX");
        assert_eq!(m.uid, 345);
        assert!(m.read && !m.flagged);
        assert_eq!(m.subject, "Grüße");
        assert_eq!((m.from_name.as_str(), m.from_addr.as_str()), ("Jürgen", "j@x.com"));
        assert_eq!(m.to, ["me@y.com"]);
        assert_eq!(m.cc, ["c@z.com"]);
        assert_eq!(m.message_id, "id@x");
        assert_eq!(m.timestamp().unwrap().as_second(), 1704161045);
        assert_eq!(
            m.attachments,
            [Attachment { part: vec![2], name: "rä.pdf".into(), mime_type: "application/pdf".into(), size: 1234, encoding: "base64".into() }]
        );
    }

    #[test]
    fn defaults_for_missing_envelope_fields() {
        let d = done(&[b"1 FETCH (UID 2 FLAGS (\\Flagged) INTERNALDATE \" 7-Feb-2024 10:00:00 +0000\" ENVELOPE (NIL NIL ((NIL NIL \"john.smith\" \"x.com\")) NIL NIL NIL NIL NIL NIL NIL) BODYSTRUCTURE (\"image\" \"png\" (\"name\" \"p.png\") NIL NIL \"base64\" 10 NIL NIL NIL NIL))\r\n"]);
        let m = fetches(&d).next().unwrap().into_message("X");
        assert_eq!(m.subject, "(no subject)");
        assert_eq!(m.from_name, "John smith");
        assert!(m.flagged && !m.read);
        assert_eq!(m.timestamp().unwrap().as_second(), 1707300000);
        assert_eq!(m.attachments[0].part, [1]);
    }

    #[test]
    fn nested_parts_and_copyuid() {
        let bs = parse_values(b"(((\"text\" \"plain\" NIL NIL NIL \"7bit\" 1 1)(\"text\" \"html\" NIL NIL NIL \"7bit\" 1 1) \"alternative\")(\"image\" \"jpeg\" (\"name\" \"=?utf-8?b?w6kuanBn?=\") \"<c>\" NIL \"base64\" 9) \"related\")").unwrap();
        let a = attachments_of(&bs[0]);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].part, [2]);
        assert_eq!(a[0].name, "é.jpg");
        let d = Done { data: vec![], codes: vec!["COPYUID 99 5 17:18".into()] };
        assert_eq!(copy_uid(&d), Some(17));
        assert_eq!(copy_uid(&Done::default()), None);
    }

    #[test]
    fn special_use_and_transfer_decoding() {
        assert_eq!(kind_from_attrs(&["\\HasNoChildren".into(), "\\All".into()]), "archive");
        assert_eq!(kind_from_attrs(&["\\Sent".into()]), "sent");
        assert_eq!(decode_transfer("BASE64", b"aGVs\r\nbG8=").unwrap(), b"hello");
        assert_eq!(decode_transfer("quoted-printable", b"a=3Db=\r\nc").unwrap(), b"a=bc");
        assert_eq!(decode_transfer("7bit", b"x").unwrap(), b"x");
    }
}
