//! App state and every action that changes it. This is the Go `app` struct
//! (app.go, plus the state halves of the ui_*.go files) minus the UI: views
//! read it and call these methods, and tests drive it without a window.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::core::{
    self, Certificate, Collection, CustomGradientPoint, CustomTheme, Data, Environment, History, KV, Request, SendJob,
    SendResult, Settings, Store, Workspace,
};
use crate::theme::{self, Palette};

pub type Confirm = Box<dyn FnOnce(&mut State)>;

/// The HTTP methods the method menu offers, in order.
pub const HTTP_METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
/// The body types the body tab offers: (key, label).
pub const BODY_TYPES: [(&str, &str); 4] = [("none", "None"), ("json", "JSON"), ("text", "Text"), ("xml", "XML")];
/// The request editor's tabs, by `State::req_tab`.
pub const REQUEST_TABS: [&str; 5] = ["Params", "Headers", "Body", "Auth", "Options"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Request,
    Collections,
    Environments,
    Workspaces,
    History,
}

impl Page {
    /// The header title and icon of a secondary page (pageMeta).
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Page::Collections => ("Collections", "folder"),
            Page::Environments => ("Environments", "environment"),
            Page::Workspaces => ("Workspaces", "workspace"),
            Page::History => ("History", "history"),
            Page::Request => ("", ""),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modal {
    None,
    NewWorkspace,
    RenameWorkspace,
    /// New top-level collection.
    Collection,
    /// New folder inside `modal_parent`.
    Folder,
    RenameCollection,
    /// Authorization of collection `modal_target`; type in `modal_auth`,
    /// bearer/username/password in input1/input2/input3.
    CollectionAuth,
    RenameRequest,
    /// New environment.
    Env,
    /// Import of `pending_cert_path`: password input1, host input2, name input3.
    CertImport,
    /// Password test of certificate `modal_target`: password input1.
    CertTest,
    Confirm,
    Palette,
}

/// Which key/value list of a request an edit is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KvList {
    Query,
    Headers,
}

/// Which part of a key/value row an edit is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KvEdit {
    Key(String),
    Value(String),
    Enabled(bool),
    Secret(bool),
}

/// A request field the editor writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReqField {
    Name(String),
    Method(String),
    /// Also refills the Params tab from the URL's query.
    Url(String),
    BodyType(String),
    Body(String),
    AuthType(String),
    Bearer(String),
    Username(String),
    Password(String),
    Description(String),
}

/// What a sidebar or collections-page drag carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeDrag {
    Request { col: String, req: String },
    Collection(String),
}

/// What a command palette row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    NewRequest,
    Page(Page),
    /// Opens the settings window on a tab.
    Settings(&'static str),
    SwitchTheme,
    ToggleDark,
    ImportPfx,
    /// Theme mode: back to the command list.
    Back,
    /// Theme mode: choose this theme.
    Theme(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub label: String,
    pub hint: String,
    pub icon: &'static str,
    pub cmd: Command,
}

pub struct Toast {
    pub title: String,
    pub description: String,
    pub kind: &'static str,
    pub born: std::time::Instant,
}

pub struct State {
    pub store: Store,
    pub data: Data,
    pub page: Page,
    pub system_dark: bool,
    pub sidebar_collapsed: bool,
    pub sidebar_w: f32,
    /// The request editor's share of the request page, in percent.
    pub split: f32,
    /// The request editor tab (REQUEST_TABS) and response tab (0 body, 1 headers).
    pub req_tab: usize,
    pub resp_tab: usize,
    pub env_open: bool,
    pub ws_open: bool,
    /// Collapsed collections and folders in the sidebar tree.
    pub collapsed: HashSet<String>,

    // Sending.
    pub responses: HashMap<String, SendResult>,
    pub sending: HashSet<String>,

    // Environments.
    /// Secret variable IDs whose value is shown.
    pub reveal: HashSet<String>,
    /// A variable followed from a request: its row is marked and focused once.
    pub env_reveal: String,
    pub env_reveal_done: bool,

    // History page filter.
    pub history_filter: String,

    // Modal state. A modal's fields are plain strings bound by the view.
    pub modal: Modal,
    pub modal_title: String,
    pub modal_error: String,
    pub modal_info: String,
    pub modal_target: String,
    pub modal_parent: String,
    pub modal_auth: String,
    pub input1: String,
    pub input2: String,
    pub input3: String,
    pub confirm: Option<Confirm>,

    // Certificate import.
    pub pending_cert_path: PathBuf,
    pub pending_cert_info: Option<Certificate>,
    pub cert_test_ok: bool,

    // Command palette.
    pub search: String,
    pub search_theme_mode: bool,
    pub theme_preview_base: String,
    pub theme_preview_last: String,

    pub toasts: Vec<Toast>,
    /// The open theme editor's draft.
    pub editor: Option<crate::editor::Editor>,
    pub github: crate::connection::Connection,
    last_json: String,
}

pub fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

pub fn count_requests(w: &Workspace) -> usize {
    w.collections.iter().map(|c| c.requests.len()).sum()
}

pub fn quote(s: &str) -> String {
    format!("\u{201c}{s}\u{201d}")
}

fn parse_rfc3339(s: &str) -> Option<jiff::ZonedDateTime> {
    let ts: jiff::Timestamp = s.parse().ok()?;
    let offset = if s.ends_with('Z') || s.ends_with('z') {
        0
    } else {
        let tail = s.get(s.len().checked_sub(6)?..)?;
        let sign = match tail.as_bytes()[0] {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let h: i32 = tail.get(1..3)?.parse().ok()?;
        let m: i32 = tail.get(4..6)?.parse().ok()?;
        sign * (h * 3600 + m * 60)
    };
    let off = jiff::tz::Offset::from_seconds(offset).ok()?;
    Some(ts.to_zoned_datetime(jiff::tz::TimeZone::fixed(off)))
}

/// "2 Jan 2006" for an RFC 3339 time; other text is returned as it is.
pub fn pretty_date(s: &str) -> String {
    match parse_rfc3339(s) {
        Some(z) => z.strftime("%-d %b %Y").to_string(),
        None => s.to_string(),
    }
}

/// "expired", "soon" (within 30 days), "ok", or "" for an unreadable time.
pub fn expiry_state(s: &str) -> &'static str {
    let Ok(t) = s.parse::<jiff::Timestamp>() else { return "" };
    let now = jiff::Timestamp::now();
    if now > t {
        "expired"
    } else if t.as_second() - now.as_second() < 30 * 24 * 3600 {
        "soon"
    } else {
        "ok"
    }
}

/// A history time: the clock for the last day, otherwise date and time.
pub fn pretty_history_time(s: &str) -> String {
    let Some(z) = parse_rfc3339(s) else { return s.to_string() };
    if jiff::Timestamp::now().as_second() - z.timestamp().as_second() < 24 * 3600 {
        z.strftime("%H:%M:%S").to_string()
    } else {
        z.strftime("%-d %b %Y \u{b7} %H:%M").to_string()
    }
}

/// A media type for people (mediaLabel).
pub fn media_label(mt: &str) -> String {
    if mt.is_empty() || mt == "application/octet-stream" { "Binary file".into() } else { mt.into() }
}

pub const SEND_SHORTCUT: &str = "Ctrl \u{21b5}";
pub const SEARCH_SHORTCUT: &str = "Ctrl+Space";

impl State {
    pub fn new(store: Store, data: Data) -> State {
        let github = crate::connection::Connection::load(&store);
        State {
            store,
            data,
            page: Page::Request,
            system_dark: true,
            sidebar_collapsed: false,
            sidebar_w: crate::ui::SIDEBAR_DEFAULT_WIDTH,
            split: 54.0,
            req_tab: 0,
            resp_tab: 0,
            env_open: false,
            ws_open: false,
            collapsed: HashSet::new(),
            responses: HashMap::new(),
            sending: HashSet::new(),
            reveal: HashSet::new(),
            env_reveal: String::new(),
            env_reveal_done: false,
            history_filter: String::new(),
            modal: Modal::None,
            modal_title: String::new(),
            modal_error: String::new(),
            modal_info: String::new(),
            modal_target: String::new(),
            modal_parent: String::new(),
            modal_auth: String::new(),
            input1: String::new(),
            input2: String::new(),
            input3: String::new(),
            confirm: None,
            pending_cert_path: PathBuf::new(),
            pending_cert_info: None,
            cert_test_ok: false,
            search: String::new(),
            search_theme_mode: false,
            theme_preview_base: String::new(),
            theme_preview_last: String::new(),
            toasts: vec![],
            editor: None,
            github,
            last_json: String::new(),
        }
    }

    pub fn palette(&self) -> Palette {
        theme::resolve_palette(&self.data.settings, self.system_dark, &self.data.custom_themes)
    }

    pub fn ws(&self) -> Option<&Workspace> {
        self.data.ws()
    }
    pub fn ws_mut(&mut self) -> Option<&mut Workspace> {
        self.data.ws_mut()
    }

    pub fn save(&mut self) {
        if let Err(e) = self.store.save(&self.data) {
            eprintln!("save failed: {e}");
        }
        self.last_json = serde_json::to_string(&self.data).unwrap_or_default();
    }

    /// Saves when the data changed since the last save. Text edits call this
    /// instead of saving on every key.
    pub fn autosave(&mut self) {
        let now = serde_json::to_string(&self.data).unwrap_or_default();
        if now != self.last_json {
            self.save();
        }
    }

    pub fn toast(&mut self, title: &str, description: &str, kind: &'static str) {
        self.toasts.push(Toast {
            title: title.into(),
            description: description.into(),
            kind,
            born: std::time::Instant::now(),
        });
    }

    pub fn close_popovers(&mut self) {
        self.env_open = false;
        self.ws_open = false;
    }

    pub fn set_page(&mut self, page: Page) {
        self.close_popovers();
        self.page = page;
        self.save();
    }

    // Appearance.

    pub fn set_theme(&mut self, id: &str) {
        self.data.set_theme(id);
        self.save();
    }

    /// Applies a theme without saving, for the palette's live preview.
    pub fn preview_theme(&mut self, id: &str) {
        self.data.settings.theme = id.into();
    }

    pub fn set_accent(&mut self, id: &str) {
        self.data.settings.accent = id.into();
        self.save();
    }

    pub fn set_material(&mut self, material: &str) {
        self.data.set_material(material);
        self.save();
    }

    pub fn delete_custom_theme(&mut self, id: &str) {
        self.data.custom_themes.retain(|t| t.id != id);
        for w in &mut self.data.workspaces {
            if w.theme == id {
                w.theme = "system".into();
            }
        }
        if self.data.settings.theme == id {
            self.data.settings.theme = "system".into();
        }
        self.save();
    }

    /// Duplicates a custom theme, or turns a preset into a custom theme.
    pub fn copy_theme(&mut self, id: &str) -> Option<String> {
        if let Some(ct) = core::custom_theme_by_id(&self.data.custom_themes, id) {
            let mut cp = ct.clone();
            cp.id = core::new_id("theme");
            cp.name = self.copy_theme_name(&ct.name);
            let new_id = cp.id.clone();
            self.data.custom_themes.push(cp);
            self.set_theme(&new_id);
            return Some(new_id);
        }
        if !core::is_preset_theme(id) {
            return None;
        }
        let base = theme::theme_by_id(id);
        let mut cp = CustomTheme {
            id: core::new_id("theme"),
            name: self.copy_theme_name(&base.name),
            base: base.id.clone(),
            background: base.bg.to_hex(),
            gradient: base.has_gradient,
            gradient_opacity: base.gradient_alpha,
            gradient_grain: base.gradient_grain,
            gradient_mode: base.gradient_mode.clone(),
            text_color: "auto".into(),
            ..Default::default()
        };
        for p in &base.gradient {
            cp.gradient_points.push(CustomGradientPoint { color: p.color.to_hex(), x: p.x, y: p.y });
        }
        let actual = theme::resolve_palette(
            &Settings { theme: id.into(), ..Default::default() },
            self.system_dark,
            &self.data.custom_themes,
        );
        if actual.accent.a != 0 {
            cp.accent = actual.accent.to_hex();
        }
        let new_id = cp.id.clone();
        self.data.custom_themes.push(cp);
        self.set_theme(&new_id);
        Some(new_id)
    }

    pub fn copy_theme_name(&self, base: &str) -> String {
        let mut base = base.trim().to_string();
        if base.is_empty() {
            base = "Theme".into();
        }
        if let Some(idx) = base.to_lowercase().rfind(" copy")
            && idx > 0
        {
            let tail = base[idx + 5..].trim();
            if tail.is_empty() || tail.bytes().all(|c| c.is_ascii_digit()) {
                base = base[..idx].trim().to_string();
            }
        }
        let norm = |s: &str| s.trim().to_lowercase();
        let used: Vec<String> = self.data.custom_themes.iter().map(|t| norm(&t.name)).collect();
        let name = format!("{base} copy");
        if !used.contains(&norm(&name)) {
            return name;
        }
        (2..).map(|i| format!("{base} copy {i}")).find(|n| !used.contains(&norm(n))).unwrap()
    }

    // Workspaces.

    pub fn switch_workspace(&mut self, id: &str) {
        if !self.data.switch_workspace(id) {
            return;
        }
        self.close_popovers();
        self.page = Page::Request;
        self.modal = Modal::None;
        self.save();
    }

    pub fn new_workspace(&mut self, name: &str) {
        self.data.new_workspace(name);
        self.close_popovers();
        self.page = Page::Request;
        self.modal = Modal::None;
        self.save();
    }

    pub fn rename_workspace(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(w) = self.data.workspaces.iter_mut().find(|w| w.id == id) {
            w.name = name.into();
        }
        self.save();
    }

    pub fn delete_workspace(&mut self, id: &str) {
        if self.data.workspaces.len() <= 1 {
            return;
        }
        if self.data.delete_workspace(id) {
            self.save();
        }
    }

    // Requests and tabs.

    /// The open request and the collection holding it.
    pub fn active_request(&self) -> Option<(&Request, &Collection)> {
        let w = self.ws()?;
        if w.active_tab.is_empty() {
            return None;
        }
        w.request(&w.active_tab)
    }

    pub fn active_id(&self) -> Option<String> {
        self.active_request().map(|(r, _)| r.id.clone())
    }

    pub fn request(&self, id: &str) -> Option<(&Request, &Collection)> {
        self.ws()?.request(id)
    }

    pub fn request_mut(&mut self, id: &str) -> Option<&mut Request> {
        self.ws_mut()?.request_mut(id)
    }

    /// The response of the open request, when it has one.
    pub fn current_response(&self) -> Option<&SendResult> {
        let (r, _) = self.active_request()?;
        self.responses.get(&r.id)
    }

    pub fn is_sending(&self, id: &str) -> bool {
        self.sending.contains(id)
    }

    pub fn open_request(&mut self, id: &str) {
        let Some(w) = self.ws_mut() else { return };
        w.open_tab(id);
        self.close_popovers();
        self.page = Page::Request;
        self.save();
    }

    /// Makes an open tab the active one.
    pub fn activate_tab(&mut self, id: &str) {
        if let Some(w) = self.ws_mut() {
            w.active_tab = id.into();
        }
        self.page = Page::Request;
    }

    pub fn close_tab(&mut self, id: &str) {
        if let Some(w) = self.ws_mut() {
            w.close_tab(id);
        }
        self.save();
    }

    /// A blank request in Scratch, opened.
    pub fn new_request(&mut self) {
        let Some(w) = self.ws_mut() else { return };
        w.new_request();
        let scratch = w.scratch_collection().id.clone();
        self.collapsed.remove(&scratch);
        self.close_popovers();
        self.page = Page::Request;
        self.req_tab = 0;
        self.save();
    }

    pub fn add_request_to(&mut self, col_id: &str) {
        let Some(w) = self.ws_mut() else { return };
        if w.add_request_to(col_id).is_none() {
            return;
        }
        self.collapsed.remove(col_id);
        self.close_popovers();
        self.page = Page::Request;
        self.save();
    }

    pub fn delete_request(&mut self, id: &str) {
        let Some(w) = self.ws_mut() else { return };
        if w.delete_request(id) {
            self.responses.remove(id);
            self.sending.remove(id);
            self.save();
        }
    }

    pub fn duplicate_request(&mut self, id: &str) {
        if self.ws_mut().and_then(|w| w.duplicate_request(id)).is_some() {
            self.save();
        }
    }

    pub fn rename_request(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(r) = self.request_mut(id) {
            r.name = name.into();
        }
        self.save();
    }

    /// Writes one field of a request. Text edits are saved by `autosave`.
    pub fn set_request_field(&mut self, id: &str, field: ReqField) {
        let Some(r) = self.request_mut(id) else { return };
        match field {
            ReqField::Name(v) => r.name = v,
            ReqField::Method(v) => r.method = v,
            ReqField::Url(v) => {
                if r.url != v {
                    r.url = v;
                    core::sync_query_from_url(r);
                }
            }
            ReqField::BodyType(v) => r.body_type = v,
            ReqField::Body(v) => r.body = v,
            ReqField::AuthType(v) => r.auth_type = v,
            ReqField::Bearer(v) => r.bearer = v,
            ReqField::Username(v) => r.username = v,
            ReqField::Password(v) => r.password = v,
            ReqField::Description(v) => r.description = v,
        }
    }

    fn kv_list(r: &mut Request, list: KvList) -> &mut Vec<KV> {
        match list {
            KvList::Query => &mut r.query,
            KvList::Headers => &mut r.headers,
        }
    }

    /// Appends an empty, enabled row. Returns its ID.
    pub fn add_kv(&mut self, req_id: &str, list: KvList) -> Option<String> {
        let r = self.request_mut(req_id)?;
        let prefix = if list == KvList::Query { "q" } else { "h" };
        let row = KV::new(prefix, "", "");
        let id = row.id.clone();
        Self::kv_list(r, list).push(row);
        if list == KvList::Query {
            core::sync_url_query(r);
        }
        self.save();
        Some(id)
    }

    pub fn remove_kv(&mut self, req_id: &str, list: KvList, row_id: &str) {
        let Some(r) = self.request_mut(req_id) else { return };
        Self::kv_list(r, list).retain(|k| k.id != row_id);
        if list == KvList::Query {
            core::sync_url_query(r);
        }
        self.save();
    }

    /// Edits a row; query rows rewrite the URL to match.
    pub fn set_kv(&mut self, req_id: &str, list: KvList, row_id: &str, edit: KvEdit) {
        let Some(r) = self.request_mut(req_id) else { return };
        let Some(row) = Self::kv_list(r, list).iter_mut().find(|k| k.id == row_id) else { return };
        let toggle = matches!(edit, KvEdit::Enabled(_) | KvEdit::Secret(_));
        match edit {
            KvEdit::Key(v) => row.key = v,
            KvEdit::Value(v) => row.value = v,
            KvEdit::Enabled(v) => row.enabled = v,
            KvEdit::Secret(v) => row.secret = v,
        }
        if list == KvList::Query {
            core::sync_url_query(r);
        }
        if toggle || list == KvList::Query {
            self.save();
        }
    }

    // Sending.

    /// Starts sending the open request: marks it sending, clears its last
    /// response and returns what the background send needs. `None` when
    /// nothing is open or it is already sending.
    pub fn begin_send(&mut self) -> Option<SendJob> {
        let id = self.active_id()?;
        if self.sending.contains(&id) {
            return None;
        }
        let job = self.data.prepare_send(&id)?;
        self.sending.insert(id.clone());
        self.responses.remove(&id);
        self.save();
        Some(job)
    }

    /// Takes a finished send: stores its response and records history.
    pub fn finish_send(&mut self, job: &SendJob, res: SendResult) {
        let id = job.send.id.clone();
        self.sending.remove(&id);
        self.data.add_history(&job.record, &res);
        self.responses.insert(id, res);
        self.save();
    }

    // Collections and folders.

    pub fn new_collection_in(&mut self, name: &str, parent_id: &str) {
        let Some(w) = self.ws_mut() else { return };
        w.new_collection(name, parent_id);
        if !parent_id.is_empty() {
            self.collapsed.remove(parent_id);
        }
        self.modal_parent.clear();
        self.modal = Modal::None;
        self.save();
    }

    pub fn rename_collection(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(c) = self.ws_mut().and_then(|w| w.collection_mut(id)) {
            c.name = name.into();
        }
        self.save();
    }

    pub fn delete_collection(&mut self, id: &str) {
        let Some(w) = self.ws_mut() else { return };
        let before: Vec<String> = w.collections.iter().map(|c| c.id.clone()).collect();
        let gone = w.delete_collection(id);
        let after: HashSet<String> = w.collections.iter().map(|c| c.id.clone()).collect();
        for r in gone {
            self.responses.remove(&r);
        }
        for c in before.iter().filter(|c| !after.contains(*c)) {
            self.collapsed.remove(c);
        }
        self.save();
    }

    pub fn can_move_collection(&self, id: &str, parent_id: &str) -> bool {
        self.ws().is_some_and(|w| w.can_move_collection(id, parent_id))
    }

    pub fn move_collection(&mut self, id: &str, parent_id: &str) {
        let Some(w) = self.ws_mut() else { return };
        if w.move_collection(id, parent_id) {
            if !parent_id.is_empty() {
                self.collapsed.remove(parent_id);
            }
            self.save();
        }
    }

    pub fn move_request(&mut self, source: &str, req: &str, target: &str) {
        self.reorder_request(source, req, target, None);
    }

    /// Moves a request to index `before` of a collection (`None` appends).
    pub fn reorder_request(&mut self, source: &str, req: &str, target: &str, before: Option<usize>) {
        let Some(w) = self.ws_mut() else { return };
        if w.reorder_request(source, req, target, before) {
            self.collapsed.remove(target);
            self.save();
        }
    }

    /// Whether a drag may drop on a collection's header or request list.
    pub fn can_drop_on(&self, drag: &TreeDrag, target: &str) -> bool {
        match drag {
            TreeDrag::Request { col, .. } => col != target,
            TreeDrag::Collection(id) => self.can_move_collection(id, target),
        }
    }

    pub fn drop_on(&mut self, drag: &TreeDrag, target: &str) {
        if !self.can_drop_on(drag, target) {
            return;
        }
        match drag {
            TreeDrag::Request { col, req } => self.move_request(col, req, target),
            TreeDrag::Collection(id) => self.move_collection(id, target),
        }
    }

    pub fn toggle_collapsed(&mut self, id: &str) {
        if !self.collapsed.remove(id) {
            self.collapsed.insert(id.to_string());
        }
    }

    /// Whether every collection is collapsed (the button then expands all).
    pub fn all_collapsed(&self) -> bool {
        self.ws().is_some_and(|w| w.collections.iter().all(|c| self.collapsed.contains(&c.id)))
    }

    pub fn collapse_all(&mut self) {
        let ids: Vec<String> = self.ws().map(|w| w.collections.iter().map(|c| c.id.clone()).collect()).unwrap_or_default();
        self.collapsed.extend(ids);
    }

    pub fn expand_all(&mut self) {
        self.collapsed.clear();
    }

    // Environments.

    pub fn env_name(&self) -> String {
        let Some(w) = self.ws() else { return String::new() };
        w.environment(&w.active_env).map(|e| e.name.clone()).unwrap_or_else(|| "No environment".into())
    }

    pub fn active_env(&self) -> Option<&Environment> {
        let w = self.ws()?;
        w.environment(&w.active_env)
    }

    /// Selects an environment; "" is none.
    pub fn set_active_env(&mut self, id: &str) {
        if let Some(w) = self.ws_mut() {
            w.active_env = id.into();
        }
        self.env_open = false;
        self.save();
    }

    pub fn new_environment(&mut self, name: &str) {
        if let Some(w) = self.ws_mut() {
            w.new_environment(name);
        }
        self.modal = Modal::None;
        self.save();
    }

    pub fn rename_environment(&mut self, id: &str, name: &str) {
        if let Some(e) = self.ws_mut().and_then(|w| w.environment_mut(id)) {
            e.name = name.into();
        }
    }

    /// Removes an environment; the first remaining one becomes active.
    pub fn delete_environment(&mut self, id: &str) {
        let Some(w) = self.ws_mut() else { return };
        let Some(i) = w.environments.iter().position(|e| e.id == id) else { return };
        w.environments.remove(i);
        if w.active_env == id {
            w.active_env = w.environments.first().map(|e| e.id.clone()).unwrap_or_default();
        }
        self.save();
    }

    pub fn add_env_var(&mut self, env_id: &str) -> Option<String> {
        let e = self.ws_mut()?.environment_mut(env_id)?;
        let v = KV::new("v", "", "");
        let id = v.id.clone();
        e.vars.push(v);
        self.save();
        Some(id)
    }

    pub fn remove_env_var(&mut self, env_id: &str, var_id: &str) {
        if let Some(e) = self.ws_mut().and_then(|w| w.environment_mut(env_id)) {
            e.vars.retain(|v| v.id != var_id);
        }
        self.reveal.remove(var_id);
        self.save();
    }

    pub fn set_env_var(&mut self, env_id: &str, var_id: &str, edit: KvEdit) {
        let Some(v) = self.ws_mut().and_then(|w| w.environment_mut(env_id)).and_then(|e| e.vars.iter_mut().find(|v| v.id == var_id))
        else {
            return;
        };
        let toggle = matches!(edit, KvEdit::Enabled(_) | KvEdit::Secret(_));
        match edit {
            KvEdit::Key(s) => v.key = s,
            KvEdit::Value(s) => v.value = s,
            KvEdit::Enabled(b) => v.enabled = b,
            KvEdit::Secret(b) => v.secret = b,
        }
        if toggle {
            self.save();
        }
    }

    pub fn toggle_reveal(&mut self, var_id: &str) {
        if !self.reveal.remove(var_id) {
            self.reveal.insert(var_id.to_string());
        }
    }

    /// Follows a `{{name}}` to the environment that defines it (openVariable).
    /// Returns whether it is defined; an unknown name toasts.
    pub fn open_variable(&mut self, name: &str) -> bool {
        let Some(w) = self.ws_mut() else { return false };
        let in_active = w.environment(&w.active_env).is_some_and(|e| e.vars.iter().any(|v| v.key == name));
        let env = if in_active {
            Some(w.active_env.clone())
        } else {
            w.environments.iter().find(|e| e.vars.iter().any(|v| v.key == name)).map(|e| e.id.clone())
        };
        if let Some(id) = &env
            && *id != w.active_env
        {
            w.active_env = id.clone();
        }
        self.env_reveal = name.into();
        self.env_reveal_done = false;
        self.set_page(Page::Environments);
        if env.is_none() {
            self.toast("Variable not defined", &format!("Add {} in the environment manager.", quote(name)), "info");
        }
        env.is_some()
    }

    // History.

    /// The active workspace's history matching the history page's filter.
    pub fn filtered_history(&self) -> Vec<&History> {
        let q = self.history_filter.trim().to_lowercase();
        self.ws()
            .map(|w| w.history.iter().filter(|h| q.is_empty() || format!("{} {}", h.url, h.method).to_lowercase().contains(&q)).collect())
            .unwrap_or_default()
    }

    /// Opens a history entry's request, or a copy of it when it is gone.
    pub fn replay_history(&mut self, hist_id: &str) {
        let Some(w) = self.ws_mut() else { return };
        let Some(h) = w.history.iter().find(|h| h.id == hist_id).cloned() else { return };
        w.replay_history(&h);
        self.close_popovers();
        self.page = Page::Request;
        self.save();
    }

    pub fn clear_history(&mut self) {
        if let Some(w) = self.ws_mut() {
            w.history.clear();
        }
        self.save();
    }

    pub fn clear_all_history(&mut self) {
        for w in &mut self.data.workspaces {
            w.history.clear();
        }
        self.save();
    }

    // Settings (Requests tab).

    pub fn timeout_secs(&self) -> f64 {
        self.data.settings.timeout_ms as f64 / 1000.0
    }

    pub fn set_timeout_secs(&mut self, secs: f64) {
        self.data.settings.timeout_ms = (secs.clamp(1.0, 300.0) * 1000.0) as i64;
        self.save();
    }

    pub fn set_follow_redirects(&mut self, on: bool) {
        self.data.settings.follow_redirects = on;
        self.save();
    }

    pub fn set_persist_body(&mut self, on: bool) {
        self.data.settings.persist_body = on;
        self.save();
    }

    pub fn set_skip_verify(&mut self, on: bool) {
        self.data.settings.skip_verify = on;
        self.save();
    }

    // Certificates.

    /// Opens the import dialog for a chosen PFX file (pickPFX).
    pub fn open_cert_import(&mut self, path: &Path) {
        self.close_popovers();
        self.pending_cert_path = path.to_path_buf();
        self.pending_cert_info = None;
        self.cert_test_ok = false;
        self.modal = Modal::CertImport;
        self.input1.clear();
        self.input2.clear();
        self.input3 = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        self.modal_error.clear();
        self.modal_info = path.display().to_string();
    }

    /// Checks the pending file's password (input1).
    pub fn test_pending_cert(&mut self) {
        self.modal_error.clear();
        if self.input1.is_empty() {
            self.modal_error = "Enter the PFX password first.".into();
            return;
        }
        match self.store.test_pfx(&self.pending_cert_path, &self.input1) {
            Err(e) => {
                self.modal_error = e.to_string();
                self.cert_test_ok = false;
                self.pending_cert_info = None;
            }
            Ok(info) => {
                self.cert_test_ok = true;
                self.pending_cert_info = Some(info);
            }
        }
    }

    /// Imports the pending file with password input1, host input2 and name
    /// input3. Returns whether it was imported; errors go to `modal_error`.
    pub fn import_pending_cert(&mut self) -> bool {
        if self.input1.is_empty() {
            self.modal_error = "Enter the PFX password first.".into();
            return false;
        }
        let mut info = match self.store.import_pfx(&self.pending_cert_path, &self.input1, &self.input2) {
            Ok(i) => i,
            Err(e) => {
                self.modal_error = e.to_string();
                return false;
            }
        };
        if !self.input3.trim().is_empty() {
            info.name = self.input3.trim().into();
        }
        let name = info.name.clone();
        self.data.certificates.push(info);
        self.modal = Modal::None;
        self.pending_cert_path = PathBuf::new();
        self.pending_cert_info = None;
        self.cert_test_ok = false;
        self.save();
        self.toast("Certificate imported", &name, "success");
        true
    }

    pub fn open_cert_test(&mut self, id: &str) {
        self.close_popovers();
        self.modal = Modal::CertTest;
        self.modal_target = id.into();
        self.input1.clear();
        self.modal_error.clear();
        self.modal_info.clear();
        self.cert_test_ok = false;
    }

    /// Tests input1 against certificate `modal_target`.
    pub fn test_cert(&mut self) {
        self.modal_error.clear();
        self.cert_test_ok = false;
        let Some(c) = self.data.certificates.iter().find(|c| c.id == self.modal_target).cloned() else { return };
        if self.input1.is_empty() {
            self.modal_error = "Enter the certificate password.".into();
        } else if let Err(e) = self.store.test_stored_cert(&c, &self.input1) {
            self.modal_error = e.to_string();
        } else {
            self.cert_test_ok = true;
            self.modal_info = "Password is correct".into();
        }
    }

    /// Saves input1 as certificate `modal_target`'s password.
    pub fn update_cert_password(&mut self) {
        let id = self.modal_target.clone();
        match self.store.save_password(&id, &self.input1) {
            Err(e) => self.modal_error = e.to_string(),
            Ok(()) => {
                self.toast("Password updated", "The certificate password was saved.", "success");
                self.modal = Modal::None;
            }
        }
    }

    pub fn delete_certificate(&mut self, id: &str) {
        if self.store.delete_certificate(&mut self.data, id) {
            self.save();
        }
    }

    // Import, export, reset.

    pub fn backup_json(&self) -> anyhow::Result<String> {
        core::backup_json(&self.data)
    }

    pub fn postman_json(&self) -> anyhow::Result<String> {
        core::postman_collection(&self.data)
    }

    /// Applies an imported file (importExchange): an Oxide Post backup asks to
    /// replace everything; other formats are added to the workspace.
    pub fn import_exchange(&mut self, bytes: &[u8]) {
        if core::import_format(bytes) == "oxidepost" {
            match core::parse_backup(bytes) {
                Ok(d) if !d.workspaces.is_empty() => {
                    self.open_confirm(
                        "Replace all data?",
                        "An Oxide Post backup restores every workspace, theme and setting. Your current data will be replaced.",
                        move |s| {
                            s.data = d;
                            if s.data.workspaces.iter().all(|w| w.id != s.data.active_workspace) {
                                s.data.active_workspace = s.data.workspaces[0].id.clone();
                            }
                            s.data.sync_settings_from_workspace();
                            s.responses.clear();
                            s.sending.clear();
                            s.page = Page::Request;
                            s.save();
                            s.toast("Backup restored", "Your Oxide Post data was restored.", "success");
                        },
                    );
                }
                _ => self.toast("Import failed", "This Oxide Post backup is not valid.", "error"),
            }
            return;
        }
        match core::parse_import(bytes) {
            Err(e) => self.toast("Import failed", &e.to_string(), "error"),
            Ok((x, format)) => {
                let Some(w) = self.ws_mut() else { return };
                let (cols, reqs, envs) = w.apply_import(&x);
                self.save();
                self.toast("Import complete", &core::import_summary(format, cols, reqs, envs), "success");
            }
        }
    }

    /// Replaces everything with the starter data, removing certificates.
    pub fn reset_data(&mut self) {
        let certs: Vec<String> = self.data.certificates.iter().map(|c| c.id.clone()).collect();
        for id in certs {
            self.store.delete_certificate(&mut self.data, &id);
        }
        self.data = core::default_data();
        self.responses.clear();
        self.sending.clear();
        self.collapsed.clear();
        self.page = Page::Request;
        self.save();
    }

    // Modals.

    fn open_modal(&mut self, m: Modal, target: &str, input1: &str) {
        self.close_popovers();
        self.modal = m;
        self.modal_target = target.into();
        self.input1 = input1.into();
        self.modal_error.clear();
        self.modal_info.clear();
    }

    pub fn open_new_workspace(&mut self) {
        self.open_modal(Modal::NewWorkspace, "", "");
    }

    pub fn open_rename_workspace(&mut self, id: &str) {
        let Some(name) = self.data.workspaces.iter().find(|w| w.id == id).map(|w| w.name.clone()) else { return };
        self.open_modal(Modal::RenameWorkspace, id, &name);
    }

    pub fn open_new_collection(&mut self) {
        self.open_modal(Modal::Collection, "", "");
    }

    pub fn open_new_folder(&mut self, parent: &str) {
        self.open_modal(Modal::Folder, "", "");
        self.modal_parent = parent.into();
    }

    pub fn open_rename_collection(&mut self, id: &str) {
        let Some(name) = self.ws().and_then(|w| w.collection(id)).map(|c| c.name.clone()) else { return };
        self.open_modal(Modal::RenameCollection, id, &name);
    }

    pub fn open_collection_auth(&mut self, id: &str) {
        let Some(c) = self.ws().and_then(|w| w.collection(id)).cloned() else { return };
        self.open_modal(Modal::CollectionAuth, id, &c.bearer);
        self.modal_auth = if c.auth_type.is_empty() { "inherit".into() } else { c.auth_type };
        self.input2 = c.username;
        self.input3 = c.password;
    }

    pub fn open_rename_request(&mut self, id: &str) {
        let Some(name) = self.request(id).map(|(r, _)| r.name.clone()) else { return };
        self.open_modal(Modal::RenameRequest, id, &name);
    }

    pub fn open_new_environment(&mut self) {
        self.open_modal(Modal::Env, "", "");
    }

    /// The auth type the collection dialog shows: a top-level collection has
    /// nothing to inherit from, so it shows "none" instead.
    pub fn shown_collection_auth(&self) -> String {
        let top = self.ws().and_then(|w| w.collection(&self.modal_target)).is_none_or(|c| c.parent_id.is_empty());
        if self.modal_auth == "inherit" && top { "none".into() } else { self.modal_auth.clone() }
    }

    /// The title of the open name-style dialog.
    pub fn modal_heading(&self) -> String {
        let w = self.ws();
        let folder = |id: &str| w.and_then(|w| w.collection(id)).is_some_and(|c| !c.parent_id.is_empty());
        match self.modal {
            Modal::NewWorkspace => "New workspace".into(),
            Modal::RenameWorkspace => "Rename workspace".into(),
            Modal::Collection => "New collection".into(),
            Modal::Folder => match w.and_then(|w| w.collection(&self.modal_parent)) {
                Some(p) => format!("New folder in {}", p.name),
                None => "New folder".into(),
            },
            Modal::RenameCollection if folder(&self.modal_target) => "Rename folder".into(),
            Modal::RenameCollection => "Rename collection".into(),
            Modal::CollectionAuth if folder(&self.modal_target) => "Folder authorization".into(),
            Modal::CollectionAuth => "Collection authorization".into(),
            Modal::RenameRequest => "Rename request".into(),
            Modal::Env => "New environment".into(),
            Modal::CertImport => "Import client certificate".into(),
            Modal::CertTest => "Test certificate password".into(),
            Modal::Confirm if self.modal_title.is_empty() => "Are you sure?".into(),
            Modal::Confirm => self.modal_title.clone(),
            Modal::Palette if self.search_theme_mode => "Choose theme".into(),
            Modal::Palette => "Commands".into(),
            Modal::None => String::new(),
        }
    }

    pub fn open_confirm(&mut self, title: &str, message: &str, f: impl FnOnce(&mut State) + 'static) {
        self.close_popovers();
        self.modal = Modal::Confirm;
        self.modal_title = title.into();
        self.modal_info = message.into();
        self.confirm = Some(Box::new(f));
        self.modal_error.clear();
    }

    pub fn run_confirm(&mut self) {
        if let Some(f) = self.confirm.take() {
            self.modal = Modal::None;
            f(self);
        }
    }

    /// Closes any dialog. Closing the palette restores a previewed theme.
    pub fn close_modal(&mut self) {
        if self.modal == Modal::Palette {
            self.end_theme_preview();
        }
        self.modal = Modal::None;
        self.confirm = None;
        self.modal_error.clear();
        self.modal_info.clear();
    }

    /// Submits the name-style dialogs and the collection authorization.
    pub fn submit_modal(&mut self) {
        let value = self.input1.trim().to_string();
        let target = self.modal_target.clone();
        match self.modal {
            Modal::NewWorkspace | Modal::Collection | Modal::Folder | Modal::Env => {
                if value.is_empty() {
                    self.modal_error = "Enter a name first.".into();
                    return;
                }
                match self.modal {
                    Modal::NewWorkspace => self.new_workspace(&value),
                    Modal::Collection => self.new_collection_in(&value, ""),
                    Modal::Folder => {
                        let parent = self.modal_parent.clone();
                        self.new_collection_in(&value, &parent)
                    }
                    _ => self.new_environment(&value),
                }
            }
            Modal::RenameWorkspace | Modal::RenameCollection | Modal::RenameRequest => {
                if value.is_empty() {
                    self.modal_error = "The name cannot be empty.".into();
                    return;
                }
                match self.modal {
                    Modal::RenameWorkspace => self.rename_workspace(&target, &value),
                    Modal::RenameCollection => self.rename_collection(&target, &value),
                    _ => self.rename_request(&target, &value),
                }
                self.modal = Modal::None;
            }
            Modal::CollectionAuth => {
                let mut kind = self.shown_collection_auth();
                if kind == "inherit" {
                    kind.clear();
                }
                let (b, u, p) = (self.input1.clone(), self.input2.clone(), self.input3.clone());
                if let Some(c) = self.ws_mut().and_then(|w| w.collection_mut(&target)) {
                    c.auth_type = kind;
                    c.bearer = b;
                    c.username = u;
                    c.password = p;
                }
                self.modal = Modal::None;
                self.save();
            }
            Modal::CertImport => {
                self.import_pending_cert();
            }
            Modal::CertTest => self.test_cert(),
            Modal::Confirm => self.run_confirm(),
            Modal::Palette | Modal::None => {}
        }
    }

    // Command palette.

    pub fn open_palette(&mut self) {
        self.close_popovers();
        self.modal = Modal::Palette;
        self.search.clear();
        self.search_theme_mode = false;
        self.modal_error.clear();
    }

    /// Leaves theme mode, putting back a theme that was only previewed.
    pub fn end_theme_preview(&mut self) {
        if !self.theme_preview_last.is_empty() {
            let base = self.theme_preview_base.clone();
            self.preview_theme(&base);
            self.theme_preview_last.clear();
        }
        self.search_theme_mode = false;
        self.search.clear();
    }

    /// Previews a hovered theme row in theme mode.
    pub fn hover_theme(&mut self, id: &str) {
        if !id.is_empty() && self.theme_preview_last != id {
            self.theme_preview_last = id.into();
            self.preview_theme(id);
        }
    }

    /// The palette rows matching `search`.
    pub fn palette_items(&self) -> Vec<PaletteItem> {
        let q = self.search.trim().to_lowercase();
        let item = |label: &str, hint: &str, icon: &'static str, cmd: Command| PaletteItem {
            label: label.into(),
            hint: hint.into(),
            icon,
            cmd,
        };
        if self.search_theme_mode {
            let mut out = vec![];
            if q.is_empty() || "back".contains(&q) {
                out.push(item("Back", "Return to commands", "arrow-left", Command::Back));
            }
            let mut themes = vec![item("System", "Follow desktop light/dark", "palette", Command::Theme("system".into()))];
            for tp in theme::theme_presets() {
                themes.push(item(&tp.name, "Built-in theme", "palette", Command::Theme(tp.id.clone())));
            }
            for ct in &self.data.custom_themes {
                let name = if ct.name.is_empty() { "Custom theme" } else { &ct.name };
                themes.push(item(name, "Custom theme", "palette", Command::Theme(ct.id.clone())));
            }
            out.extend(themes.into_iter().filter(|c| q.is_empty() || c.label.to_lowercase().contains(&q)));
            return out;
        }
        let all = vec![
            item("New request", "Create a blank request", "plus", Command::NewRequest),
            item("Request", "Open the active request", "send", Command::Page(Page::Request)),
            item("Collections", "Browse collections", "folder", Command::Page(Page::Collections)),
            item("Environments", "Choose or manage variables", "environment", Command::Page(Page::Environments)),
            item("Workspaces", "Switch or manage workspaces", "workspace", Command::Page(Page::Workspaces)),
            item("Certificates", "PFX client certificates", "certificate", Command::Settings("certificates")),
            item("History", "Past responses", "history", Command::Page(Page::History)),
            item("Settings", "Appearance and defaults", "settings", Command::Settings("appearance")),
            item("Switch theme", "Choose from available themes", "palette", Command::SwitchTheme),
            item("Toggle light / dark", "Switch between dark and light", "palette", Command::ToggleDark),
            item("Import PFX certificate", "Client certificate for mTLS", "upload", Command::ImportPfx),
        ];
        all.into_iter().filter(|c| q.is_empty() || format!("{} {}", c.label, c.hint).to_lowercase().contains(&q)).collect()
    }

    /// Runs the state half of a palette command. `Settings` and `ImportPfx`
    /// need a window; the view runs those (MainView::run_command).
    pub fn run_command(&mut self, cmd: &Command) {
        match cmd {
            Command::Back => {
                self.end_theme_preview();
                return;
            }
            Command::Theme(id) => {
                self.set_theme(id);
                self.theme_preview_last.clear();
                self.theme_preview_base.clear();
                self.search_theme_mode = false;
                self.modal = Modal::None;
                self.search.clear();
                return;
            }
            Command::SwitchTheme => {
                self.search_theme_mode = true;
                self.search.clear();
                self.theme_preview_base = self.data.settings.theme.clone();
                self.theme_preview_last.clear();
                return;
            }
            Command::NewRequest => self.new_request(),
            Command::Page(p) => self.set_page(*p),
            Command::ToggleDark => {
                if self.palette().dark { self.set_theme("daylight") } else { self.set_theme("nocturne") }
            }
            Command::Settings(_) | Command::ImportPfx => {}
        }
        self.modal = Modal::None;
        self.search.clear();
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn test_state() -> State {
        let dir = std::env::temp_dir().join(format!("oxidepost-state-{}", core::new_id("t")));
        std::fs::create_dir_all(dir.join("certificates")).unwrap();
        State::new(Store::new(&dir, dir.join("oxidepost.json")), core::default_data())
    }

    fn req_ids(s: &State, col: &str) -> Vec<String> {
        s.ws().unwrap().collection(col).unwrap().requests.iter().map(|r| r.id.clone()).collect()
    }

    fn first_col(s: &State) -> String {
        s.ws().unwrap().collections[0].id.clone()
    }

    #[test]
    fn new_request_goes_to_scratch_and_opens() {
        let mut s = test_state();
        s.page = Page::History;
        s.new_request();
        let (r, col) = s.active_request().unwrap();
        assert_eq!((r.name.as_str(), col.name.as_str()), ("Untitled request", "Scratch"));
        assert_eq!(s.page, Page::Request);
        let n = s.ws().unwrap().collections.iter().filter(|c| c.name == "Scratch").count();
        s.new_request();
        assert_eq!(s.ws().unwrap().collections.iter().filter(|c| c.name == "Scratch").count(), n);
    }

    #[test]
    fn tabs_open_and_close() {
        let mut s = test_state();
        let col = first_col(&s);
        s.add_request_to(&col);
        let id = s.active_id().unwrap();
        assert!(s.ws().unwrap().open_tabs.contains(&id));
        s.close_tab(&id);
        assert!(!s.ws().unwrap().open_tabs.contains(&id));
        assert_ne!(s.active_id(), Some(id));
    }

    #[test]
    fn delete_request_drops_tab_and_response() {
        let mut s = test_state();
        s.new_request();
        let id = s.active_id().unwrap();
        s.responses.insert(id.clone(), SendResult::default());
        s.delete_request(&id);
        assert!(s.request(&id).is_none());
        assert!(!s.responses.contains_key(&id));
        assert!(!s.ws().unwrap().open_tabs.contains(&id));
    }

    #[test]
    fn query_rows_follow_url_and_back() {
        let mut s = test_state();
        s.new_request();
        let id = s.active_id().unwrap();
        s.set_request_field(&id, ReqField::Url("https://x.test/a?b=1&c=2".into()));
        let r = s.request(&id).unwrap().0;
        assert_eq!(r.query.len(), 2);
        assert_eq!((r.query[0].key.as_str(), r.query[0].value.as_str()), ("b", "1"));
        let row = r.query[1].id.clone();
        s.set_kv(&id, KvList::Query, &row, KvEdit::Enabled(false));
        assert_eq!(s.request(&id).unwrap().0.url, "https://x.test/a?b=1");
        let new_row = s.add_kv(&id, KvList::Query).unwrap();
        s.set_kv(&id, KvList::Query, &new_row, KvEdit::Key("d".into()));
        s.set_kv(&id, KvList::Query, &new_row, KvEdit::Value("4".into()));
        assert_eq!(s.request(&id).unwrap().0.url, "https://x.test/a?b=1&d=4");
        s.remove_kv(&id, KvList::Query, &new_row);
        assert_eq!(s.request(&id).unwrap().0.url, "https://x.test/a?b=1");
    }

    #[test]
    fn header_rows_edit() {
        let mut s = test_state();
        s.new_request();
        let id = s.active_id().unwrap();
        let row = s.add_kv(&id, KvList::Headers).unwrap();
        s.set_kv(&id, KvList::Headers, &row, KvEdit::Key("X-Test".into()));
        let h = s.request(&id).unwrap().0.headers.last().unwrap().clone();
        assert_eq!((h.key.as_str(), h.enabled), ("X-Test", true));
        s.remove_kv(&id, KvList::Headers, &row);
        assert!(s.request(&id).unwrap().0.headers.iter().all(|h| h.id != row));
    }

    #[test]
    fn send_lifecycle_records_history() {
        let mut s = test_state();
        s.new_request();
        let id = s.active_id().unwrap();
        s.responses.insert(id.clone(), SendResult::default());
        let job = s.begin_send().unwrap();
        assert!(s.is_sending(&id));
        assert!(s.current_response().is_none());
        assert!(s.begin_send().is_none(), "a second send waits for the first");
        let before = s.ws().unwrap().history.len();
        let res = SendResult { status_code: 200, body: "ok".into(), ..Default::default() };
        s.finish_send(&job, res);
        assert!(!s.is_sending(&id));
        assert_eq!(s.current_response().unwrap().status_code, 200);
        let w = s.ws().unwrap();
        assert_eq!(w.history.len(), before + 1);
        assert_eq!(w.history[0].request_id, id);
    }

    #[test]
    fn tree_drag_and_drop() {
        let mut s = test_state();
        let a = first_col(&s);
        s.new_collection_in("Other", "");
        let b = s.ws().unwrap().collections.last().unwrap().id.clone();
        let req = req_ids(&s, &a)[0].clone();
        let drag = TreeDrag::Request { col: a.clone(), req: req.clone() };
        assert!(!s.can_drop_on(&drag, &a));
        assert!(s.can_drop_on(&drag, &b));
        s.drop_on(&drag, &b);
        assert_eq!(req_ids(&s, &b), vec![req.clone()]);

        // A folder cannot move into itself; it can nest and come back.
        let fold = TreeDrag::Collection(b.clone());
        assert!(!s.can_drop_on(&fold, &b));
        s.drop_on(&fold, &a);
        assert_eq!(s.ws().unwrap().collection(&b).unwrap().parent_id, a);
        assert!(!s.can_drop_on(&TreeDrag::Collection(a.clone()), &b));
        s.move_collection(&b, "");
        assert_eq!(s.ws().unwrap().collection(&b).unwrap().parent_id, "");
    }

    #[test]
    fn reorder_within_collection() {
        let mut s = test_state();
        let a = first_col(&s);
        s.add_request_to(&a);
        s.add_request_to(&a);
        let ids = req_ids(&s, &a);
        assert!(ids.len() >= 3);
        // Drop the first below the second (index 2 before removal).
        s.reorder_request(&a, &ids[0], &a, Some(2));
        let now = req_ids(&s, &a);
        assert_eq!(&now[..2], &[ids[1].clone(), ids[0].clone()]);
    }

    #[test]
    fn collapse_and_expand_all() {
        let mut s = test_state();
        assert!(!s.all_collapsed());
        s.collapse_all();
        assert!(s.all_collapsed());
        s.expand_all();
        assert!(s.collapsed.is_empty());
        let a = first_col(&s);
        s.toggle_collapsed(&a);
        assert!(s.collapsed.contains(&a));
        s.add_request_to(&a);
        assert!(!s.collapsed.contains(&a), "adding a request opens its collection");
    }

    #[test]
    fn name_modals_validate_and_create() {
        let mut s = test_state();
        s.open_new_collection();
        s.input1 = "  ".into();
        s.submit_modal();
        assert_eq!(s.modal_error, "Enter a name first.");
        s.input1 = "API".into();
        s.submit_modal();
        assert_eq!(s.modal, Modal::None);
        let api = s.ws().unwrap().collections.last().unwrap().clone();
        assert_eq!(api.name, "API");

        s.open_new_folder(&api.id);
        assert_eq!(s.modal_heading(), "New folder in API");
        s.input1 = "Users".into();
        s.submit_modal();
        let f = s.ws().unwrap().collections.last().unwrap().clone();
        assert_eq!((f.name.as_str(), f.parent_id.as_str()), ("Users", api.id.as_str()));

        s.open_rename_collection(&f.id);
        assert_eq!((s.input1.as_str(), s.modal_heading().as_str()), ("Users", "Rename folder"));
        s.input1 = "".into();
        s.submit_modal();
        assert_eq!(s.modal_error, "The name cannot be empty.");
        s.input1 = "People".into();
        s.submit_modal();
        assert_eq!(s.ws().unwrap().collection(&f.id).unwrap().name, "People");
    }

    #[test]
    fn collection_auth_modal_saves() {
        let mut s = test_state();
        let a = first_col(&s);
        s.open_collection_auth(&a);
        assert_eq!(s.modal, Modal::CollectionAuth);
        s.modal_auth = "bearer".into();
        s.input1 = "{{token}}".into();
        s.submit_modal();
        let c = s.ws().unwrap().collection(&a).unwrap();
        assert_eq!((c.auth_type.as_str(), c.bearer.as_str()), ("bearer", "{{token}}"));
        // Inherit on a top-level collection is shown and stored as none.
        s.open_collection_auth(&a);
        s.modal_auth = "inherit".into();
        assert_eq!(s.shown_collection_auth(), "none");
        s.submit_modal();
        assert_eq!(s.ws().unwrap().collection(&a).unwrap().auth_type, "none");
    }

    #[test]
    fn environments_crud_and_follow_variable() {
        let mut s = test_state();
        s.open_new_environment();
        s.input1 = "Staging".into();
        s.submit_modal();
        let env = s.active_env().unwrap().clone();
        assert_eq!((env.name.as_str(), env.vars[0].key.as_str()), ("Staging", "baseUrl"));
        let v = s.add_env_var(&env.id).unwrap();
        s.set_env_var(&env.id, &v, KvEdit::Key("stagingKey".into()));
        s.set_env_var(&env.id, &v, KvEdit::Secret(true));
        assert!(s.active_env().unwrap().vars[1].secret);
        s.toggle_reveal(&v);
        assert!(s.reveal.contains(&v));

        s.set_active_env("");
        assert_eq!(s.env_name(), "No environment");
        assert!(s.open_variable("stagingKey"));
        assert_eq!(s.ws().unwrap().active_env, env.id);
        assert_eq!((s.page, s.env_reveal.as_str()), (Page::Environments, "stagingKey"));
        assert!(!s.open_variable("nope"));
        assert_eq!(s.toasts.last().unwrap().title, "Variable not defined");

        s.delete_environment(&env.id);
        assert!(s.ws().unwrap().environment(&env.id).is_none());
        assert_ne!(s.ws().unwrap().active_env, env.id);
    }

    #[test]
    fn history_filter_and_replay() {
        let mut s = test_state();
        s.new_request();
        let job = s.begin_send().unwrap();
        s.finish_send(&job, SendResult { status_code: 201, final_url: "https://httpbin.org/get".into(), ..Default::default() });
        s.history_filter = "HTTPBIN".into();
        assert!(!s.filtered_history().is_empty());
        s.history_filter = "nothing-like-this".into();
        assert!(s.filtered_history().is_empty());
        s.history_filter.clear();
        let h = s.ws().unwrap().history[0].clone();
        s.delete_request(&h.request_id);
        s.page = Page::History;
        s.replay_history(&h.id);
        let (r, _) = s.active_request().unwrap();
        assert_ne!(r.id, h.request_id);
        assert_eq!(s.page, Page::Request);
        s.clear_history();
        assert!(s.ws().unwrap().history.is_empty());
    }

    #[test]
    fn workspaces_switch_and_delete() {
        let mut s = test_state();
        let first = s.data.active_workspace.clone();
        s.set_theme("dusk");
        s.open_new_workspace();
        s.input1 = "Work".into();
        s.submit_modal();
        let work = s.data.active_workspace.clone();
        assert_ne!(work, first);
        assert_eq!(s.ws().unwrap().theme, "dusk", "a new workspace keeps the current look");
        s.set_theme("tide");
        s.switch_workspace(&first);
        assert_eq!(s.data.settings.theme, "dusk");
        s.delete_workspace(&first);
        let next = s.data.workspaces[0].clone();
        assert_eq!(s.data.active_workspace, next.id, "the next workspace takes over");
        assert_eq!(s.data.settings.theme, next.theme);
        let ids: Vec<String> = s.data.workspaces.iter().map(|w| w.id.clone()).collect();
        for id in ids {
            s.delete_workspace(&id);
        }
        assert_eq!(s.data.workspaces.len(), 1, "the last workspace stays");
    }

    #[test]
    fn delete_collection_removes_folders() {
        let mut s = test_state();
        let a = first_col(&s);
        s.new_collection_in("Sub", &a);
        let sub = s.ws().unwrap().collections.last().unwrap().id.clone();
        s.collapsed.insert(sub.clone());
        let n = s.ws().unwrap().collections.len();
        s.open_confirm("Delete?", "", move |s| s.delete_collection(&a));
        s.run_confirm();
        assert_eq!(s.ws().unwrap().collections.len(), n - 2);
        assert!(!s.collapsed.contains(&sub));
    }

    #[test]
    fn palette_filters_and_previews_themes() {
        let mut s = test_state();
        s.set_theme("nocturne");
        s.open_palette();
        assert_eq!(s.palette_items().len(), 11);
        s.search = "env".into();
        let items = s.palette_items();
        assert_eq!(items[0].cmd, Command::Page(Page::Environments));
        s.search.clear();
        s.run_command(&Command::SwitchTheme);
        assert!(s.search_theme_mode);
        assert_eq!(s.modal_heading(), "Choose theme");
        assert_eq!(s.palette_items()[0].cmd, Command::Back);
        s.hover_theme("dusk");
        assert_eq!(s.data.settings.theme, "dusk");
        s.close_modal();
        assert_eq!(s.data.settings.theme, "nocturne", "closing restores the previewed theme");
        s.open_palette();
        s.run_command(&Command::SwitchTheme);
        s.run_command(&Command::Theme("tide".into()));
        assert_eq!((s.modal, s.ws().unwrap().theme.as_str()), (Modal::None, "tide"));
    }

    #[test]
    fn import_curl_adds_and_backup_asks_first() {
        let mut s = test_state();
        let n = count_requests(s.ws().unwrap());
        s.import_exchange(b"curl https://example.com/api -H 'Accept: text/plain'");
        assert_eq!(s.toasts.last().unwrap().title, "Import complete");
        assert_eq!(count_requests(s.ws().unwrap()), n + 1);

        let backup = s.backup_json().unwrap();
        s.data.workspaces[0].name = "Changed".into();
        s.import_exchange(backup.as_bytes());
        assert_eq!(s.modal, Modal::Confirm);
        s.run_confirm();
        assert_ne!(s.data.workspaces[0].name, "Changed");
        assert_eq!(s.toasts.last().unwrap().title, "Backup restored");
        s.import_exchange(b"not anything");
        assert_eq!(s.toasts.last().unwrap().title, "Import failed");
    }

    #[test]
    fn certificate_import_flow() {
        let mut s = test_state();
        let path = s.store.dir().join("client.pfx");
        std::fs::write(&path, core::certs::tests::make_test_pfx("pw")).unwrap();
        s.open_cert_import(&path);
        assert_eq!((s.modal, s.input3.as_str()), (Modal::CertImport, "client"));
        s.test_pending_cert();
        assert_eq!(s.modal_error, "Enter the PFX password first.");
        s.input1 = "wrong".into();
        s.test_pending_cert();
        assert!(!s.cert_test_ok && !s.modal_error.is_empty());
        s.input1 = "pw".into();
        s.test_pending_cert();
        assert!(s.cert_test_ok && s.pending_cert_info.is_some());
        s.input2 = "api.example.com".into();
        assert!(s.import_pending_cert());
        let c = s.data.certificates[0].clone();
        assert_eq!((c.name.as_str(), c.host.as_str()), ("client", "api.example.com"));
        s.open_cert_test(&c.id);
        s.input1 = "pw".into();
        s.test_cert();
        assert!(s.cert_test_ok);
        s.delete_certificate(&c.id);
        assert!(s.data.certificates.is_empty());
    }

    #[test]
    fn settings_requests_tab() {
        let mut s = test_state();
        s.set_timeout_secs(0.2);
        assert_eq!(s.data.settings.timeout_ms, 1000);
        s.set_timeout_secs(45.0);
        assert_eq!(s.timeout_secs(), 45.0);
        s.set_skip_verify(true);
        s.set_follow_redirects(false);
        s.set_persist_body(false);
        let st = &s.data.settings;
        assert!(st.skip_verify && !st.follow_redirects && !st.persist_body);
    }

    #[test]
    fn copy_theme_names() {
        let mut s = test_state();
        let id = s.copy_theme("dusk").unwrap();
        assert_eq!(s.data.custom_themes[0].name, "Dusk copy");
        s.copy_theme(&id);
        assert_eq!(s.data.custom_themes[1].name, "Dusk copy 2");
        assert_eq!(s.data.settings.theme, s.data.custom_themes[1].id);
        s.delete_custom_theme(&s.data.custom_themes[1].id.clone());
        assert_eq!(s.data.settings.theme, "system");
    }

    #[test]
    fn dates() {
        assert_eq!(pretty_date("2027-03-05T10:00:00Z"), "5 Mar 2027");
        assert_eq!(pretty_date("2027-03-05T23:30:00-02:00"), "5 Mar 2027");
        assert_eq!(pretty_date("soon"), "soon");
        assert_eq!(expiry_state("2001-01-01T00:00:00Z"), "expired");
        assert_eq!(expiry_state("2999-01-01T00:00:00Z"), "ok");
        assert_eq!(expiry_state("x"), "");
        assert_eq!(pretty_history_time("2001-02-03T04:05:06Z"), "3 Feb 2001 \u{b7} 04:05");
        assert_eq!(media_label(""), "Binary file");
    }
}
