//! The app state and its actions (app.go, accounts.go, settings.go's theme
//! ops), free of GPUI. The UI owns one `State` and calls its actions.
//!
//! Network work follows the Go app's goroutines: an action changes the state
//! right away and queues a [`Job`]. The UI runs each job's `work` on a
//! background thread and hands the returned [`Apply`] back to the state on
//! the UI thread (see `MainView::run_jobs`). Applies may queue more jobs.
//! The IMAP session lives behind a mutex ([`Net`], Go's `netMu`), so one
//! command runs at a time; `conn_id`, `fetch_gen`, `keep_alive_gen` and
//! `body_uid` drop results that arrive after the state moved on, as in Go.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::anyhow;

use crate::core::{
    self, Account, CacheFile, Config, FLAGGED, Message, SHARED, Store, ThemeSettings, custom_theme_by_id, is_preset_theme,
    new_id,
};
use crate::editor::Editor;
use crate::mail::{self, Folder, OutgoingAttachment, Provider, Session, PROVIDERS};
use crate::theme::{self, Palette};

/// Messages fetched per page.
pub const PAGE: usize = 100;
/// How often the open mailbox is checked for new mail (mailPollInterval).
pub const MAIL_POLL_INTERVAL: Duration = Duration::from_secs(60);
/// How often an idle connection is pinged.
pub const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(90);
/// The attachment limits (compose.go).
pub const MAX_ATTACHMENT_SIZE: u64 = 25 << 20;
pub const MAX_ATTACHMENT_TOTAL: u64 = 25 << 20;

/// The IMAP connection, shared with background jobs (Go's sess + netMu).
pub type Net = Arc<Mutex<Option<Session>>>;

/// What a finished job does to the state, on the UI thread.
pub type Apply = Box<dyn FnOnce(&mut State) + Send>;

/// Blocking work for a background thread.
pub struct Job {
    pub work: Box<dyn FnOnce() -> Apply + Send>,
}

fn apply(f: impl FnOnce(&mut State) + Send + 'static) -> Apply {
    Box::new(f)
}

fn noop() -> Apply {
    Box::new(|_| {})
}

/// Runs `f` with the session locked; "not connected" when it was closed.
pub fn with_session<T>(net: &Net, f: impl FnOnce(&mut Session) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let mut g = net.lock().unwrap_or_else(|e| e.into_inner());
    match g.as_mut() {
        Some(s) => f(s),
        None => Err(anyhow!("not connected")),
    }
}

/// A folder's loaded pages, kept while another folder is open (folderCache).
#[derive(Clone, Debug, Default)]
pub struct FolderCache {
    pub msgs: Vec<Message>,
    pub loaded_limit: usize,
    pub has_more: bool,
    pub sel: Option<usize>,
    pub scroll_y: f32,
}

/// A file chosen in the compose view; read when the message is sent.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposeAttachment {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
}

/// What the compose editor renders for sending (composeMessageParts):
/// the plain text, and the HTML with its inline images when it has rich
/// content. An empty `html` sends a plain message.
#[derive(Clone, Debug, Default)]
pub struct ComposeParts {
    pub plain: String,
    pub html: String,
    pub inline: Vec<Vec<u8>>,
    pub inline_types: Vec<String>,
}

/// One row of the message list: an index into `msgs`, and whether it is a
/// search hit (opened with `view_message`, like Go's ext rows).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListEntry {
    pub index: usize,
    pub ext: bool,
}

/// The confirmation popup (openConfirmAction).
pub struct Confirm {
    pub title: String,
    pub info: String,
    pub action: String,
    pub icon: &'static str,
    pub run: Box<dyn FnOnce(&mut State)>,
}

/// A command palette row (search.go).
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Compose,
    Settings,
    Accounts,
    SwitchTheme,
    ToggleLightDark,
    ToggleSidebar,
    Refresh,
    Back,
    Theme(String),
}

pub struct PaletteRow {
    pub label: String,
    pub hint: &'static str,
    pub icon: &'static str,
    pub cmd: Command,
}

/// Which window face shows (view's "app-face").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Setup,
    Loading,
    Mail,
}

pub struct State {
    pub store: Arc<Store>,
    /// Accounts, active index, theme (themeSettings), custom themes and the
    /// shared-mailbox switch. Passwords are plain in memory.
    pub config: Config,
    /// Go's diskCache: messages per account, then per folder.
    pub cache_file: CacheFile,
    pub system_dark: bool,
    /// The theme editor's draft (editor.rs).
    pub editor: Option<Editor>,
    pub jobs: Vec<Job>,

    // Connection.
    pub sess: Option<Net>,
    pub acct: Account,
    pub folders: Vec<Folder>,
    pub connected: bool,
    pub connecting: bool,
    pub switching: bool,
    pub switch_from: i32,
    pub conn_id: u64,
    pub reconnecting: bool,
    pub keep_alive_gen: u64,
    pub last_noop: Instant,
    pub last_poll: Instant,

    // The open mailbox.
    pub folder: String,
    pub sidebar_sel: String,
    pub msgs: Vec<Message>,
    pub sel: Option<usize>,
    pub cache: HashMap<String, FolderCache>,
    pub loaded_limit: usize,
    pub has_more: bool,
    pub loading_msgs: bool,
    pub loading_more: bool,
    pub bg_fetching: bool,
    pub fetch_gen: u64,
    /// Folders left in the background fetch's current pass, and whether the
    /// pass loaded anything (fetchAllMailboxes' loop).
    bg_pass: Vec<String>,
    bg_progress: bool,
    /// The list's scroll offset and how far it can scroll; the view keeps
    /// them current and restores `scroll_y` when `scroll_restore` is set.
    pub scroll_y: f32,
    pub scroll_max: f32,
    pub scroll_restore: bool,
    pub pending_scroll: bool,

    // The reader.
    pub body: String,
    pub body_html: String,
    pub body_uid: u32,
    pub body_loading: bool,
    /// Bumped whenever a new body is shown, so the reader reloads its view.
    pub body_seq: u64,
    pub view_as_text: bool,
    /// A message opened from search, outside the loaded list (viewingMsg).
    pub viewing: Option<Message>,
    pub viewing_folder: String,
    pub viewing_uid: u32,

    pub err_msg: String,
    pub note: String,

    // Search and filters.
    pub filter_query: String,
    pub filter_panel_open: bool,
    pub filter_flagged: bool,
    pub filter_unread: bool,
    pub filter_from: String,
    pub filter_to: String,
    pub filter_date_from: String,
    pub filter_date_to: String,
    pub filter_date_from_open: bool,
    pub filter_date_to_open: bool,
    /// The month the open date picker shows, and which field it belongs to.
    pub date_cursor: Option<jiff::civil::Date>,
    pub date_cursor_key: String,

    // Command palette.
    pub search_open: bool,
    pub search_query: String,
    pub search_theme_mode: bool,
    pub theme_preview_base: String,
    pub theme_preview_last: String,

    // Chrome.
    pub account_open: bool,
    pub sidebar_collapsed: bool,
    pub split: f32,

    // Compose.
    pub show_compose: bool,
    pub compose_to: String,
    pub compose_cc: String,
    pub compose_sub: String,
    pub compose_body: String,
    pub compose_quote: String,
    pub compose_attachments: Vec<ComposeAttachment>,
    pub compose_err: String,
    pub sending: bool,
    /// Bumped when a new draft starts, so the editor rebuilds its document
    /// (startComposeDoc).
    pub compose_seq: u64,

    // Setup form.
    pub form: Account,
    pub setup_err: String,
    pub busy: bool,

    // Settings.
    pub confirm: Option<Confirm>,
    pub confirm_clear_cache: bool,
}

/// The sidebar order: saved order when it still matches the server's
/// mailboxes, otherwise by kind then label (doConnect / reopenSession).
pub fn order_folders(mut folders: Vec<Folder>, order: &[String]) -> Vec<Folder> {
    if !folders.iter().any(|f| f.kind == "flagged") {
        folders.push(Folder { name: FLAGGED.into(), label: "Flagged".into(), kind: "flagged".into(), unread: 0 });
    }
    let by_kind = |mut v: Vec<Folder>| {
        v.sort_by(|a, b| mail::folder_rank(&a.kind).cmp(&mail::folder_rank(&b.kind)).then_with(|| a.label.cmp(&b.label)));
        v
    };
    if order.is_empty() {
        return by_kind(folders);
    }
    let names: HashSet<&str> = folders.iter().map(|f| f.name.as_str()).collect();
    let matched = order.iter().filter(|n| names.contains(n.as_str())).count();
    if matched >= folders.len() / 2 || matched >= 3 {
        let mut out = Vec::with_capacity(folders.len());
        let mut seen = HashSet::new();
        for name in order {
            if let Some(f) = folders.iter().find(|f| &f.name == name)
                && seen.insert(name.clone())
            {
                out.push(f.clone());
            }
        }
        out.extend(folders.into_iter().filter(|f| !seen.contains(&f.name)));
        out
    } else {
        by_kind(folders)
    }
}

/// The first unread message, else the first one (firstUnread).
pub fn first_unread(msgs: &[Message]) -> Option<usize> {
    msgs.iter().position(|m| !m.read).or(if msgs.is_empty() { None } else { Some(0) })
}

/// What one poll changed in a mailbox (mergeResult).
#[derive(Debug, Default, PartialEq)]
pub struct MergeResult {
    pub msgs: Vec<Message>,
    pub sel: Option<usize>,
    pub added: usize,
    pub unread_delta: i64,
    pub changed: bool,
}

/// Merges freshly fetched, newest-first envelopes into the shown list:
/// existing rows keep their place and body, read and flagged follow the
/// server, new mail goes on top and the selection follows its UID.
pub fn merge_new_messages(mut cur: Vec<Message>, fresh: &[Message], sel: Option<usize>) -> MergeResult {
    let sel_uid = sel.and_then(|i| cur.get(i)).map(|m| m.uid);
    let mut index: HashMap<u32, Option<usize>> = cur.iter().enumerate().map(|(i, m)| (m.uid, Some(i))).collect();
    let mut res = MergeResult { sel, ..Default::default() };
    let mut extra = vec![];
    for m in fresh {
        if let Some(Some(i)) = index.get(&m.uid).copied() {
            if cur[i].read != m.read {
                res.unread_delta += if m.read { -1 } else { 1 };
                cur[i].read = m.read;
                res.changed = true;
            }
            if cur[i].flagged != m.flagged {
                cur[i].flagged = m.flagged;
                res.changed = true;
            }
            continue;
        }
        if index.contains_key(&m.uid) {
            continue;
        }
        index.insert(m.uid, None);
        if !m.read {
            res.unread_delta += 1;
        }
        res.changed = true;
        extra.push(m.clone());
    }
    if extra.is_empty() {
        res.msgs = cur;
        return res;
    }
    res.added = extra.len();
    extra.extend(cur);
    res.msgs = extra;
    if let Some(uid) = sel_uid {
        res.sel = res.msgs.iter().position(|m| m.uid == uid);
    }
    res
}

/// "15:04" today, "2 Jan" this year, "02/01/06" before (shortDate).
pub fn short_date(m: &Message) -> String {
    let Some(ts) = m.timestamp() else { return String::new() };
    let tz = jiff::tz::TimeZone::system();
    let t = ts.to_zoned_datetime(tz.clone());
    let now = jiff::Timestamp::now().to_zoned_datetime(tz);
    if t.year() == now.year() && t.day_of_year() == now.day_of_year() {
        t.strftime("%H:%M").to_string()
    } else if t.year() == now.year() {
        t.strftime("%-d %b").to_string()
    } else {
        t.strftime("%d/%m/%y").to_string()
    }
}

/// "Mon, 2 Jan 2006 at 15:04" in local time, as the reader and quotes show.
pub fn long_date(m: &Message) -> String {
    mail::quote_date(m.timestamp())
}

/// Go's formatBytes.
pub fn format_bytes(n: u64) -> String {
    let f = n as f64;
    if n >= 1 << 30 {
        format!("{:.1} GB", f / (1u64 << 30) as f64)
    } else if n >= 1 << 20 {
        format!("{:.1} MB", f / (1u64 << 20) as f64)
    } else if n >= 1 << 10 {
        format!("{:.0} KB", f / (1u64 << 10) as f64)
    } else {
        format!("{n} B")
    }
}

/// A manager card's title (accountName).
pub fn account_name(a: &Account) -> String {
    let name = a.name.trim();
    if !name.is_empty() {
        return name.to_string();
    }
    match a.email.find('@') {
        Some(i) if i > 0 => a.email[..i].to_string(),
        _ => a.email.clone(),
    }
}

/// A manager card's subtitle (accountServer).
pub fn account_server(a: &Account) -> String {
    let host = a.imap_host.trim();
    if !host.is_empty() {
        return host.to_string();
    }
    match a.email.rfind('@') {
        Some(i) => a.email[i + 1..].to_string(),
        None => "No server configured".into(),
    }
}

/// The colors that tell shared-mailbox accounts apart (accountColors).
pub const ACCOUNT_COLORS: [(u8, u8, u8); 6] =
    [(92, 168, 255), (255, 107, 107), (74, 222, 128), (251, 191, 36), (192, 132, 252), (244, 114, 182)];

pub fn validate_account(a: &Account) -> Result<(), String> {
    if a.email.is_empty() || !a.email.contains('@') {
        Err("Enter your full email address.".into())
    } else if a.password.is_empty() {
        Err("Enter your password — an app password for Gmail, iCloud or Yahoo.".into())
    } else if a.imap_host.is_empty() {
        Err("Enter your IMAP server, for example imap.gmail.com.".into())
    } else if a.smtp_host.is_empty() {
        Err("Enter your SMTP server, for example smtp.gmail.com.".into())
    } else {
        Ok(())
    }
}

/// The provider preset an address most likely belongs to (guessProvider).
pub fn guess_provider(email: &str) -> Option<&'static Provider> {
    let domain = email.rfind('@').map(|i| email[i + 1..].to_lowercase()).unwrap_or_default();
    PROVIDERS.iter().find(|p| match p.name {
        "Gmail" => domain == "gmail.com" || domain == "googlemail.com",
        "Outlook" => domain.ends_with("outlook.com") || domain.ends_with("hotmail.com") || domain.ends_with("live.com"),
        "iCloud" => domain == "icloud.com" || domain == "me.com" || domain == "mac.com",
        "Yahoo" => domain == "yahoo.com" || domain.ends_with(".yahoo.com"),
        "Fastmail" => domain.ends_with("fastmail.com") || domain.ends_with("fastmail.fm"),
        _ => false,
    })
}

fn mail_matches(m: &Message, q: &str) -> bool {
    format!("{} {} {}", m.subject, m.from_name, m.from_addr).to_lowercase().contains(q)
}

/// A YYYY-MM-DD filter value (parseFilterDate).
pub fn parse_filter_date(s: &str) -> Option<jiff::civil::Date> {
    s.trim().parse().ok()
}

fn local_midnight(d: jiff::civil::Date) -> Option<jiff::Timestamp> {
    d.to_zoned_datetime(jiff::tz::TimeZone::system()).ok().map(|z| z.timestamp())
}

/// Locks out every other access while writing the cache, and skips writes
/// of snapshots older than the last one written to the same cache file.
static CACHE_WRITE: Mutex<std::collections::BTreeMap<std::path::PathBuf, u64>> =
    Mutex::new(std::collections::BTreeMap::new());

impl State {
    /// The state after loadConfig: the config as read (passwords are
    /// decrypted here), the disk cache, and the setup form.
    pub fn new(store: Store, mut config: Config) -> State {
        config.decrypt_passwords(mail::decrypt_secret);
        let cache_file = store.load_cache();
        let now = Instant::now();
        let mut s = State {
            store: Arc::new(store),
            config,
            cache_file,
            system_dark: true,
            editor: None,
            jobs: vec![],
            sess: None,
            acct: Account::default(),
            folders: vec![],
            connected: false,
            connecting: false,
            switching: false,
            switch_from: 0,
            conn_id: 0,
            reconnecting: false,
            keep_alive_gen: 0,
            last_noop: now,
            last_poll: now,
            folder: "INBOX".into(),
            sidebar_sel: "INBOX".into(),
            msgs: vec![],
            sel: None,
            cache: HashMap::new(),
            loaded_limit: PAGE,
            has_more: false,
            loading_msgs: false,
            loading_more: false,
            bg_fetching: false,
            fetch_gen: 0,
            bg_pass: vec![],
            bg_progress: false,
            scroll_y: 0.0,
            scroll_max: 0.0,
            scroll_restore: false,
            pending_scroll: false,
            body: String::new(),
            body_html: String::new(),
            body_uid: 0,
            body_loading: false,
            body_seq: 0,
            view_as_text: false,
            viewing: None,
            viewing_folder: String::new(),
            viewing_uid: 0,
            err_msg: String::new(),
            note: String::new(),
            filter_query: String::new(),
            filter_panel_open: false,
            filter_flagged: false,
            filter_unread: false,
            filter_from: String::new(),
            filter_to: String::new(),
            filter_date_from: String::new(),
            filter_date_to: String::new(),
            filter_date_from_open: false,
            filter_date_to_open: false,
            date_cursor: None,
            date_cursor_key: String::new(),
            search_open: false,
            search_query: String::new(),
            search_theme_mode: false,
            theme_preview_base: String::new(),
            theme_preview_last: String::new(),
            account_open: false,
            sidebar_collapsed: false,
            split: 420.0,
            show_compose: false,
            compose_to: String::new(),
            compose_cc: String::new(),
            compose_sub: String::new(),
            compose_body: String::new(),
            compose_quote: String::new(),
            compose_attachments: vec![],
            compose_err: String::new(),
            sending: false,
            compose_seq: 0,
            form: Account::default(),
            setup_err: String::new(),
            busy: false,
            confirm: None,
            confirm_clear_cache: false,
        };
        if let Some(a) = s.config.active_account().cloned() {
            s.form = a.clone();
            s.acct = a;
        }
        // Migrate legacy plain-text passwords to encrypted storage.
        s.save();
        if s.form.imap_port.is_empty() {
            s.form.imap_port = "993".into();
        }
        if s.form.smtp_port.is_empty() {
            s.form.smtp_port = "587".into();
        }
        s
    }

    /// Signs the saved active account in at start (run.go).
    pub fn startup(&mut self) {
        let ok = self.config.active_account().is_some_and(|a| !a.email.is_empty() && !a.password.is_empty());
        if ok {
            self.connecting = true;
            self.busy = true;
            self.connect();
        }
    }

    pub fn palette(&self) -> Palette {
        theme::resolve_palette(&self.config.theme, self.system_dark, &self.config.custom_themes)
    }

    pub fn face(&self) -> Face {
        if self.connected {
            Face::Mail
        } else if self.connecting {
            Face::Loading
        } else {
            Face::Setup
        }
    }

    /// _name labels the job where it is queued.
    fn spawn(&mut self, _name: &'static str, work: impl FnOnce() -> Apply + Send + 'static) {
        self.jobs.push(Job { work: Box::new(work) });
    }

    /// Runs queued jobs on this thread until none are left (tests).
    #[cfg(test)]
    pub fn run_jobs_blocking(&mut self) {
        while !self.jobs.is_empty() {
            for job in std::mem::take(&mut self.jobs) {
                let done = (job.work)();
                done(self);
            }
        }
    }

    // ------------------------------------------------------------ persist ---

    /// saveConfig: the live account and theme go into the account list,
    /// passwords are encrypted, and the file is written.
    pub fn save(&mut self) {
        if let Some(i) = self.config.active_index() {
            if self.connected {
                self.config.accounts[i] = self.acct.clone();
            }
            self.config.accounts[i].theme = self.config.theme.clone();
        }
        let disk = self.config.for_disk(mail::encrypt_secret);
        if let Err(e) = self.store.save(&disk) {
            eprintln!("save config: {e}");
        }
    }

    /// saveDiskCache: the open folder and the folder caches go into the
    /// disk cache, which is written on a background thread.
    pub fn save_disk_cache(&mut self) {
        let email = self.acct.email.clone();
        if !email.is_empty() {
            let real = |f: &str| !f.is_empty() && f != SHARED && f != FLAGGED;
            let acc = self.cache_file.accounts.entry(email).or_default();
            if real(&self.folder) {
                acc.insert(self.folder.clone(), self.msgs.clone());
            }
            for (name, ce) in &self.cache {
                // The open real folder was saved from msgs above; its old
                // cache entry can be stale after a cache-hit switch.
                if !(name == &self.folder && real(name)) {
                    acc.insert(name.clone(), ce.msgs.clone());
                }
            }
        }
        let snapshot = self.cache_file.clone();
        let store = self.store.clone();
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        self.spawn("save-cache", move || {
            let mut written = CACHE_WRITE.lock().unwrap_or_else(|e| e.into_inner());
            let last = written.entry(store.cache_file().to_path_buf()).or_insert(0);
            if seq > *last {
                if let Err(e) = store.save_cache(&snapshot) {
                    eprintln!("save cache: {e}");
                }
                *last = seq;
            }
            noop()
        });
    }

    pub fn cache_size(&self) -> u64 {
        self.store.cache_size()
    }

    /// clearDiskCache.
    pub fn clear_disk_cache(&mut self) {
        let _guard = CACHE_WRITE.lock().unwrap_or_else(|e| e.into_inner());
        self.store.clear_cache();
        self.cache_file = CacheFile::default();
        self.cache.clear();
    }

    // -------------------------------------------------------------- setup ---

    pub fn apply_preset(&mut self, p: &Provider) {
        self.form.imap_host = p.imap_host.into();
        self.form.imap_port = p.imap_port.into();
        self.form.smtp_host = p.smtp_host.into();
        self.form.smtp_port = p.smtp_port.into();
        self.setup_err.clear();
    }

    /// Validates the setup form and signs in with it (connect).
    pub fn connect(&mut self) {
        let f = &mut self.form;
        for v in [&mut f.email, &mut f.name, &mut f.imap_host, &mut f.smtp_host, &mut f.imap_port, &mut f.smtp_port, &mut f.password] {
            *v = v.trim().to_string();
        }
        if (self.form.imap_host.is_empty() || self.form.smtp_host.is_empty())
            && let Some(p) = guess_provider(&self.form.email)
        {
            self.apply_preset(p);
        }
        if self.form.imap_port.is_empty() {
            self.form.imap_port = "993".into();
        }
        if self.form.smtp_port.is_empty() {
            self.form.smtp_port = "587".into();
        }
        if let Err(e) = validate_account(&self.form) {
            self.setup_err = e;
            self.connecting = false;
            self.busy = false;
            return;
        }
        self.setup_err.clear();
        self.busy = true;
        let acct = self.form.clone();
        self.do_connect(acct);
    }

    /// Opens a session for `acct` and loads its inbox's first page.
    fn do_connect(&mut self, acct: Account) {
        if self.loaded_limit == 0 {
            self.loaded_limit = PAGE;
        }
        self.spawn("connect", move || {
            let res = Session::open(&acct).and_then(|(mut sess, folders)| match sess.messages("INBOX", PAGE, 0) {
                Ok(msgs) => Ok((sess, folders, msgs)),
                Err(e) => {
                    sess.close();
                    Err(e)
                }
            });
            apply(move |s| s.finish_connect(acct, res.map_err(|e| e.to_string())))
        });
    }

    fn finish_connect(&mut self, acct: Account, res: Result<(Session, Vec<Folder>, Vec<Message>), String>) {
        self.busy = false;
        let (sess, folders, msgs) = match res {
            Ok(v) => v,
            Err(e) => {
                self.connecting = false;
                if self.switching {
                    self.switching = false;
                    self.config.active = self.switch_from;
                    if let Some(a) = self.config.active_account().cloned() {
                        self.apply_account_appearance(&a);
                        self.form = a;
                    }
                    self.account_open = false;
                    self.err_msg = e;
                } else {
                    self.setup_err = e;
                }
                return;
            }
        };
        let old = self.sess.replace(Arc::new(Mutex::new(Some(sess))));
        self.acct = acct.clone();
        self.apply_account_appearance(&acct);
        self.folders = order_folders(folders, &self.acct.folder_order);
        self.folder = "INBOX".into();
        self.sidebar_sel = "INBOX".into();
        self.clear_body();
        self.viewing = None;
        self.filter_query.clear();
        self.cache.clear();
        // Preload locally cached mail for every folder so the UI is instant.
        if let Some(dc) = self.cache_file.accounts.get(&acct.email) {
            for f in &self.folders {
                if let Some(cached) = dc.get(&f.name).filter(|c| !c.is_empty()) {
                    self.cache.insert(
                        f.name.clone(),
                        FolderCache {
                            msgs: cached.clone(),
                            loaded_limit: cached.len(),
                            has_more: true,
                            sel: first_unread(cached),
                            scroll_y: 0.0,
                        },
                    );
                }
            }
        }
        if let Some(ce) = self.cache.remove("INBOX") {
            self.msgs = ce.msgs;
            self.loaded_limit = ce.loaded_limit;
            self.has_more = ce.has_more;
            self.sel = ce.sel;
        } else {
            self.msgs.clear();
            self.loaded_limit = 0;
            self.has_more = true;
        }
        // Merge the fresh first page into the cached list.
        let mut existing: HashSet<u32> = self.msgs.iter().map(|m| m.uid).collect();
        for nm in &msgs {
            for m in self.msgs.iter_mut().filter(|m| m.uid == nm.uid) {
                m.read = nm.read;
                m.flagged = nm.flagged;
            }
        }
        let mut fresh: Vec<Message> = msgs.iter().filter(|nm| existing.insert(nm.uid)).cloned().collect();
        fresh.append(&mut self.msgs);
        self.msgs = fresh;
        self.loaded_limit = self.msgs.len();
        self.has_more = !(msgs.len() < PAGE && self.loaded_limit <= PAGE);
        self.sel = first_unread(&self.msgs);
        self.scroll_y = 0.0;
        self.scroll_restore = true;
        self.show_compose = false;
        self.note.clear();
        self.err_msg.clear();
        self.connected = true;
        self.connecting = false;
        self.switching = false;
        self.account_open = false;
        self.conn_id += 1;
        match self.config.account_index(&acct.email) {
            Some(i) => {
                self.config.accounts[i] = acct;
                self.config.active = i as i32;
            }
            None => {
                self.config.accounts.push(acct);
                self.config.active = self.config.accounts.len() as i32 - 1;
            }
        }
        self.save();
        self.start_keep_alive();
        self.start_background_fetch();
        self.save_disk_cache();
        if let Some(old) = old {
            self.close_net(old);
        }
        if let Some(uid) = self.sel.and_then(|i| self.msgs.get(i)).map(|m| m.uid) {
            self.load_body(uid);
        }
    }

    /// Logs a replaced session out in the background.
    fn close_net(&mut self, net: Net) {
        self.spawn("close-session", move || {
            let old = net.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(s) = old {
                s.close();
            }
            noop()
        });
    }

    /// applyAccountAppearance: an account's saved theme becomes the live one.
    pub fn apply_account_appearance(&mut self, acct: &Account) {
        if !acct.theme.theme.is_empty() {
            self.config.theme = acct.theme.clone();
        }
    }

    /// switchAccount.
    pub fn switch_account(&mut self, i: usize) {
        let Some(mut acct) = self.config.accounts.get(i).cloned() else { return };
        acct.password = acct.password.trim().to_string();
        self.switch_from = self.config.active;
        self.config.active = i as i32;
        self.form = acct.clone();
        self.switching = true;
        self.connecting = true;
        self.keep_alive_gen = 0;
        self.apply_account_appearance(&acct);
        self.do_connect(acct);
    }

    /// startAddAccount: back to the setup form with a blank account.
    pub fn start_add_account(&mut self) {
        self.keep_alive_gen = 0;
        if let Some(net) = self.sess.take() {
            self.close_net(net);
        }
        self.connected = false;
        self.connecting = false;
        self.switching = false;
        self.msgs.clear();
        self.folders.clear();
        self.sel = None;
        self.viewing = None;
        self.filter_query.clear();
        self.clear_body();
        self.show_compose = false;
        self.err_msg.clear();
        self.note.clear();
        self.form = Account { imap_port: "993".into(), smtp_port: "587".into(), ..Default::default() };
    }

    /// clearMailState: forgets everything of the signed-in mailbox.
    fn clear_mail_state(&mut self) {
        if let Some(net) = self.sess.take() {
            self.close_net(net);
        }
        self.connected = false;
        self.connecting = false;
        self.switching = false;
        self.msgs.clear();
        self.folders.clear();
        self.sel = None;
        self.viewing = None;
        self.filter_query.clear();
        self.clear_body();
        self.show_compose = false;
        self.err_msg.clear();
        self.setup_err.clear();
        self.note.clear();
        self.acct = Account::default();
        self.folder.clear();
    }

    fn forget_cache(&mut self, email: &str) {
        self.cache_file.remove_account(email);
        self.cache.clear();
    }

    /// The sidebar's sign-out button (logout).
    pub fn logout(&mut self) {
        if !self.acct.email.is_empty() {
            let email = self.acct.email.clone();
            self.logout_account(&email);
        }
    }

    /// logoutAccount: drops the password and cached mail, keeps the account.
    pub fn logout_account(&mut self, email: &str) {
        let Some(idx) = self.config.account_index(email) else { return };
        self.config.accounts[idx].password.clear();
        let acct = self.config.accounts[idx].clone();
        let active = Some(idx) == self.config.active_index();
        self.forget_cache(email);
        if active {
            self.keep_alive_gen = 0;
            self.clear_mail_state();
            self.form = acct;
        }
        self.save();
        self.save_disk_cache();
    }

    /// deleteAccount: removes the account and its cached mail.
    pub fn delete_account(&mut self, email: &str) {
        let Some(idx) = self.config.account_index(email) else { return };
        let active = Some(idx) == self.config.active_index();
        self.config.accounts.remove(idx);
        self.forget_cache(email);
        let n = self.config.accounts.len() as i32;
        if (idx as i32) < self.config.active {
            // Keep pointing at the same account (Go left the index as is).
            self.config.active -= 1;
        }
        if self.config.active >= n && n > 0 {
            self.config.active = n - 1;
        }
        if self.config.active < 0 || self.config.active >= n {
            self.config.active = -1;
        }
        if active {
            self.keep_alive_gen = 0;
            self.clear_mail_state();
            self.form = self
                .config
                .active_account()
                .cloned()
                .unwrap_or(Account { imap_port: "993".into(), smtp_port: "587".into(), ..Default::default() });
        }
        if self.config.active < 0 {
            self.config.active = 0;
        }
        self.save();
        self.save_disk_cache();
    }

    // ------------------------------------------------------- keep-alive ---

    /// startKeepAlive: a new generation of the periodic ping and poll.
    fn start_keep_alive(&mut self) {
        self.keep_alive_gen += 1;
        let now = Instant::now();
        self.last_noop = now;
        self.last_poll = now;
    }

    /// Called by the UI's timer: pings an idle connection and polls the open
    /// mailbox when they are due.
    pub fn tick(&mut self, now: Instant) {
        if self.keep_alive_gen == 0 || !self.connected {
            return;
        }
        if now.duration_since(self.last_poll) >= MAIL_POLL_INTERVAL {
            self.last_poll = now;
            self.poll_new_mail();
        }
        if now.duration_since(self.last_noop) >= KEEP_ALIVE_INTERVAL {
            self.last_noop = now;
            let Some(net) = self.sess.clone() else { return };
            let gen_ = self.keep_alive_gen;
            self.spawn("noop", move || {
                let ok = with_session(&net, |s| s.noop()).is_ok();
                apply(move |s| {
                    if !ok && s.keep_alive_gen == gen_ {
                        s.keep_alive_gen = 0;
                        s.reconnect(0);
                    }
                })
            });
        }
    }

    /// reconnect: up to five attempts with a growing pause between them.
    fn reconnect(&mut self, attempt: u32) {
        if attempt >= 5 || self.switching || self.connecting || self.reconnecting || self.acct.email.is_empty() {
            self.reconnecting = false;
            return;
        }
        self.reconnecting = true;
        let acct = self.acct.clone();
        self.spawn("reconnect", move || {
            if attempt > 0 {
                std::thread::sleep(Duration::from_secs(attempt as u64 * 5));
            }
            let res = Session::open(&acct).map_err(|e| e.to_string());
            apply(move |s| {
                s.reconnecting = false;
                match res {
                    Ok((sess, folders)) if s.acct.email == acct.email => s.reopened(sess, folders),
                    Ok((sess, _)) => sess.close(),
                    Err(_) => s.reconnect(attempt + 1),
                }
            })
        });
    }

    /// reopenSession's second half: swap in the new session.
    fn reopened(&mut self, sess: Session, folders: Vec<Folder>) {
        let old = self.sess.replace(Arc::new(Mutex::new(Some(sess))));
        // Keep unread counts the user already saw change locally.
        self.folders = order_folders(folders, &self.acct.folder_order);
        self.connected = true;
        self.connecting = false;
        self.switching = false;
        self.conn_id += 1;
        if let Some(old) = old {
            self.close_net(old);
        }
        self.start_keep_alive();
        self.start_background_fetch();
    }

    /// pollNewMail: adds what arrived since the last poll to the top.
    pub fn poll_new_mail(&mut self) {
        if !self.connected
            || self.switching
            || self.connecting
            || self.reconnecting
            || self.bg_fetching
            || self.loading_msgs
            || self.loading_more
            || !self.filter_query.is_empty()
        {
            return;
        }
        let folder = self.folder.clone();
        if folder.is_empty() || folder == FLAGGED || folder == SHARED {
            return;
        }
        let Some(net) = self.sess.clone() else { return };
        let gen_ = self.keep_alive_gen;
        self.spawn("poll", move || {
            let fresh = with_session(&net, |s| s.messages(&folder, PAGE, 0));
            apply(move |s| {
                let Ok(mut fresh) = fresh else { return };
                if s.keep_alive_gen != gen_ || !s.connected || s.folder != folder {
                    return;
                }
                for m in &mut fresh {
                    m.folder = folder.clone();
                }
                let m = merge_new_messages(std::mem::take(&mut s.msgs), &fresh, s.sel);
                s.msgs = m.msgs;
                if !m.changed {
                    return;
                }
                s.sel = m.sel;
                s.loaded_limit += m.added;
                s.remember_folder(&folder);
                if m.unread_delta != 0 {
                    s.adjust_unread(&folder, m.unread_delta);
                }
                s.save_disk_cache();
            })
        });
    }

    // ------------------------------------------------------------ folders ---

    /// The open folder's view of things, kept for coming back to it.
    fn current_cache(&self) -> FolderCache {
        FolderCache {
            msgs: self.msgs.clone(),
            loaded_limit: self.loaded_limit,
            has_more: self.has_more,
            sel: self.sel,
            scroll_y: self.scroll_y,
        }
    }

    fn remember_folder(&mut self, name: &str) {
        let ce = self.current_cache();
        self.cache.insert(name.to_string(), ce);
    }

    fn clear_body(&mut self) {
        self.body.clear();
        self.body_html.clear();
        self.body_uid = 0;
        self.body_loading = false;
        self.view_as_text = false;
        self.body_seq += 1;
    }

    /// A sidebar row was clicked (folderRow → selectFolder).
    pub fn select_folder(&mut self, name: &str) {
        self.sidebar_sel = name.to_string();
        self.load_folder(name, false, 0);
    }

    /// loadFolder: shows a folder from its cache or fetches its first page;
    /// with `force` and an offset it loads the next page.
    pub fn load_folder(&mut self, name: &str, force: bool, offset: usize) {
        if !self.folder.is_empty() && self.folder != name {
            let ce = self.current_cache();
            self.cache.insert(self.folder.clone(), ce);
        }
        if name != self.folder
            && !force
            && offset == 0
            && let Some(entry) = self.cache.get(name).cloned()
        {
            self.folder = name.to_string();
            self.msgs = entry.msgs;
            self.loaded_limit = entry.loaded_limit;
            self.has_more = entry.has_more;
            self.sel = entry.sel;
            self.viewing = None;
            self.filter_query.clear();
            self.clear_body();
            self.err_msg.clear();
            self.loading_msgs = false;
            self.scroll_y = entry.scroll_y;
            self.scroll_restore = true;
            if let Some(uid) = self.sel.and_then(|i| self.msgs.get(i)).map(|m| m.uid) {
                self.load_body(uid);
            }
            return;
        }
        let switching = name != self.folder;
        if name == FLAGGED {
            return self.load_flagged(force);
        }
        if name == SHARED {
            return self.load_shared(force);
        }
        if name.is_empty() || (!force && name == self.folder) {
            return;
        }
        let load_more = !switching && force && offset > 0;
        if switching {
            self.loaded_limit = PAGE;
            self.has_more = true;
            self.loading_more = false;
        }
        if !load_more {
            self.folder = name.to_string();
            self.msgs.clear();
            self.sel = None;
            self.viewing = None;
            self.filter_query.clear();
            self.clear_body();
            self.err_msg.clear();
            self.loading_msgs = true;
            self.scroll_y = 0.0;
            self.scroll_restore = true;
        }
        let Some(net) = self.sess.clone() else {
            self.loading_msgs = false;
            self.loading_more = false;
            return;
        };
        let conn = self.conn_id;
        let name = name.to_string();
        let fetch_offset = if load_more { offset } else { 0 };
        self.spawn("load-folder", move || {
            let res = with_session(&net, |s| s.messages(&name, PAGE, fetch_offset)).map_err(|e| e.to_string());
            apply(move |s| {
                if load_more {
                    s.loading_more = false;
                }
                if s.conn_id != conn || s.folder != name {
                    return;
                }
                match res {
                    Err(e) => s.err_msg = e,
                    Ok(mut msgs) => {
                        s.err_msg.clear();
                        for m in &mut msgs {
                            m.folder = name.clone();
                        }
                        let n = msgs.len();
                        if load_more {
                            let mut existing: HashSet<u32> = s.msgs.iter().map(|m| m.uid).collect();
                            s.msgs.extend(msgs.into_iter().filter(|m| existing.insert(m.uid)));
                            s.loaded_limit = s.msgs.len();
                        } else {
                            s.msgs = msgs;
                            s.loaded_limit = n.max(PAGE);
                            s.sel = first_unread(&s.msgs);
                        }
                        s.has_more = n >= PAGE;
                        s.remember_folder(&name);
                    }
                }
                s.loading_msgs = false;
            })
        });
    }

    /// The virtual Flagged folder: flagged mail from every mailbox.
    fn load_flagged(&mut self, force: bool) {
        if !force && self.folder == FLAGGED {
            return;
        }
        self.folder = FLAGGED.into();
        self.msgs.clear();
        self.sel = None;
        self.viewing = None;
        self.filter_query.clear();
        self.clear_body();
        self.err_msg.clear();
        self.loading_msgs = true;
        self.scroll_y = 0.0;
        self.scroll_restore = true;
        let Some(net) = self.sess.clone() else {
            self.loading_msgs = false;
            return;
        };
        self.spawn("load-flagged", move || {
            let res = with_session(&net, |s| s.search_flagged("")).map_err(|e| e.to_string());
            apply(move |s| {
                s.loading_msgs = false;
                if s.folder != FLAGGED {
                    return;
                }
                match res {
                    Err(e) => s.err_msg = e,
                    Ok(msgs) => {
                        let mut seen = HashSet::new();
                        s.msgs = msgs.into_iter().filter(|m| seen.insert(m.uid)).collect();
                        s.sel = first_unread(&s.msgs);
                        s.has_more = false;
                        s.loaded_limit = s.msgs.len();
                        s.remember_folder(FLAGGED);
                    }
                }
            })
        });
    }

    /// The shared mailbox: every account's inbox in one list.
    fn load_shared(&mut self, force: bool) {
        if !force && self.folder == SHARED {
            return;
        }
        self.folder = SHARED.into();
        self.msgs.clear();
        self.sel = None;
        self.viewing = None;
        self.filter_query.clear();
        self.clear_body();
        self.err_msg.clear();
        self.loading_msgs = true;
        self.has_more = false;
        self.loaded_limit = 0;
        self.scroll_y = 0.0;
        self.scroll_restore = true;
        let accounts = self.config.accounts.clone();
        if accounts.is_empty() {
            self.loading_msgs = false;
            return;
        }
        // First everything already cached for each account.
        let mut seen = HashSet::new();
        let mut collected = vec![];
        for acc in &accounts {
            let Some(cached) = self.cache_file.folder(&acc.email, "INBOX") else { continue };
            for m in cached {
                if seen.insert(format!("{}|{}", acc.email, m.uid)) {
                    collected.push(Message { folder: acc.email.clone(), ..m.clone() });
                }
            }
        }
        self.spawn("load-shared", move || {
            for acc in &accounts {
                let Ok((mut sess, _)) = Session::open(acc) else { continue };
                let msgs = sess.messages("INBOX", PAGE, 0);
                sess.close();
                let Ok(msgs) = msgs else { continue };
                for m in msgs {
                    if !seen.insert(format!("{}|{}", acc.email, m.uid)) {
                        for c in collected.iter_mut().filter(|c| c.folder == acc.email && c.uid == m.uid) {
                            c.read = m.read;
                            c.flagged = m.flagged;
                        }
                        continue;
                    }
                    collected.push(Message { folder: acc.email.clone(), ..m });
                }
            }
            collected.sort_by_key(|m| std::cmp::Reverse(m.timestamp()));
            apply(move |s| {
                if s.folder != SHARED {
                    return;
                }
                s.loaded_limit = collected.len();
                s.msgs = collected;
                s.has_more = false;
                s.loading_msgs = false;
                s.sel = first_unread(&s.msgs);
                s.remember_folder(SHARED);
            })
        });
    }

    /// loadMore: the next page of the open folder.
    pub fn load_more(&mut self) {
        if self.loaded_limit == 0 {
            self.loaded_limit = PAGE;
        }
        let offset = self.loaded_limit;
        self.loaded_limit += PAGE;
        self.loading_more = true;
        let folder = self.folder.clone();
        self.load_folder(&folder, true, offset);
    }

    /// Infinite scroll (view): loads more once the list nears its bottom.
    pub fn maybe_load_more(&mut self) {
        if self.connected
            && self.has_more
            && !self.loading_more
            && !self.bg_fetching
            && self.filter_query.is_empty()
            && self.scroll_max > 0.0
            && self.scroll_y >= self.scroll_max - 200.0
        {
            self.load_more();
        }
    }

    /// refresh: reloads the open folder, then fetches the rest again.
    pub fn refresh(&mut self) {
        let name = self.folder.clone();
        self.load_folder(&name, true, 0);
        if self.connected {
            self.start_background_fetch();
        }
    }

    /// fetchAllMailboxes: loads every folder's remaining pages, one page at
    /// a time, round after round, until a round finds nothing new.
    fn start_background_fetch(&mut self) {
        self.bg_fetching = true;
        self.fetch_gen += 1;
        self.bg_pass.clear();
        // Counts as progress so the first pass runs.
        self.bg_progress = true;
        self.fetch_step(self.fetch_gen);
    }

    fn fetch_step(&mut self, gen_: u64) {
        loop {
            if self.fetch_gen != gen_ || !self.connected || self.switching || self.connecting {
                self.bg_fetching = false;
                return;
            }
            let Some(net) = self.sess.clone() else {
                self.bg_fetching = false;
                return;
            };
            if self.bg_pass.is_empty() {
                if self.bg_progress {
                    self.bg_progress = false;
                    self.bg_pass =
                        self.folders.iter().rev().map(|f| f.name.clone()).filter(|n| n != FLAGGED && n != SHARED).collect();
                    if self.bg_pass.is_empty() {
                        self.bg_fetching = false;
                        return;
                    }
                } else {
                    self.bg_fetching = false;
                    return;
                }
            }
            let name = self.bg_pass.pop().unwrap_or_default();
            let (loaded, has_more) = if name == self.folder {
                (self.loaded_limit, self.has_more)
            } else if let Some(ce) = self.cache.get(&name) {
                (ce.loaded_limit, ce.has_more)
            } else {
                (0, true)
            };
            if !has_more {
                continue;
            }
            self.spawn("fetch-page", move || {
                let page = with_session(&net, |s| s.messages(&name, PAGE, loaded));
                apply(move |s| s.fetched_page(gen_, name, page.ok()))
            });
            return;
        }
    }

    fn fetched_page(&mut self, gen_: u64, name: String, page: Option<Vec<Message>>) {
        if self.fetch_gen != gen_ {
            return;
        }
        match page {
            None => {
                if name == self.folder {
                    self.has_more = false;
                } else if let Some(ce) = self.cache.get_mut(&name) {
                    ce.has_more = false;
                } else {
                    self.cache.insert(name.clone(), FolderCache::default());
                }
            }
            Some(mut page) => {
                for m in &mut page {
                    m.folder = name.clone();
                }
                let more = page.len() >= PAGE;
                if name == self.folder {
                    let mut existing: HashSet<u32> = self.msgs.iter().map(|m| m.uid).collect();
                    self.msgs.extend(page.into_iter().filter(|m| existing.insert(m.uid)));
                    self.loaded_limit = self.msgs.len();
                    self.has_more = more;
                } else {
                    let ce = self.cache.entry(name.clone()).or_insert_with(|| FolderCache { has_more: true, ..Default::default() });
                    let mut existing: HashSet<u32> = ce.msgs.iter().map(|m| m.uid).collect();
                    ce.msgs.extend(page.into_iter().filter(|m| existing.insert(m.uid)));
                    ce.loaded_limit = ce.msgs.len();
                    ce.has_more = more;
                    ce.sel = first_unread(&ce.msgs);
                }
                self.bg_progress = true;
                self.save_disk_cache();
            }
        }
        self.fetch_step(gen_);
    }

    /// Moves a dragged mailbox to `before` and saves the order (reorderFolder).
    pub fn reorder_folder(&mut self, name: &str, before: usize) {
        if name == SHARED {
            return;
        }
        let Some(from) = self.folders.iter().position(|f| f.name == name) else { return };
        let f = self.folders.remove(from);
        let mut before = if before > from { before - 1 } else { before };
        if before > self.folders.len() {
            before = self.folders.len();
        }
        self.folders.insert(before, f);
        self.acct.folder_order = self.folders.iter().map(|f| f.name.clone()).collect();
        if let Some(i) = self.config.active_index() {
            self.config.accounts[i] = self.acct.clone();
        }
        self.save();
    }

    pub fn folder_label(&self) -> String {
        if self.folder == SHARED {
            return "Shared Mailbox".into();
        }
        self.folders.iter().find(|f| f.name == self.folder).map(|f| f.label.clone()).unwrap_or_else(|| self.folder.clone())
    }

    /// The mailbox of a kind ("archive", "junk", …), or "".
    pub fn folder_name(&self, kind: &str) -> String {
        self.folders.iter().find(|f| f.kind == kind).map(|f| f.name.clone()).unwrap_or_default()
    }

    /// The kind of the open folder.
    pub fn current_kind(&self) -> String {
        if self.folder == FLAGGED {
            return "flagged".into();
        }
        self.folders.iter().find(|f| f.name == self.folder).map(|f| f.kind.clone()).unwrap_or_default()
    }

    pub fn adjust_unread(&mut self, folder: &str, delta: i64) {
        if let Some(f) = self.folders.iter_mut().find(|f| f.name == folder) {
            f.unread = (f.unread + delta).max(0);
        }
    }

    pub fn display_name(&self) -> String {
        if !self.acct.name.is_empty() {
            return self.acct.name.clone();
        }
        match self.acct.email.find('@') {
            Some(i) if i > 0 => self.acct.email[..i].to_string(),
            _ => self.acct.email.clone(),
        }
    }

    /// The shared-mailbox color of an account (accountColor).
    pub fn account_color(&self, email: &str) -> (u8, u8, u8) {
        if let Some(i) = self.config.account_index(email) {
            return ACCOUNT_COLORS[i % ACCOUNT_COLORS.len()];
        }
        let mut h: i64 = 0;
        for c in email.chars() {
            h = h.wrapping_mul(31).wrapping_add(c as i64);
        }
        ACCOUNT_COLORS[(h.unsigned_abs() as usize) % ACCOUNT_COLORS.len()]
    }

    // ------------------------------------------------------------- filters ---

    pub fn active_filter_count(&self) -> usize {
        [
            self.filter_flagged,
            self.filter_unread,
            !self.filter_from.trim().is_empty(),
            !self.filter_to.trim().is_empty(),
            !self.filter_date_from.trim().is_empty(),
            !self.filter_date_to.trim().is_empty(),
        ]
        .iter()
        .filter(|b| **b)
        .count()
    }

    pub fn message_passes_filters(&self, m: &Message) -> bool {
        if self.filter_flagged && !m.flagged {
            return false;
        }
        if self.filter_unread && m.read {
            return false;
        }
        let f = self.filter_from.trim().to_lowercase();
        if !f.is_empty() && !format!("{} {}", m.from_name, m.from_addr).to_lowercase().contains(&f) {
            return false;
        }
        let f = self.filter_to.trim().to_lowercase();
        if !f.is_empty() && !m.to.join(" ").to_lowercase().contains(&f) {
            return false;
        }
        let ts = m.timestamp();
        if let Some(t) = parse_filter_date(&self.filter_date_from).and_then(local_midnight)
            && ts.is_none_or(|d| d < t)
        {
            return false;
        }
        if let Some(t) = parse_filter_date(&self.filter_date_to).and_then(|d| d.tomorrow().ok()).and_then(local_midnight)
            && ts.is_some_and(|d| d >= t)
        {
            return false;
        }
        true
    }

    /// The rows the list shows (listPane): filtered, and narrowed by the
    /// search box, whose hits open like search results.
    pub fn list_entries(&self) -> Vec<ListEntry> {
        let q = self.filter_query.trim().to_lowercase();
        self.msgs
            .iter()
            .enumerate()
            .filter(|(_, m)| self.message_passes_filters(m))
            .filter(|(_, m)| q.is_empty() || mail_matches(m, &q))
            .map(|(index, _)| ListEntry { index, ext: !q.is_empty() })
            .collect()
    }

    pub fn clear_filters(&mut self) {
        self.filter_flagged = false;
        self.filter_unread = false;
        self.filter_from.clear();
        self.filter_to.clear();
        self.filter_date_from.clear();
        self.filter_date_to.clear();
        self.filter_date_from_open = false;
        self.filter_date_to_open = false;
    }

    /// Suggestions for the From filter: senders in the list.
    pub fn from_options(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = vec![];
        for m in &self.msgs {
            for v in [&m.from_name, &m.from_addr] {
                let v = v.trim();
                if !v.is_empty() && seen.insert(v.to_string()) {
                    out.push(v.to_string());
                }
            }
        }
        out
    }

    /// Suggestions for the To filter: recipients, or accounts when shared.
    pub fn to_options(&self) -> Vec<String> {
        if self.folder == SHARED {
            return self.config.accounts.iter().map(|a| a.email.clone()).collect();
        }
        let mut seen = HashSet::new();
        let mut out = vec![];
        for m in &self.msgs {
            for v in &m.to {
                let v = v.trim();
                if !v.is_empty() && seen.insert(v.to_string()) {
                    out.push(v.to_string());
                }
            }
        }
        out
    }

    /// Points the date picker at the month of a field's value (focusDateCursor).
    pub fn focus_date_cursor(&mut self, key: &str, value: &str) {
        let d = parse_filter_date(value).unwrap_or_else(|| jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::system()).date());
        self.date_cursor = d.first_of_month().into();
        self.date_cursor_key = key.to_string();
    }

    // ------------------------------------------------------------- reading ---

    /// A list row was clicked (selectMessage).
    pub fn select_message(&mut self, i: usize) {
        let Some(m) = self.msgs.get(i).cloned() else { return };
        self.sel = Some(i);
        self.viewing = None;
        self.show_compose = false;
        self.clear_body();
        if self.folder == SHARED || m.folder.contains('@') {
            self.load_shared_body(m);
        } else {
            self.load_body(m.uid);
        }
    }

    /// Opens a search hit without moving the list (viewMessage).
    pub fn view_message(&mut self, m: Message) {
        self.viewing_folder = m.folder.clone();
        self.viewing_uid = m.uid;
        self.sel = None;
        self.show_compose = false;
        self.clear_body();
        self.body_loading = true;
        self.body_uid = m.uid;
        let shared = self.folder == SHARED || m.folder.contains('@');
        self.viewing = Some(m.clone());
        if shared {
            self.load_shared_body(m);
        } else {
            let mut folder = m.folder.clone();
            if folder.is_empty() {
                folder = self.folder.clone();
            }
            if folder.is_empty() || folder == SHARED {
                folder = "INBOX".into();
            }
            self.load_body_from(&folder, m.uid);
        }
    }

    /// The message the reader shows, where it lives, and its index in the
    /// list (None when opened from search) (currentTarget).
    pub fn current_target(&self) -> Option<(Message, String, u32, Option<usize>)> {
        if let Some(m) = &self.viewing {
            return Some((m.clone(), self.viewing_folder.clone(), self.viewing_uid, None));
        }
        let i = self.sel?;
        let m = self.msgs.get(i)?;
        Some((m.clone(), self.folder.clone(), m.uid, Some(i)))
    }

    /// The message the reader shows.
    pub fn reader_message(&self) -> Option<&Message> {
        self.viewing.as_ref().or_else(|| self.sel.and_then(|i| self.msgs.get(i)))
    }

    fn show_body(&mut self, uid: u32, res: Result<mail::Body, String>) -> Option<mail::Body> {
        self.body_loading = false;
        self.body_seq += 1;
        match res {
            Err(e) => {
                self.body = format!("Could not load this message.\n\n{e}");
                self.body_html.clear();
                None
            }
            Ok(mut b) => {
                if b.plain.trim().is_empty() && b.html.trim().is_empty() {
                    b.plain = "(This message has no text content.)".into();
                }
                self.body = b.plain.clone();
                self.body_html = b.html.clone();
                let _ = uid;
                Some(b)
            }
        }
    }

    /// loadBody: fetches a message of the open folder and marks it read.
    pub fn load_body(&mut self, uid: u32) {
        if !self.connected || uid == 0 {
            return;
        }
        let Some(net) = self.sess.clone() else { return };
        let mut folder = self.folder.clone();
        if folder == FLAGGED
            && let Some(m) = self.msgs.iter().find(|m| m.uid == uid && !m.folder.is_empty())
        {
            folder = m.folder.clone();
        }
        if folder.is_empty() || folder == SHARED || folder == FLAGGED {
            folder = "INBOX".into();
        }
        let was_unread = self.msgs.iter().any(|m| m.uid == uid && !m.read);
        self.body_loading = true;
        self.body_uid = uid;
        self.body.clear();
        self.body_html.clear();
        self.view_as_text = false;
        self.spawn("load-body", move || {
            let res = with_session(&net, |s| {
                let b = s.body(&folder, uid)?;
                s.set_seen(&folder, uid, true)?;
                Ok(b)
            })
            .map_err(|e| e.to_string());
            apply(move |s| {
                if s.body_uid != uid {
                    return;
                }
                let Some(b) = s.show_body(uid, res) else { return };
                for m in s.msgs.iter_mut().filter(|m| m.uid == uid) {
                    m.read = true;
                    m.body = b.plain.clone();
                    m.attachments = b.attachments.clone();
                }
                if was_unread {
                    s.adjust_unread(&folder, -1);
                }
                let email = s.acct.email.clone();
                let key = Message { uid, folder: folder.clone(), ..Default::default() };
                s.cache_update_message_at(&email, &folder, &key, |c| {
                    c.read = true;
                    c.body = b.plain.clone();
                    c.attachments = b.attachments.clone();
                });
                s.save_disk_cache();
            })
        });
    }

    /// loadBodyFrom: shows one message of any folder, leaving the list alone.
    pub fn load_body_from(&mut self, folder: &str, uid: u32) {
        if !self.connected || folder.is_empty() || uid == 0 {
            return;
        }
        let Some(net) = self.sess.clone() else { return };
        let folder = if folder == SHARED || folder == FLAGGED { "INBOX".to_string() } else { folder.to_string() };
        self.body_loading = true;
        self.body_uid = uid;
        self.body.clear();
        self.body_html.clear();
        self.view_as_text = false;
        self.spawn("load-body-from", move || {
            let res = with_session(&net, |s| {
                let b = s.body(&folder, uid)?;
                s.set_seen(&folder, uid, true)?;
                Ok(b)
            })
            .map_err(|e| e.to_string());
            apply(move |s| {
                if s.body_uid != uid {
                    return;
                }
                let Some(b) = s.show_body(uid, res) else { return };
                if s.viewing_uid == uid
                    && let Some(v) = s.viewing.as_mut()
                {
                    v.read = true;
                    v.body = b.plain.clone();
                    v.attachments = b.attachments.clone();
                }
                let email = s.acct.email.clone();
                let key = Message { uid, folder: folder.clone(), ..Default::default() };
                s.cache_update_message_at(&email, &folder, &key, |c| {
                    c.read = true;
                    c.body = b.plain.clone();
                    c.attachments = b.attachments.clone();
                });
                s.save_disk_cache();
            })
        });
    }

    /// loadSharedBody: a shared-mailbox message, over its own account's
    /// short-lived connection.
    pub fn load_shared_body(&mut self, m: Message) {
        self.body_loading = true;
        self.body_uid = m.uid;
        self.body.clear();
        self.body_html.clear();
        self.view_as_text = false;
        let acct = self.config.accounts.iter().find(|a| a.email == m.folder).cloned();
        self.spawn("load-shared-body", move || {
            let res = match acct {
                None => Err("Unknown account.".to_string()),
                Some(acct) => Session::open(&acct).map_err(|e| e.to_string()).and_then(|(mut sess, _)| {
                    let b = sess.body("INBOX", m.uid);
                    if b.is_ok() {
                        let _ = sess.set_seen("INBOX", m.uid, true);
                    }
                    sess.close();
                    b.map_err(|e| e.to_string())
                }),
            };
            apply(move |s| {
                if s.body_uid != m.uid {
                    return;
                }
                let Some(b) = s.show_body(m.uid, res) else { return };
                for x in s.msgs.iter_mut().filter(|x| x.uid == m.uid && x.folder == m.folder) {
                    x.read = true;
                    x.body = b.plain.clone();
                    x.attachments = b.attachments.clone();
                }
                s.cache_update_message_at(&m.folder, "INBOX", &m, |c| {
                    c.read = true;
                    c.body = b.plain.clone();
                    c.attachments = b.attachments.clone();
                });
                s.save_disk_cache();
            })
        });
    }

    /// Fetches an attachment's bytes, then hands them to `done` on the UI
    /// thread (previewAttachment / downloadAttachment do the rest).
    pub fn fetch_attachment(
        &mut self,
        m: &Message,
        att: &core::Attachment,
        done: impl FnOnce(&mut State, Result<Vec<u8>, String>) + Send + 'static,
    ) {
        let att = att.clone();
        let uid = m.uid;
        if self.folder == SHARED || m.folder.contains('@') {
            let acct = self.config.accounts.iter().find(|a| a.email == m.folder).cloned();
            self.spawn("attachment", move || {
                let res = match acct {
                    None => Err("Unknown account.".to_string()),
                    Some(acct) => Session::open(&acct).map_err(|e| e.to_string()).and_then(|(mut sess, _)| {
                        let r = sess.attachment("INBOX", uid, &att);
                        sess.close();
                        r.map_err(|e| e.to_string())
                    }),
                };
                apply(move |s| done(s, res))
            });
            return;
        }
        let (_, folder) = self.message_cache_key(m);
        let Some(net) = self.sess.clone() else {
            done(self, Err("not connected".into()));
            return;
        };
        self.spawn("attachment", move || {
            let res = with_session(&net, |s| s.attachment(&folder, uid, &att)).map_err(|e| e.to_string());
            apply(move |s| done(s, res))
        });
    }

    // ------------------------------------------------------------- actions ---

    /// Read or unread from the list's menu (setMessageSeen).
    pub fn set_message_seen(&mut self, i: usize, seen: bool) {
        let folder_now = self.folder.clone();
        let Some(m) = self.msgs.get_mut(i) else { return };
        if m.read == seen {
            return;
        }
        m.read = seen;
        let msg = m.clone();
        let (email, folder) = self.message_cache_key(&msg);
        self.adjust_unread(&folder_now, if seen { -1 } else { 1 });
        let net = self.sess.clone();
        self.spawn("set-seen", move || {
            if let Some(net) = net {
                let _ = with_session(&net, |s| s.set_seen(&folder, msg.uid, seen));
            }
            apply(move |s| {
                s.cache_update_message_at(&email, &folder, &msg, |c| c.read = seen);
                s.save_disk_cache();
            })
        });
    }

    #[allow(dead_code)] // wave 3
    pub fn set_selected_seen(&mut self, seen: bool) {
        if let Some(i) = self.sel {
            self.set_message_seen(i, seen);
        }
    }

    /// toggleFlag. In the Flagged view an unflagged message leaves the list.
    pub fn toggle_flag(&mut self, i: usize) {
        let Some(m) = self.msgs.get_mut(i) else { return };
        m.flagged = !m.flagged;
        let flagged = m.flagged;
        let mut msg = m.clone();
        let (email, folder) = self.message_cache_key(&msg);
        if self.folder == FLAGGED && !flagged {
            self.msgs.remove(i);
            match self.sel {
                Some(s) if s == i => {
                    self.sel = if i < self.msgs.len() { Some(i) } else { self.msgs.len().checked_sub(1) };
                    self.clear_body();
                }
                Some(s) if s > i => self.sel = Some(s - 1),
                _ => {}
            }
        }
        let net = self.sess.clone();
        self.spawn("set-flagged", move || {
            if let Some(net) = net {
                let _ = with_session(&net, |s| s.set_flagged(&folder, msg.uid, flagged));
            }
            apply(move |s| {
                s.cache_update_message_at(&email, &folder, &msg, |c| c.flagged = flagged);
                if flagged {
                    msg.folder = folder.clone();
                    s.cache_add_to_flagged(&email, msg);
                } else {
                    s.cache_remove_from_flagged(&email, &msg);
                }
                s.save_disk_cache();
            })
        });
    }

    /// Takes the shown message out of the list for a move or delete, and
    /// returns what the network step needs.
    fn take_current(&mut self) -> Option<(Message, String, u32, String, String, String)> {
        let (m, folder, uid, index) = self.current_target()?;
        let (email, from) = self.message_cache_key(&m);
        let net_folder = if self.folder == FLAGGED { from.clone() } else { folder.clone() };
        match index {
            Some(i) => {
                self.msgs.remove(i);
                if self.sel.is_some_and(|s| s >= self.msgs.len()) {
                    self.sel = self.msgs.len().checked_sub(1);
                }
            }
            None => self.viewing = None,
        }
        self.clear_body();
        self.show_compose = false;
        Some((m, folder, uid, email, from, net_folder))
    }

    /// The UID of the message that is shown next, after a removal.
    fn next_uid(&self) -> u32 {
        if self.viewing.is_some() {
            return 0;
        }
        self.sel.and_then(|i| self.msgs.get(i)).map(|m| m.uid).unwrap_or(0)
    }

    /// Moves the shown message to the folder of `kind`, or to INBOX
    /// (archiveSelected, moveToJunkSelected, moveToInboxSelected).
    pub fn move_selected(&mut self, kind: &str) {
        if self.current_target().is_none() || self.sess.is_none() {
            return;
        }
        let dest = if kind == "inbox" { "INBOX".to_string() } else { self.folder_name(kind) };
        if dest.is_empty() {
            self.err_msg = format!("No {} folder found.", mail::kind_label(kind));
            return;
        }
        let Some((m, folder, uid, email, from, net_folder)) = self.take_current() else { return };
        let next = self.next_uid();
        let net = self.sess.clone().expect("checked above");
        self.spawn("move", move || {
            let res = with_session(&net, |s| s.move_message(&net_folder, uid, &dest)).map_err(|e| e.to_string());
            apply(move |s| s.finish_move(res, m, &folder, &email, &from, &dest, next))
        });
    }

    pub fn archive_selected(&mut self) {
        self.move_selected("archive");
    }
    pub fn move_to_junk_selected(&mut self) {
        self.move_selected("junk");
    }
    pub fn move_to_inbox_selected(&mut self) {
        self.move_selected("inbox");
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_move(&mut self, res: Result<u32, String>, mut m: Message, folder: &str, email: &str, from: &str, dest: &str, next: u32) {
        match res {
            Err(e) => {
                self.err_msg = e;
                self.load_folder(folder, true, 0);
            }
            Ok(new_uid) => {
                if new_uid != 0 {
                    m.uid = new_uid;
                }
                self.record_move(email, from, m, dest);
                if next != 0 {
                    self.load_body(next);
                }
            }
        }
    }

    /// deleteSelected: to Trash, or gone for good when already there.
    pub fn delete_selected(&mut self) {
        if self.current_target().is_none() || self.sess.is_none() {
            return;
        }
        let Some((m, folder, uid, email, from, net_folder)) = self.take_current() else { return };
        let mut trash = self.folder_name("trash");
        if trash.eq_ignore_ascii_case(&from) {
            trash.clear();
        }
        if !m.read {
            self.adjust_unread(&folder, -1);
        }
        let next = self.next_uid();
        let net = self.sess.clone().expect("checked above");
        self.spawn("delete", move || {
            let res = with_session(&net, |s| s.delete(&net_folder, uid)).map_err(|e| e.to_string());
            apply(move |s| s.finish_move(res, m, &folder, &email, &from, &trash, next))
        });
    }

    // ------------------------------------------------------------- compose ---

    fn open_compose(&mut self, to: String, subject: String, quote: String) {
        self.show_compose = true;
        self.compose_to = to;
        self.compose_cc.clear();
        self.compose_sub = subject;
        self.compose_body.clear();
        self.compose_quote = quote;
        self.compose_attachments.clear();
        self.compose_err.clear();
        self.compose_seq += 1;
    }

    pub fn start_compose(&mut self) {
        self.open_compose(String::new(), String::new(), String::new());
    }

    pub fn reply(&mut self) {
        let Some((m, ..)) = self.current_target() else { return };
        let quote = mail::reply_quote(&m, &self.body);
        self.open_compose(m.from_addr.clone(), mail::reply_subject(&m.subject), quote);
    }

    pub fn reply_all(&mut self) {
        let Some((m, ..)) = self.current_target() else { return };
        let to = mail::reply_all_recipients(&m, &self.acct.email).join(", ");
        let quote = mail::reply_quote(&m, &self.body);
        self.open_compose(to, mail::reply_subject(&m.subject), quote);
    }

    pub fn forward(&mut self) {
        let Some((m, ..)) = self.current_target() else { return };
        let quote = mail::forward_quote(&m, &self.body);
        self.open_compose(String::new(), mail::forward_subject(&m.subject), quote);
    }

    pub fn close_compose(&mut self) {
        self.show_compose = false;
        self.compose_attachments.clear();
        self.compose_err.clear();
        self.compose_quote.clear();
        self.compose_cc.clear();
    }

    /// addAttachmentPaths: adds files within the size limits.
    pub fn add_attachment_paths(&mut self, paths: &[PathBuf]) {
        for path in paths {
            let Ok(meta) = std::fs::metadata(path) else { continue };
            if meta.is_dir() {
                continue;
            }
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if meta.len() > MAX_ATTACHMENT_SIZE {
                self.compose_err = format!("{name} is too large. The limit is {} per file.", format_bytes(MAX_ATTACHMENT_SIZE));
                continue;
            }
            let total: u64 = self.compose_attachments.iter().map(|a| a.size).sum();
            if total + meta.len() > MAX_ATTACHMENT_TOTAL {
                self.compose_err = format!("Attachments are too large. The limit is {} in total.", format_bytes(MAX_ATTACHMENT_TOTAL));
                break;
            }
            self.compose_attachments.push(ComposeAttachment { path: path.clone(), name, size: meta.len() });
        }
    }

    /// send: builds the message, sends it over SMTP and files it in Sent.
    pub fn send(&mut self, parts: ComposeParts) {
        if self.sending {
            return;
        }
        let to = self.compose_to.trim().to_string();
        let cc = self.compose_cc.trim().to_string();
        let sub = self.compose_sub.trim().to_string();
        let acct = self.acct.clone();
        let atts = self.compose_attachments.clone();
        let mut recipients = to.clone();
        if !cc.is_empty() {
            if !recipients.is_empty() {
                recipients.push_str(", ");
            }
            recipients.push_str(&cc);
        }
        let sent_to = if to.is_empty() { cc.clone() } else { to.clone() };
        let net = self.sess.clone();
        let sent = if net.is_some() { self.folder_name("sent") } else { String::new() };
        self.sending = true;
        self.compose_err.clear();
        self.spawn("send", move || {
            let res = read_outgoing_attachments(&atts).and_then(|outgoing| {
                let raw = if parts.html.is_empty() {
                    mail::build_message(&acct, &to, &cc, &sub, &parts.plain, &outgoing)
                } else {
                    mail::build_rich_message(&acct, &to, &cc, &sub, &parts.plain, &parts.html, &parts.inline, &parts.inline_types, &outgoing)
                };
                mail::send(&acct, &recipients, &raw).map_err(|e| e.to_string())?;
                if let Some(net) = &net
                    && !sent.is_empty()
                {
                    let _ = with_session(net, |s| s.append(&sent, &raw));
                }
                Ok(())
            });
            apply(move |s| {
                s.sending = false;
                match res {
                    Err(e) => s.compose_err = e,
                    Ok(()) => {
                        s.show_compose = false;
                        s.compose_to.clear();
                        s.compose_cc.clear();
                        s.compose_sub.clear();
                        s.compose_body.clear();
                        s.compose_quote.clear();
                        s.compose_attachments.clear();
                        s.note = format!("Message sent to {sent_to}");
                    }
                }
            })
        });
    }

    // --------------------------------------------------------------- cache ---

    /// messageCacheKey: the account and real folder a listed message is in.
    pub fn message_cache_key(&self, m: &Message) -> (String, String) {
        core::message_cache_key(&self.acct.email, &self.folder, m)
    }

    /// cacheUpdateMessageAt: every cached copy after a flag or read change.
    pub fn cache_update_message_at(&mut self, email: &str, folder: &str, m: &Message, f: impl Fn(&mut Message)) {
        if email.is_empty() || folder.is_empty() {
            return;
        }
        self.cache_file.update_at(email, folder, m.uid, &f);
        if email == self.acct.email {
            if let Some(ce) = self.cache.get_mut(folder) {
                core::update_cached_message(&mut ce.msgs, m.uid, folder, &f);
            }
            if let Some(ce) = self.cache.get_mut(FLAGGED) {
                core::update_cached_message(&mut ce.msgs, m.uid, &m.folder, &f);
                if folder != m.folder {
                    core::update_cached_message(&mut ce.msgs, m.uid, folder, &f);
                }
            }
        }
        if let Some(ce) = self.cache.get_mut(SHARED) {
            core::update_cached_message(&mut ce.msgs, m.uid, email, &f);
        }
    }

    /// cacheRemoveMessageAt.
    pub fn cache_remove_message_at(&mut self, email: &str, folder: &str, m: &Message) {
        if email.is_empty() || folder.is_empty() {
            return;
        }
        self.cache_file.remove_at(email, folder, m.uid);
        if email == self.acct.email {
            if let Some(ce) = self.cache.get_mut(folder) {
                core::remove_cached_message(&mut ce.msgs, m.uid, folder);
                ce.loaded_limit = ce.msgs.len();
            }
            if let Some(ce) = self.cache.get_mut(FLAGGED) {
                core::remove_cached_message(&mut ce.msgs, m.uid, &m.folder);
                if folder != m.folder {
                    core::remove_cached_message(&mut ce.msgs, m.uid, folder);
                }
                ce.loaded_limit = ce.msgs.len();
            }
        }
        if let Some(ce) = self.cache.get_mut(SHARED) {
            core::remove_cached_message(&mut ce.msgs, m.uid, email);
            ce.loaded_limit = ce.msgs.len();
        }
    }

    /// cacheAddMessageAt.
    pub fn cache_add_message_at(&mut self, email: &str, folder: &str, mut m: Message) {
        if email.is_empty() || folder.is_empty() {
            return;
        }
        m.folder = folder.to_string();
        self.cache_file.add_at(email, folder, m.clone());
        if email == self.acct.email
            && let Some(ce) = self.cache.get_mut(folder)
        {
            core::add_cached_message(&mut ce.msgs, m.clone());
            ce.loaded_limit = ce.msgs.len();
        }
        if folder == "INBOX"
            && let Some(ce) = self.cache.get_mut(SHARED)
        {
            core::add_cached_message(&mut ce.msgs, Message { folder: email.to_string(), ..m.clone() });
            ce.loaded_limit = ce.msgs.len();
        }
        if m.flagged
            && email == self.acct.email
            && let Some(ce) = self.cache.get_mut(FLAGGED)
        {
            core::add_cached_message(&mut ce.msgs, m);
            ce.loaded_limit = ce.msgs.len();
        }
    }

    fn cache_add_to_flagged(&mut self, email: &str, m: Message) {
        if email != self.acct.email {
            return;
        }
        if let Some(ce) = self.cache.get_mut(FLAGGED) {
            core::add_cached_message(&mut ce.msgs, m);
            ce.loaded_limit = ce.msgs.len();
        }
    }

    fn cache_remove_from_flagged(&mut self, email: &str, m: &Message) {
        if email != self.acct.email {
            return;
        }
        if let Some(ce) = self.cache.get_mut(FLAGGED) {
            core::remove_cached_message(&mut ce.msgs, m.uid, &m.folder);
            ce.loaded_limit = ce.msgs.len();
        }
    }

    /// recordMove: out of `from`, into `to` (none for a permanent delete).
    pub fn record_move(&mut self, email: &str, from: &str, mut m: Message, to: &str) {
        self.cache_remove_message_at(email, from, &m);
        if !to.is_empty() {
            m.folder = to.to_string();
            self.cache_add_message_at(email, to, m);
        }
        self.save_disk_cache();
    }

    // ----------------------------------------------------------- appearance ---

    #[allow(dead_code)] // wave 3
    pub fn theme_label(&self) -> String {
        let id = &self.config.theme.theme;
        if id.is_empty() || id == "system" {
            return "System".into();
        }
        if let Some(ct) = custom_theme_by_id(&self.config.custom_themes, id)
            && !ct.name.trim().is_empty()
        {
            return ct.name.trim().to_string();
        }
        theme::theme_by_id(id).name
    }

    pub fn set_theme(&mut self, id: &str) {
        self.config.theme.theme = id.to_string();
        self.save();
    }

    #[allow(dead_code)] // wave 3
    pub fn set_accent(&mut self, id: &str) {
        self.config.theme.accent = id.to_string();
        self.save();
    }

    pub fn set_material(&mut self, material: &str) {
        self.config.theme.material = material.to_string();
        self.save();
    }

    pub fn set_debug(&mut self, on: bool) {
        self.config.theme.debug = on;
        self.save();
    }

    pub fn set_shared_mailbox(&mut self, on: bool) {
        self.config.shared_mailbox = on;
        self.save();
    }

    /// toggleLightDark.
    pub fn toggle_light_dark(&mut self) {
        let dark = self.palette().dark;
        self.config.theme.theme = if dark { "daylight" } else { "nocturne" }.into();
        self.save();
    }

    /// copyTheme: a custom copy of a custom or built-in theme, made current.
    pub fn copy_theme(&mut self, id: &str) {
        if let Some(ct) = custom_theme_by_id(&self.config.custom_themes, id).cloned() {
            let cp = core::CustomTheme { id: new_id("theme"), name: self.copy_theme_name(&ct.name), ..ct };
            self.config.custom_themes.push(cp.clone());
            self.set_theme(&cp.id);
            return;
        }
        if !is_preset_theme(id) {
            return;
        }
        let base = theme::theme_by_id(id);
        let mut cp = core::CustomTheme { id: new_id("theme"), name: self.copy_theme_name(&base.name), base: base.id.clone(), ..Default::default() };
        let actual = theme::resolve_palette(&ThemeSettings { theme: id.into(), ..Default::default() }, self.system_dark, &self.config.custom_themes);
        if actual.accent.a != 0 {
            cp.accent = actual.accent.to_hex();
        }
        self.config.custom_themes.push(cp.clone());
        self.set_theme(&cp.id);
    }

    /// copyThemeName: "Name copy", "Name copy 2", …
    pub fn copy_theme_name(&self, base: &str) -> String {
        let mut base = base.trim().to_string();
        if base.is_empty() {
            base = "Theme".into();
        }
        if let Some(idx) = base.to_lowercase().rfind(" copy")
            && idx > 0
        {
            let tail = base[idx + 5..].trim();
            if tail.is_empty() || tail.chars().all(|c| c.is_ascii_digit()) {
                base = base[..idx].trim().to_string();
            }
        }
        let norm = |s: &str| s.trim().to_lowercase();
        let used: HashSet<String> = self.config.custom_themes.iter().map(|t| norm(&t.name)).collect();
        let name = format!("{base} copy");
        if !used.contains(&norm(&name)) {
            return name;
        }
        (2..).map(|i| format!("{base} copy {i}")).find(|n| !used.contains(&norm(n))).unwrap_or_default()
    }

    pub fn delete_custom_theme(&mut self, id: &str) {
        self.config.custom_themes.retain(|t| t.id != id);
        if self.config.theme.theme == id {
            self.config.theme.theme = "system".into();
        }
        self.save();
    }

    // --------------------------------------------------------- confirmation ---

    pub fn open_confirm(&mut self, title: &str, info: &str, run: impl FnOnce(&mut State) + 'static) {
        self.open_confirm_action(title, info, "Delete", "trash", run);
    }

    pub fn open_confirm_action(&mut self, title: &str, info: &str, action: &str, icon: &'static str, run: impl FnOnce(&mut State) + 'static) {
        self.confirm = Some(Confirm { title: title.into(), info: info.into(), action: action.into(), icon, run: Box::new(run) });
    }

    pub fn run_confirm(&mut self) {
        if let Some(c) = self.confirm.take() {
            (c.run)(self);
        }
    }

    // ------------------------------------------------------ command palette ---

    pub fn open_palette(&mut self) {
        self.search_open = true;
        self.search_query.clear();
        self.search_theme_mode = false;
    }

    /// Closes the palette, undoing a theme preview.
    pub fn close_palette(&mut self) {
        self.end_theme_preview();
        self.search_open = false;
        self.search_query.clear();
        self.search_theme_mode = false;
    }

    fn end_theme_preview(&mut self) {
        if !self.theme_preview_last.is_empty() {
            self.config.theme.theme = self.theme_preview_base.clone();
            self.theme_preview_last.clear();
        }
    }

    /// Shows a theme while the pointer is on its row.
    pub fn preview_theme(&mut self, id: &str) {
        if self.search_theme_mode && !id.is_empty() && self.theme_preview_last != id {
            self.theme_preview_last = id.to_string();
            self.config.theme.theme = id.to_string();
        }
    }

    /// The rows the palette lists for the typed query.
    pub fn palette_rows(&self) -> Vec<PaletteRow> {
        let q = self.search_query.trim().to_lowercase();
        let row = |label: &str, hint: &'static str, icon: &'static str, cmd: Command| PaletteRow { label: label.into(), hint, icon, cmd };
        if self.search_theme_mode {
            let mut out = vec![];
            if q.is_empty() || "back".contains(&q) {
                out.push(row("Back", "Return to commands", "chevron-left", Command::Back));
            }
            let mut themes = vec![row("System", "Follow desktop light/dark", "palette", Command::Theme("system".into()))];
            for tp in theme::theme_presets() {
                themes.push(row(&tp.name, "Built-in theme", "palette", Command::Theme(tp.id.clone())));
            }
            for ct in &self.config.custom_themes {
                let name = if ct.name.is_empty() { "Custom theme" } else { &ct.name };
                themes.push(row(name, "Custom theme", "palette", Command::Theme(ct.id.clone())));
            }
            out.extend(themes.into_iter().filter(|r| q.is_empty() || r.label.to_lowercase().contains(&q)));
            return out;
        }
        [
            row("Compose new mail", "Open the compose window", "pen", Command::Compose),
            row("Open settings", "Appearance and accounts", "settings", Command::Settings),
            row("Manage accounts", "Switch, sign out or remove accounts", "user", Command::Accounts),
            row("Switch theme", "Choose from available themes", "palette", Command::SwitchTheme),
            row("Toggle light / dark", "Switch between dark and light", "palette", Command::ToggleLightDark),
            // Go names "folder" here, which its icon() lacks: it draws the mail icon.
            row("Toggle sidebar", "Show or hide the sidebar", "mail", Command::ToggleSidebar),
            row("Refresh", "Reload the current folder", "refresh", Command::Refresh),
        ]
        .into_iter()
        .filter(|r| q.is_empty() || format!("{} {}", r.label, r.hint).to_lowercase().contains(&q))
        .collect()
    }

    /// Runs a palette row's state part; window work (settings, sidebar) is
    /// the view's. Returns whether the palette stays open.
    pub fn run_palette(&mut self, cmd: &Command) -> bool {
        match cmd {
            Command::Back => {
                self.end_theme_preview();
                self.search_theme_mode = false;
                self.search_query.clear();
                return true;
            }
            Command::SwitchTheme => {
                self.search_theme_mode = true;
                self.search_query.clear();
                self.theme_preview_base = self.config.theme.theme.clone();
                self.theme_preview_last.clear();
                return true;
            }
            Command::Theme(id) => {
                self.theme_preview_last.clear();
                self.theme_preview_base.clear();
                self.set_theme(id);
            }
            Command::Compose => self.start_compose(),
            Command::ToggleLightDark => self.toggle_light_dark(),
            Command::Refresh => self.refresh(),
            Command::ToggleSidebar => self.sidebar_collapsed = !self.sidebar_collapsed,
            Command::Settings | Command::Accounts => {}
        }
        self.search_open = false;
        self.search_query.clear();
        self.search_theme_mode = false;
        false
    }
}

/// readOutgoingAttachments: the chosen files' bytes, within the limits.
fn read_outgoing_attachments(atts: &[ComposeAttachment]) -> Result<Vec<OutgoingAttachment>, String> {
    let mut out = vec![];
    let mut total = 0u64;
    for att in atts {
        let data = std::fs::read(&att.path).map_err(|e| format!("cannot read {}: {e}", att.name))?;
        if data.len() as u64 > MAX_ATTACHMENT_SIZE {
            return Err(format!("{} is too large. The limit is {} per file.", att.name, format_bytes(MAX_ATTACHMENT_SIZE)));
        }
        total += data.len() as u64;
        if total > MAX_ATTACHMENT_TOTAL {
            return Err(format!("Attachments are too large. The limit is {} in total.", format_bytes(MAX_ATTACHMENT_TOTAL)));
        }
        out.push(OutgoingAttachment { name: att.name.clone(), mime_type: mime_by_extension(&att.name), data });
    }
    Ok(out)
}

/// The common types Go's mime.TypeByExtension knows on Windows.
#[allow(dead_code)] // wave 3
pub fn mime_by_extension(name: &str) -> String {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "txt" => "text/plain; charset=utf-8",
        "htm" | "html" => "text/html; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "json" => "application/json",
        "xml" => "text/xml; charset=utf-8",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        _ => "",
    }
    .to_string()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn test_state() -> State {
        let dir = std::env::temp_dir().join(format!("oxidemail-state-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(&dir, dir.join("config.json"), dir.join("cache.json"));
        State::new(store, core::default_config())
    }

    fn msg(uid: u32, folder: &str, read: bool) -> Message {
        Message { uid, folder: folder.into(), read, subject: format!("m{uid}"), ..Default::default() }
    }

    fn folder(name: &str, kind: &str) -> Folder {
        Folder { name: name.into(), label: name.into(), kind: kind.into(), unread: 0 }
    }

    #[test]
    fn folders_follow_saved_order_or_kind() {
        let fs = vec![folder("Work", "folder"), folder("Sent", "sent"), folder("INBOX", "inbox")];
        let out = order_folders(fs.clone(), &[]);
        assert_eq!(out.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["INBOX", "Sent", "FLAGGED", "Work"]);
        let order: Vec<String> = ["Work", "INBOX", "Sent"].iter().map(|s| s.to_string()).collect();
        let out = order_folders(fs, &order);
        assert_eq!(out.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Work", "INBOX", "Sent", "FLAGGED"]);
    }

    #[test]
    fn merge_puts_new_mail_on_top() {
        let cur = vec![msg(5, "INBOX", true), msg(4, "INBOX", false)];
        let fresh = vec![msg(7, "INBOX", false), msg(5, "INBOX", false), msg(4, "INBOX", false)];
        let r = merge_new_messages(cur, &fresh, Some(1));
        assert!(r.changed);
        assert_eq!(r.added, 1);
        assert_eq!(r.unread_delta, 2);
        assert_eq!(r.msgs.iter().map(|m| m.uid).collect::<Vec<_>>(), [7, 5, 4]);
        assert_eq!(r.sel, Some(2));
        let same = merge_new_messages(r.msgs.clone(), &fresh, Some(0));
        assert!(!same.changed);
    }

    #[test]
    fn first_unread_and_helpers() {
        assert_eq!(first_unread(&[]), None);
        assert_eq!(first_unread(&[msg(1, "", true), msg(2, "", false)]), Some(1));
        assert_eq!(first_unread(&[msg(1, "", true)]), Some(0));
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(3 << 20), "3.0 MB");
        assert_eq!(guess_provider("a@gmail.com").unwrap().name, "Gmail");
        assert_eq!(guess_provider("a@sub.yahoo.com").unwrap().name, "Yahoo");
        assert!(guess_provider("a@example.org").is_none());
        assert!(validate_account(&Account { email: "x".into(), ..Default::default() }).is_err());
        assert_eq!(account_name(&Account { email: "sam@x.y".into(), ..Default::default() }), "sam");
    }

    #[test]
    fn connect_validates_and_fills_presets() {
        let mut s = test_state();
        s.form = Account { email: " me@gmail.com ".into(), ..Default::default() };
        s.connect();
        assert_eq!(s.form.imap_host, "imap.gmail.com");
        assert!(s.setup_err.contains("password"));
        assert!(s.jobs.is_empty());
    }

    #[test]
    fn filters_and_search() {
        let mut s = test_state();
        s.msgs = vec![
            Message { from_name: "Alice".into(), flagged: true, ..msg(1, "INBOX", true) },
            Message { from_name: "Bob".into(), date: "2024-03-02T10:00:00Z".into(), ..msg(2, "INBOX", false) },
        ];
        assert_eq!(s.list_entries().len(), 2);
        s.filter_flagged = true;
        assert_eq!(s.list_entries(), [ListEntry { index: 0, ext: false }]);
        s.clear_filters();
        s.filter_unread = true;
        assert_eq!(s.list_entries()[0].index, 1);
        assert_eq!(s.active_filter_count(), 1);
        s.clear_filters();
        s.filter_query = "bob".into();
        assert_eq!(s.list_entries(), [ListEntry { index: 1, ext: true }]);
        s.filter_query.clear();
        s.filter_date_from = "2024-01-01".into();
        s.filter_date_to = "2024-12-31".into();
        assert_eq!(s.list_entries().iter().map(|e| e.index).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn folder_cache_switch_and_reorder() {
        let mut s = test_state();
        s.connected = true;
        s.folders = vec![folder("INBOX", "inbox"), folder("Archive", "archive"), folder("Work", "folder")];
        s.msgs = vec![msg(1, "INBOX", true)];
        s.sel = Some(0);
        s.cache.insert("Archive".into(), FolderCache { msgs: vec![msg(9, "Archive", true)], sel: Some(0), ..Default::default() });
        s.select_folder("Archive");
        assert_eq!(s.folder, "Archive");
        assert_eq!(s.msgs[0].uid, 9);
        assert_eq!(s.cache["INBOX"].msgs[0].uid, 1);
        s.reorder_folder("Work", 0);
        assert_eq!(s.folders[0].name, "Work");
        assert_eq!(s.acct.folder_order, ["Work", "INBOX", "Archive"]);
        assert_eq!(s.folder_name("archive"), "Archive");
    }

    #[test]
    fn flag_toggle_leaves_flagged_view() {
        let mut s = test_state();
        s.folder = FLAGGED.into();
        s.msgs = vec![Message { flagged: true, ..msg(1, "INBOX", true) }, Message { flagged: true, ..msg(2, "Work", true) }];
        s.sel = Some(1);
        s.toggle_flag(0);
        assert_eq!(s.msgs.len(), 1);
        assert_eq!(s.sel, Some(0));
        s.run_jobs_blocking();
    }

    #[test]
    fn record_move_updates_caches() {
        let mut s = test_state();
        s.acct.email = "me@x.y".into();
        s.cache_file.add_at("me@x.y", "INBOX", msg(3, "INBOX", true));
        s.cache.insert("Archive".into(), FolderCache::default());
        s.record_move("me@x.y", "INBOX", msg(3, "INBOX", true), "Archive");
        assert!(s.cache_file.folder("me@x.y", "INBOX").unwrap().is_empty());
        assert_eq!(s.cache_file.folder("me@x.y", "Archive").unwrap()[0].folder, "Archive");
        assert_eq!(s.cache["Archive"].msgs.len(), 1);
        s.run_jobs_blocking();
        assert!(s.store.cache_size() > 0);
    }

    #[test]
    fn reply_builds_draft() {
        let mut s = test_state();
        s.acct.email = "me@x".into();
        s.msgs = vec![Message { from_addr: "a@x".into(), to: vec!["me@x".into(), "b@x".into()], ..msg(1, "INBOX", true) }];
        s.sel = Some(0);
        s.body = "hello".into();
        s.reply_all();
        assert!(s.show_compose);
        assert_eq!(s.compose_to, "a@x, b@x");
        assert_eq!(s.compose_sub, "Re: m1");
        assert!(s.compose_quote.ends_with("wrote:\nhello"));
        s.forward();
        assert_eq!(s.compose_to, "");
        assert!(s.compose_quote.contains("Forwarded message"));
    }

    #[test]
    fn accounts_logout_and_delete() {
        let mut s = test_state();
        s.config.accounts = vec![
            Account { email: "a@x".into(), password: "p".into(), ..Default::default() },
            Account { email: "b@x".into(), password: "q".into(), ..Default::default() },
        ];
        s.config.active = 1;
        s.acct = s.config.accounts[1].clone();
        s.connected = true;
        s.logout_account("b@x");
        assert!(!s.connected);
        assert_eq!(s.form.email, "b@x");
        assert!(s.config.accounts[1].password.is_empty());
        s.delete_account("a@x");
        assert_eq!(s.config.accounts.len(), 1);
        assert_eq!(s.config.active, 0);
        s.run_jobs_blocking();
    }

    #[test]
    fn palette_theme_preview_reverts() {
        let mut s = test_state();
        s.open_palette();
        assert_eq!(s.palette_rows().len(), 7);
        s.search_query = "theme".into();
        assert_eq!(s.palette_rows().len(), 1);
        assert!(s.run_palette(&Command::SwitchTheme));
        s.preview_theme("daylight");
        assert_eq!(s.config.theme.theme, "daylight");
        s.close_palette();
        assert_eq!(s.config.theme.theme, "nocturne");
    }

    #[test]
    fn theme_copies_get_unique_names() {
        let mut s = test_state();
        s.copy_theme("nocturne");
        let first = s.config.custom_themes[0].name.clone();
        s.copy_theme("nocturne");
        assert_eq!(s.config.custom_themes[1].name, format!("{first} 2"));
        let id = s.config.custom_themes[1].id.clone();
        assert_eq!(s.config.theme.theme, id);
        s.delete_custom_theme(&id);
        assert_eq!(s.config.theme.theme, "system");
    }
}
