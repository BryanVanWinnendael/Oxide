//! The pure parts of Oxide Mail's message cache (ported from app.go's updateCachedMessage,
//! removeCachedMessage, addCachedMessage and messageCacheKey), plus the
//! on-disk half of cacheUpdateMessageAt / cacheRemoveMessageAt /
//! cacheAddMessageAt. The in-memory folder views live with the app state.

use super::model::{CacheFile, Message};

/// Virtual folders that are not real mailboxes.
pub const SHARED: &str = "SHARED";
pub const FLAGGED: &str = "FLAGGED";

fn virtual_or_empty(f: &str) -> bool {
    f.is_empty() || f == SHARED || f == FLAGGED
}

/// The account and physical folder a listed message came from. Shared-view
/// rows carry the account address in `folder`; flagged rows carry the folder
/// they were found in.
pub fn message_cache_key(acct_email: &str, current_folder: &str, m: &Message) -> (String, String) {
    let mut email = acct_email.to_string();
    let mut folder = m.folder.clone();
    if m.folder.contains('@') {
        email = m.folder.clone();
        folder = "INBOX".into();
    }
    if virtual_or_empty(&folder) {
        folder = current_folder.to_string();
    }
    if virtual_or_empty(&folder) {
        folder = "INBOX".into();
    }
    (email, folder)
}

/// Applies `f` to the first message with this UID in `folder` (or with no
/// folder). Reports whether one was found.
pub fn update_cached_message(msgs: &mut [Message], uid: u32, folder: &str, f: impl FnOnce(&mut Message)) -> bool {
    match msgs.iter_mut().find(|m| m.uid == uid && (m.folder == folder || m.folder.is_empty())) {
        Some(m) => {
            f(m);
            true
        }
        None => false,
    }
}

/// Drops every message with this UID in `folder` (or with no folder).
pub fn remove_cached_message(msgs: &mut Vec<Message>, uid: u32, folder: &str) {
    msgs.retain(|m| !(m.uid == uid && (m.folder == folder || m.folder.is_empty())));
}

/// Puts `m` first and drops older copies of it.
pub fn add_cached_message(msgs: &mut Vec<Message>, m: Message) {
    msgs.retain(|x| !(x.uid == m.uid && x.folder == m.folder));
    msgs.insert(0, m);
}

impl CacheFile {
    pub fn folder(&self, email: &str, folder: &str) -> Option<&Vec<Message>> {
        self.accounts.get(email)?.get(folder)
    }

    pub fn update_at(&mut self, email: &str, folder: &str, uid: u32, f: impl FnOnce(&mut Message)) -> bool {
        if email.is_empty() || folder.is_empty() {
            return false;
        }
        match self.accounts.get_mut(email).and_then(|a| a.get_mut(folder)) {
            Some(msgs) => update_cached_message(msgs, uid, folder, f),
            None => false,
        }
    }

    pub fn remove_at(&mut self, email: &str, folder: &str, uid: u32) {
        if email.is_empty() || folder.is_empty() {
            return;
        }
        if let Some(acc) = self.accounts.get_mut(email) {
            let msgs = acc.entry(folder.to_string()).or_default();
            remove_cached_message(msgs, uid, folder);
        }
    }

    /// Adds `m` to the destination folder, with its folder set to it.
    pub fn add_at(&mut self, email: &str, folder: &str, mut m: Message) {
        if email.is_empty() || folder.is_empty() {
            return;
        }
        m.folder = folder.to_string();
        let msgs = self.accounts.entry(email.to_string()).or_default().entry(folder.to_string()).or_default();
        add_cached_message(msgs, m);
    }

    /// Forgets everything cached for an account (logout and delete).
    pub fn remove_account(&mut self, email: &str) {
        self.accounts.remove(email);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::Message;

    fn msg(uid: u32, folder: &str) -> Message {
        Message { uid, folder: folder.into(), ..Default::default() }
    }

    #[test]
    fn message_cache_key_cases() {
        let me = "me@example.com";
        assert_eq!(message_cache_key(me, "INBOX", &msg(1, "INBOX")), (me.into(), "INBOX".into()));
        assert_eq!(message_cache_key(me, "INBOX", &msg(1, "Archive")), (me.into(), "Archive".into()));
        assert_eq!(
            message_cache_key(me, "SHARED", &msg(1, "other@example.com")),
            ("other@example.com".into(), "INBOX".into())
        );
        assert_eq!(message_cache_key(me, "FLAGGED", &msg(1, "")), (me.into(), "INBOX".into()));
    }

    #[test]
    fn move_and_flag_on_disk() {
        let me = "me@example.com";
        let mut c = CacheFile::default();
        c.add_at(me, "INBOX", Message { subject: "Hello".into(), flagged: true, ..msg(42, "INBOX") });
        c.add_at(me, "Archive", msg(7, "Archive"));
        let src = msg(42, "INBOX");
        c.remove_at(me, "INBOX", src.uid);
        c.add_at(me, "Archive", src);
        assert!(c.folder(me, "INBOX").unwrap().is_empty());
        let arch = c.folder(me, "Archive").unwrap();
        assert_eq!(arch.len(), 2);
        assert_eq!((arch[0].uid, arch[0].folder.as_str()), (42, "Archive"));

        c.add_at(me, "INBOX", Message { flagged: true, ..msg(42, "INBOX") });
        assert!(c.update_at(me, "INBOX", 42, |m| m.flagged = false));
        assert!(!c.folder(me, "INBOX").unwrap()[0].flagged);
        assert!(!c.update_at(me, "Nope", 42, |m| m.flagged = true));
    }

    #[test]
    fn shared_move_only_touches_its_account() {
        let mut c = CacheFile::default();
        c.add_at("other@example.com", "INBOX", msg(42, "INBOX"));
        c.add_at("me@example.com", "INBOX", msg(42, "INBOX"));
        c.remove_at("other@example.com", "INBOX", 42);
        assert!(c.folder("other@example.com", "INBOX").unwrap().is_empty());
        assert_eq!(c.folder("me@example.com", "INBOX").unwrap().len(), 1);
    }

    #[test]
    fn add_replaces_older_copy() {
        let mut v = vec![msg(1, "INBOX"), msg(2, "INBOX")];
        add_cached_message(&mut v, Message { subject: "new".into(), ..msg(2, "INBOX") });
        assert_eq!(v.iter().map(|m| m.uid).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(v[0].subject, "new");
        remove_cached_message(&mut v, 1, "Other");
        assert_eq!(v.len(), 2);
        remove_cached_message(&mut v, 1, "INBOX");
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn logout_drops_only_that_account() {
        let mut c = CacheFile::default();
        c.add_at("alex@example.com", "INBOX", msg(1, "INBOX"));
        c.add_at("sam@work.test", "INBOX", msg(2, "INBOX"));
        c.remove_account("alex@example.com");
        assert!(!c.accounts.contains_key("alex@example.com"));
        assert!(c.accounts.contains_key("sam@work.test"));
    }
}
