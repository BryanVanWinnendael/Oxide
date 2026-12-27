//! App state and every action that changes it. This is the Go `app` struct
//! minus the UI: views read it and call these methods, and tests drive it
//! without a window.

use crate::core::{self, Board, Card, Check, Column, CustomGradientPoint, CustomTheme, Data, Settings, Store, Workspace};
use crate::theme::{self, Palette};

pub type Confirm = Box<dyn FnOnce(&mut State)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Board,
    Workspaces,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modal {
    None,
    NewBoard,
    RenameBoard,
    RenameLane,
    LaneLimit,
    LaneRules,
    NewWorkspace,
    RenameWorkspace,
    Card,
    Confirm,
    Palette,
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
    pub ws_open: bool,

    // Board state.
    pub filter: String,
    pub label_filter: String,
    pub composer: String,
    pub card_draft: String,
    pub adding_lane: bool,
    pub lane_draft: String,
    pub check_draft: String,
    pub tag_draft: String,
    pub link_draft: String,
    pub link_kind: core::Link,
    pub focus_card: String,

    // Modal state.
    pub modal: Modal,
    pub modal_title: String,
    pub modal_error: String,
    pub modal_info: String,
    pub modal_target: String,
    pub input1: String,
    pub input2: String,
    pub confirm: Option<Confirm>,
    pub search: String,

    pub toasts: Vec<Toast>,
    /// The open theme editor's draft.
    pub editor: Option<crate::editor::Editor>,
    pub github: crate::connection::Connection,
    last_json: String,
    /// The clock for due dates; tests pin it.
    pub today: fn() -> jiff::civil::Date,
}

pub fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

pub fn count_cards(w: &Workspace) -> usize {
    w.boards.iter().map(|b| b.card_count()).sum()
}

/// "12 Dec", with the year only when it is not this year.
pub fn short_date(due: &str, today: jiff::civil::Date) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let Some(d) = core::parse_date(due) else { return due.to_string() };
    let m = MONTHS[(d.month() - 1) as usize];
    if d.year() == today.year() { format!("{} {m}", d.day()) } else { format!("{} {m} {}", d.day(), d.year()) }
}

impl State {
    pub fn new(store: Store, data: Data) -> State {
        let github = crate::connection::Connection::load(&store);
        State {
            store,
            data,
            page: Page::Board,
            system_dark: true,
            sidebar_collapsed: false,
            sidebar_w: crate::ui::SIDEBAR_DEFAULT_WIDTH,
            ws_open: false,
            filter: String::new(),
            label_filter: String::new(),
            composer: String::new(),
            card_draft: String::new(),
            adding_lane: false,
            lane_draft: String::new(),
            check_draft: String::new(),
            tag_draft: String::new(),
            link_draft: String::new(),
            link_kind: core::Link::BlockedBy,
            focus_card: String::new(),
            modal: Modal::None,
            modal_title: String::new(),
            modal_error: String::new(),
            modal_info: String::new(),
            modal_target: String::new(),
            input1: String::new(),
            input2: String::new(),
            confirm: None,
            search: String::new(),
            toasts: vec![],
            editor: None,
            github,
            last_json: String::new(),
            today: core::today,
        }
    }

    pub fn palette(&self) -> Palette {
        theme::resolve_palette(&self.data.settings, self.system_dark, &self.data.custom_themes)
    }

    pub fn ws(&self) -> Option<&Workspace> {
        self.data.workspace(&self.data.active_workspace)
    }
    pub fn ws_mut(&mut self) -> Option<&mut Workspace> {
        let id = self.data.active_workspace.clone();
        self.data.workspace_mut(&id)
    }
    pub fn board(&self) -> Option<&Board> {
        self.ws().and_then(|w| w.current())
    }
    pub fn board_mut(&mut self) -> Option<&mut Board> {
        self.ws_mut().and_then(|w| w.current_mut())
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

    // Appearance.

    pub fn set_theme(&mut self, id: &str) {
        self.data.settings.theme = id.into();
        if let Some(w) = self.ws_mut() {
            w.theme = id.into();
        }
        self.save();
    }

    pub fn set_accent(&mut self, id: &str) {
        self.data.settings.accent = id.into();
        self.save();
    }

    pub fn set_material(&mut self, material: &str) {
        self.data.settings.material = material.into();
        self.data.settings.acrylic = material == "acrylic";
        if let Some(w) = self.ws_mut() {
            w.material = material.into();
        }
        self.save();
    }

    pub fn set_compact(&mut self, on: bool) {
        self.data.settings.compact = on;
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
        if let Some(idx) = base.to_lowercase().rfind(" copy") {
            if idx > 0 {
                let tail = base[idx + 5..].trim();
                if tail.is_empty() || tail.bytes().all(|c| c.is_ascii_digit()) {
                    base = base[..idx].trim().to_string();
                }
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
        let Some(w) = self.data.workspace(id) else { return };
        self.data.active_workspace = w.id.clone();
        self.apply_workspace_appearance();
        self.close_popovers();
        self.page = Page::Board;
        self.modal = Modal::None;
        self.reset_board_state();
        self.save();
    }

    /// The workspace after or before the open one, going round at the ends.
    /// None when there is no other.
    pub fn workspace_beside(&self, next: bool) -> Option<String> {
        let all = &self.data.workspaces;
        if all.len() < 2 {
            return None;
        }
        let at = all.iter().position(|w| w.id == self.data.active_workspace)?;
        let to = if next { at + 1 } else { at + all.len() - 1 } % all.len();
        Some(all[to].id.clone())
    }

    pub fn apply_workspace_appearance(&mut self) {
        let Some(w) = self.ws().cloned() else { return };
        self.data.settings.theme = w.theme;
        self.data.settings.acrylic = w.material == "acrylic";
        self.data.settings.material = w.material;
    }

    pub fn new_workspace(&mut self, name: &str) {
        let mut name = name.trim();
        if name.is_empty() {
            name = "Untitled workspace";
        }
        let w = Workspace::new(name, &self.data.settings.theme, &self.data.settings.material);
        self.data.active_workspace = w.id.clone();
        self.data.workspaces.push(w);
        self.close_popovers();
        self.page = Page::Board;
        self.modal = Modal::None;
        self.reset_board_state();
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
        if let Some(i) = self.data.workspaces.iter().position(|w| w.id == id) {
            self.data.workspaces.remove(i);
            if self.data.active_workspace == id {
                self.data.active_workspace = self.data.workspaces[0].id.clone();
                self.apply_workspace_appearance();
            }
            self.save();
        }
    }

    // Boards.

    pub fn open_board(&mut self, id: &str) {
        let Some(w) = self.ws_mut() else { return };
        if w.board(id).is_none() {
            return;
        }
        w.active_board = id.into();
        self.close_popovers();
        self.page = Page::Board;
        self.reset_board_state();
        self.save();
    }

    pub fn reset_board_state(&mut self) {
        self.composer.clear();
        self.card_draft.clear();
        self.adding_lane = false;
        self.lane_draft.clear();
        self.filter.clear();
        self.label_filter.clear();
    }

    pub fn new_board(&mut self, name: &str) {
        let mut name = name.trim();
        if name.is_empty() {
            name = "Untitled board";
        }
        let Some(w) = self.ws_mut() else { return };
        let mut b = Board::new(name);
        b.color = core::LABEL_COLORS[w.boards.len() % core::LABEL_COLORS.len()].into();
        w.active_board = b.id.clone();
        w.boards.push(b);
        self.page = Page::Board;
        self.modal = Modal::None;
        self.reset_board_state();
        self.save();
    }

    pub fn rename_board(&mut self, id: &str, name: &str) {
        if let Some(b) = self.ws_mut().and_then(|w| w.board_mut(id)) {
            b.name = name.trim().into();
        }
        self.save();
    }

    pub fn set_board_color(&mut self, id: &str, key: &str) {
        if let Some(b) = self.ws_mut().and_then(|w| w.board_mut(id)) {
            b.color = key.into();
        }
        self.save();
    }

    pub fn delete_board(&mut self, id: &str) {
        let Some(w) = self.ws_mut() else { return };
        w.boards.retain(|b| b.id != id);
        if w.boards.is_empty() {
            w.boards.push(Board::new("Board"));
        }
        w.fix_current();
        self.reset_board_state();
        self.save();
    }

    pub fn duplicate_board(&mut self, id: &str) {
        let Some(w) = self.ws_mut() else { return };
        let Some(src) = w.board(id) else { return };
        let mut cp = src.clone();
        cp.id = core::new_id("board");
        cp.name = format!("{} copy", src.name);
        let mut ids = std::collections::HashMap::new();
        for col in &mut cp.columns {
            col.id = core::new_id("col");
            for card in &mut col.cards {
                let id = core::new_id("card");
                ids.insert(std::mem::replace(&mut card.id, id.clone()), id);
            }
        }
        for r in cp.columns.iter_mut().flat_map(|c| &mut c.cards).flat_map(|c| &mut c.relations) {
            if let Some(id) = ids.get(&r.card) {
                r.card = id.clone();
            }
        }
        w.active_board = cp.id.clone();
        w.boards.push(cp);
        self.page = Page::Board;
        self.reset_board_state();
        self.save();
    }

    pub fn move_board(&mut self, id: &str, before_id: &str) {
        if id == before_id {
            return;
        }
        let Some(w) = self.ws_mut() else { return };
        let Some(from) = w.boards.iter().position(|b| b.id == id) else { return };
        let moving = w.boards.remove(from);
        let at = w.boards.iter().position(|b| b.id == before_id).unwrap_or(w.boards.len());
        w.boards.insert(at, moving);
        self.save();
    }

    // Cards and lanes.

    /// Opens the composer in the first lane.
    pub fn new_card(&mut self) {
        let Some(first) = self.board().map(|b| b.columns.first().map(|c| c.id.clone())) else { return };
        self.close_popovers();
        self.page = Page::Board;
        match first {
            None => self.adding_lane = true,
            Some(id) => {
                self.composer = id;
                self.card_draft.clear();
            }
        }
    }

    /// Appends a card to a lane and returns its ID, or None for a blank title.
    pub fn add_card(&mut self, col_id: &str, title: &str) -> Option<String> {
        if title.trim().is_empty() {
            return None;
        }
        let today = (self.today)();
        let col = self.board_mut()?.column_mut(col_id)?;
        let mut card = Card::new(title);
        card.created_at = core::fmt_date(today);
        col.rules.apply(&mut card, today);
        let id = card.id.clone();
        col.cards.push(card);
        self.save();
        Some(id)
    }

    pub fn add_lane(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let Some(b) = self.board_mut() else { return };
        b.columns.push(Column { id: core::new_id("col"), name: name.into(), ..Default::default() });
        self.save();
    }

    pub fn rename_lane(&mut self, id: &str, name: &str) {
        if let Some(c) = self.board_mut().and_then(|b| b.column_mut(id)) {
            c.name = name.trim().into();
        }
        self.save();
    }

    pub fn set_lane_limit(&mut self, id: &str, limit: i32) {
        if let Some(c) = self.board_mut().and_then(|b| b.column_mut(id)) {
            c.limit = limit.max(0);
        }
        self.save();
    }

    // Lane rules, edited in the dialog of the lane `modal_target`.

    pub fn rules(&self) -> Option<&core::Rules> {
        self.board()?.column(&self.modal_target).map(|c| &c.rules)
    }

    pub fn edit_rules(&mut self, f: impl FnOnce(&mut core::Rules)) {
        let id = self.modal_target.clone();
        if let Some(c) = self.board_mut().and_then(|b| b.column_mut(&id)) {
            f(&mut c.rules);
        }
        self.save();
    }

    /// Reads the rules dialog's due field: a number of days, or none when it
    /// is empty. Err for anything else.
    pub fn due_days_draft(&self) -> Result<Option<i64>, ()> {
        match self.input2.trim() {
            "" => Ok(None),
            t => t.parse().ok().filter(|n| (0..=core::MAX_DUE_DAYS).contains(n)).map(Some).ok_or(()),
        }
    }

    /// Writes the due field into the rules when it is valid.
    pub fn apply_due_days_draft(&mut self) {
        if let Ok(days) = self.due_days_draft() {
            if self.rules().is_some_and(|r| r.due_days != days) {
                self.edit_rules(|r| r.due_days = days);
            }
        }
    }

    /// The tags the open dialog edits: a lane's rules, or a card.
    fn dialog_tags(&mut self) -> Option<&mut Vec<String>> {
        let id = self.modal_target.clone();
        match self.modal {
            Modal::LaneRules => self.board_mut()?.column_mut(&id).map(|c| &mut c.rules.tags),
            Modal::Card => self.card_mut(&id).map(|c| &mut c.tags),
            _ => None,
        }
    }

    pub fn add_tag(&mut self, text: &str) -> bool {
        let added = self.dialog_tags().is_some_and(|tags| core::add_tags(tags, text));
        if added {
            self.save();
        }
        added
    }

    pub fn remove_tag(&mut self, tag: &str) {
        if let Some(tags) = self.dialog_tags() {
            tags.retain(|t| t != tag);
        }
        self.save();
    }

    pub fn move_card(&mut self, card_id: &str, col_id: &str, before_id: &str) {
        if self.board_mut().is_some_and(|b| b.move_card(card_id, col_id, before_id)) {
            self.save();
        }
    }

    pub fn move_lane(&mut self, col_id: &str, before_id: &str) {
        if self.board_mut().is_some_and(|b| b.move_column(col_id, before_id)) {
            self.save();
        }
    }

    /// Moves a card one lane left (-1) or right (+1), to the top of that lane.
    pub fn move_card_by(&mut self, card_id: &str, dir: i32) {
        let Some(b) = self.board() else { return };
        let Some((_, col)) = b.find(card_id) else { return };
        let i = b.column_index(&col.id).unwrap() as i32 + dir;
        if i < 0 || i >= b.columns.len() as i32 {
            return;
        }
        let target = &b.columns[i as usize];
        let before = target.cards.first().map(|c| c.id.clone()).unwrap_or_default();
        let target = target.id.clone();
        self.move_card(card_id, &target, &before);
    }

    pub fn delete_card(&mut self, id: &str) {
        if self.board_mut().is_some_and(|b| b.delete_card(id)) {
            if self.modal_target == id && self.modal == Modal::Card {
                self.modal = Modal::None;
            }
            self.save();
        }
    }

    pub fn duplicate_card(&mut self, id: &str) {
        let Some(b) = self.board_mut() else { return };
        let Some(col) = b.columns.iter_mut().find(|c| c.cards.iter().any(|x| x.id == id)) else { return };
        let at = col.cards.iter().position(|c| c.id == id).unwrap();
        let mut cp = col.cards[at].clone();
        cp.id = core::new_id("card");
        cp.title = format!("{} copy", cp.title);
        cp.relations.clear();
        for ch in &mut cp.checklist {
            ch.id = core::new_id("chk");
        }
        col.cards.insert(at + 1, cp);
        self.save();
    }

    pub fn delete_lane(&mut self, id: &str) {
        if self.board_mut().is_some_and(|b| b.delete_column(id)) {
            if self.composer == id {
                self.composer.clear();
            }
            self.save();
        }
    }

    pub fn card_mut(&mut self, id: &str) -> Option<&mut Card> {
        self.board_mut()?.find_mut(id)
    }

    /// The custom colors this workspace uses, for picking one again.
    pub fn custom_colors(&self) -> Vec<String> {
        let mut found: Vec<String> = vec![];
        for b in self.ws().iter().flat_map(|w| &w.boards) {
            let lanes = b.columns.iter().flat_map(|c| std::iter::once(&c.rules.label).chain(c.cards.iter().map(|c| &c.label)));
            for key in std::iter::once(&b.color).chain(lanes) {
                if core::is_custom_color(key) && !found.contains(key) {
                    found.push(key.clone());
                }
            }
        }
        found
    }

    pub fn set_card_label(&mut self, id: &str, key: &str) {
        if let Some(c) = self.card_mut(id) {
            c.label = key.into();
        }
        self.save();
    }

    pub fn toggle_check(&mut self, card_id: &str, check_id: &str) {
        if let Some(ch) = self.card_mut(card_id).and_then(|c| c.checklist.iter_mut().find(|x| x.id == check_id)) {
            ch.done = !ch.done;
        }
        self.save();
    }

    // Relations, edited in the dialog of the card `modal_target`.

    /// The cards the relation field offers: those that match what is typed
    /// and have no link with this card yet.
    pub fn link_matches(&self) -> Vec<(&Card, &Column)> {
        let q = self.link_draft.trim().to_lowercase();
        let Some(b) = self.board().filter(|_| !q.is_empty()) else { return vec![] };
        let linked: Vec<&str> = b.links(&self.modal_target).iter().map(|(_, c, _)| c.id.as_str()).collect();
        b.columns
            .iter()
            .flat_map(|col| col.cards.iter().map(move |c| (c, col)))
            .filter(|(c, _)| c.id != self.modal_target && !linked.contains(&c.id.as_str()) && c.title.to_lowercase().contains(&q))
            .collect()
    }

    pub fn add_link(&mut self, other: &str) -> bool {
        let (id, kind) = (self.modal_target.clone(), self.link_kind);
        let added = self.board_mut().is_some_and(|b| b.link(&id, kind, other));
        if added {
            self.save();
        }
        added
    }

    pub fn remove_link(&mut self, other: &str) {
        let id = self.modal_target.clone();
        if let Some(b) = self.board_mut() {
            b.unlink(&id, other);
        }
        self.save();
    }

    pub fn add_check(&mut self, card_id: &str, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        let Some(c) = self.card_mut(card_id) else { return false };
        c.checklist.push(Check { id: core::new_id("chk"), text: text.into(), done: false });
        self.save();
        true
    }

    pub fn delete_check(&mut self, card_id: &str, check_id: &str) {
        if let Some(c) = self.card_mut(card_id) {
            c.checklist.retain(|x| x.id != check_id);
        }
        self.save();
    }

    // Filter.

    pub fn visible(&self, card: &Card) -> bool {
        if !self.label_filter.is_empty() && card.label != self.label_filter {
            return false;
        }
        card.matches(&self.filter)
    }

    pub fn filtering(&self) -> bool {
        !self.filter.trim().is_empty() || !self.label_filter.is_empty()
    }

    // Modals.

    pub fn close_popovers(&mut self) {
        self.ws_open = false;
    }

    pub fn open_card(&mut self, id: &str) {
        self.close_popovers();
        self.modal = Modal::Card;
        self.modal_target = id.into();
        self.modal_error.clear();
        self.check_draft.clear();
        self.tag_draft.clear();
        self.link_draft.clear();
        self.link_kind = core::Link::BlockedBy;
        self.input2 = self.board().and_then(|b| b.find(id)).map(|(c, _)| c.due.clone()).unwrap_or_default();
    }

    pub fn open_new_board(&mut self) {
        self.close_popovers();
        self.modal = Modal::NewBoard;
        self.input1.clear();
        self.modal_error.clear();
    }

    pub fn open_new_workspace(&mut self) {
        self.close_popovers();
        self.modal = Modal::NewWorkspace;
        self.input1.clear();
        self.modal_error.clear();
    }

    pub fn open_rename_workspace(&mut self, id: &str) {
        let Some(name) = self.data.workspaces.iter().find(|w| w.id == id).map(|w| w.name.clone()) else { return };
        self.close_popovers();
        self.modal = Modal::RenameWorkspace;
        self.modal_target = id.into();
        self.input1 = name;
        self.modal_error.clear();
    }

    pub fn open_rename_board(&mut self, id: &str) {
        let Some(name) = self.ws().and_then(|w| w.board(id)).map(|b| b.name.clone()) else { return };
        self.close_popovers();
        self.modal = Modal::RenameBoard;
        self.modal_target = id.into();
        self.input1 = name;
        self.modal_error.clear();
    }

    pub fn open_rename_lane(&mut self, id: &str) {
        let Some(name) = self.board().and_then(|b| b.column(id)).map(|c| c.name.clone()) else { return };
        self.close_popovers();
        self.modal = Modal::RenameLane;
        self.modal_target = id.into();
        self.input1 = name;
        self.modal_error.clear();
    }

    pub fn open_lane_limit(&mut self, id: &str) {
        let Some(limit) = self.board().and_then(|b| b.column(id)).map(|c| c.limit) else { return };
        self.close_popovers();
        self.modal = Modal::LaneLimit;
        self.modal_target = id.into();
        self.input1 = if limit > 0 { limit.to_string() } else { String::new() };
        self.modal_error.clear();
    }

    pub fn open_lane_rules(&mut self, id: &str) {
        let Some(days) = self.board().and_then(|b| b.column(id)).map(|c| c.rules.due_days) else { return };
        self.close_popovers();
        self.modal = Modal::LaneRules;
        self.modal_target = id.into();
        self.input2 = days.map(|n| n.to_string()).unwrap_or_default();
        self.check_draft.clear();
        self.tag_draft.clear();
        self.modal_error.clear();
    }

    pub fn open_palette(&mut self) {
        self.close_popovers();
        self.modal = Modal::Palette;
        self.search.clear();
    }

    pub fn open_confirm(&mut self, title: &str, message: &str, f: impl FnOnce(&mut State) + 'static) {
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

    pub fn close_modal(&mut self) {
        self.modal = Modal::None;
        self.confirm = None;
        self.modal_error.clear();
    }

    /// Submits the name-style modals (new/rename board, lane, workspace, limit).
    pub fn submit_modal(&mut self) {
        let value = self.input1.trim().to_string();
        let target = self.modal_target.clone();
        match self.modal {
            Modal::NewBoard | Modal::NewWorkspace => {
                if value.is_empty() {
                    self.modal_error = "Enter a name first.".into();
                    return;
                }
                if self.modal == Modal::NewBoard { self.new_board(&value) } else { self.new_workspace(&value) }
            }
            Modal::RenameBoard | Modal::RenameLane | Modal::RenameWorkspace => {
                if value.is_empty() {
                    self.modal_error = "The name cannot be empty.".into();
                    return;
                }
                match self.modal {
                    Modal::RenameBoard => self.rename_board(&target, &value),
                    Modal::RenameLane => self.rename_lane(&target, &value),
                    _ => self.rename_workspace(&target, &value),
                }
                self.modal = Modal::None;
            }
            Modal::LaneLimit => {
                let limit = if value.is_empty() { Some(0) } else { value.parse::<i32>().ok().filter(|n| *n >= 0) };
                match limit {
                    Some(n) => {
                        self.set_lane_limit(&target, n);
                        self.modal = Modal::None;
                    }
                    None => self.modal_error = "Enter a whole number, or leave it empty.".into(),
                }
            }
            _ => {}
        }
    }

    /// Writes the card dialog's due field into the card when it is a valid
    /// date or empty. Returns the hint for a bad date.
    pub fn apply_due_draft(&mut self) -> Option<String> {
        let id = self.modal_target.clone();
        let due = self.input2.trim().to_string();
        if !due.is_empty() && core::parse_date(&due).is_none() {
            let example = core::fmt_date((self.today)());
            return Some(format!("Write the due date as YYYY-MM-DD, for example {example}."));
        }
        if let Some(c) = self.card_mut(&id) {
            if c.due != due {
                c.due = due;
                self.save();
            }
        }
        None
    }

    // Backup.

    pub fn export_json(&self) -> String {
        core::to_json(&self.data).unwrap_or_default()
    }

    pub fn restore_backup(&mut self, bytes: &[u8]) {
        match core::parse_backup(bytes) {
            Err(e) => self.toast("Restore failed", &e.to_string(), "error"),
            Ok(d) => {
                self.open_confirm(
                    "Replace all data?",
                    "The backup restores every workspace, board, theme and setting. Your current data will be replaced.",
                    move |s| {
                        s.data = d;
                        s.page = Page::Board;
                        s.reset_board_state();
                        s.save();
                        s.toast("Backup restored", "Your Oxide Board data was restored.", "success");
                    },
                );
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn test_state() -> State {
        let dir = std::env::temp_dir().join(format!("oxideboard-state-{}", core::new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = State::new(Store::new(&dir, dir.join("oxideboard.json")), core::default_data());
        s.today = || jiff::civil::date(2026, 12, 12);
        s
    }

    fn lane_ids(s: &State, col: &str) -> String {
        s.board().unwrap().column(col).unwrap().cards.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(",")
    }

    #[test]
    fn new_card_opens_first_lane_and_adds() {
        let mut s = test_state();
        s.new_card();
        assert_eq!(s.composer, "col_home_todo");
        let id = s.add_card("col_home_todo", "Fix the doorbell").unwrap();
        let col = s.board().unwrap().column("col_home_todo").unwrap();
        assert_eq!(col.cards.len(), 4);
        assert_eq!(col.cards[3].id, id);
        assert_eq!(col.cards[3].created_at, "2026-12-12");
        assert!(s.add_card("col_home_todo", "   ").is_none());
    }

    #[test]
    fn lane_rules_fill_new_cards_only() {
        let mut s = test_state();
        let before = s.board().unwrap().find("card_bike").unwrap().0.clone();
        s.open_lane_rules("col_home_todo");
        s.edit_rules(|r| {
            r.label = "green".into();
            r.checklist = vec!["Measure".into(), "Buy".into()];
        });
        assert!(s.add_tag("home, #garden"));
        s.input2 = "20".into();
        s.apply_due_days_draft();
        for bad in ["soon", "-1", "1.5", "99999"] {
            s.input2 = bad.into();
            assert!(s.due_days_draft().is_err());
            s.apply_due_days_draft();
        }
        assert_eq!(s.rules().unwrap().due_days, Some(20));

        let id = s.add_card("col_home_todo", "Fix the doorbell").unwrap();
        let c = s.board().unwrap().find(&id).unwrap().0.clone();
        assert_eq!((c.label.as_str(), c.due.as_str()), ("green", "2027-01-01"));
        assert_eq!(c.tags, ["home", "garden"]);
        assert_eq!(c.checklist.iter().map(|x| (x.text.as_str(), x.done)).collect::<Vec<_>>(), [("Measure", false), ("Buy", false)]);
        assert_ne!(c.checklist[0].id, c.checklist[1].id);

        // Cards that were there stay as they are, also when moved in.
        assert_eq!(s.board().unwrap().find("card_bike").unwrap().0, &before);
        s.move_card("card_bike", "col_home_doing", "");
        s.move_card("card_bike", "col_home_todo", "");
        assert_eq!(s.board().unwrap().find("card_bike").unwrap().0, &before);
        // Other lanes have no rules.
        let other = s.add_card("col_home_doing", "Plain").unwrap();
        let c = s.board().unwrap().find(&other).unwrap().0;
        assert!(c.label.is_empty() && c.tags.is_empty() && c.due.is_empty() && c.checklist.is_empty());

        // The rules are saved with the lane.
        let bytes = s.export_json();
        let back = core::parse_backup(bytes.as_bytes()).unwrap();
        assert_eq!(back.workspaces, s.data.workspaces);

        s.input2.clear();
        s.apply_due_days_draft();
        s.remove_tag("home");
        assert_eq!((s.rules().unwrap().due_days, s.rules().unwrap().tags.len()), (None, 1));
    }

    #[test]
    fn custom_colors_are_offered_again() {
        let mut s = test_state();
        assert!(s.custom_colors().is_empty());
        s.set_card_label("card_bike", "#12ab9f");
        s.set_card_label("card_paint", "#12ab9f");
        s.set_card_label("card_shelf", "red");
        let id = s.board().unwrap().id.clone();
        s.set_board_color(&id, "#00ff00");
        assert_eq!(s.custom_colors(), ["#00ff00", "#12ab9f"]);
        s.label_filter = "#12ab9f".into();
        let shown = s.board().unwrap().columns.iter().flat_map(|c| &c.cards).filter(|c| s.visible(c)).count();
        assert_eq!(shown, 2);
        let back = core::parse_backup(s.export_json().as_bytes()).unwrap();
        assert_eq!(back.workspaces, s.data.workspaces);
    }

    #[test]
    fn relations_are_picked_saved_and_copied() {
        let mut s = test_state();
        s.open_card("card_bike");
        assert!(s.link_matches().is_empty());
        let title = s.board().unwrap().find("card_paint").unwrap().0.title.to_uppercase();
        s.link_draft = title;
        assert_eq!(s.link_matches().iter().map(|(c, _)| c.id.as_str()).collect::<Vec<_>>(), ["card_paint"]);
        assert!(s.add_link("card_paint"));
        assert!(s.link_matches().is_empty());
        let back = core::parse_backup(s.export_json().as_bytes()).unwrap();
        assert_eq!(back.workspaces, s.data.workspaces);

        // A copied card starts without links; a copied board links its own cards.
        s.duplicate_card("card_bike");
        assert_eq!(s.board().unwrap().links("card_paint").len(), 1);
        let first = s.board().unwrap().id.clone();
        s.duplicate_board(&first);
        let b = s.board().unwrap();
        assert_ne!(b.id, first);
        let bike = b.columns.iter().flat_map(|c| &c.cards).find(|c| !c.relations.is_empty()).unwrap();
        assert_eq!(b.links(&bike.id).len(), 1);

        s.open_board(&first);
        s.open_card("card_paint");
        s.remove_link("card_bike");
        assert!(s.board().unwrap().links("card_bike").is_empty());
    }

    #[test]
    fn card_tags_do_not_touch_the_lane() {
        let mut s = test_state();
        s.open_card("card_paint");
        assert!(s.add_tag("hall"));
        assert_eq!(s.board().unwrap().find("card_paint").unwrap().0.tags, ["hall"]);
        assert!(s.board().unwrap().columns.iter().all(|c| c.rules.is_empty()));
        s.filter = "#hall".into();
        let c = s.board().unwrap().find("card_paint").unwrap().0;
        assert!(s.visible(c));
    }

    #[test]
    fn drag_card_to_another_lane() {
        let mut s = test_state();
        s.move_card("card_bike", "col_home_done", "card_gutter");
        assert_eq!(lane_ids(&s, "col_home_done"), "card_bike,card_gutter");
        assert_eq!(lane_ids(&s, "col_home_todo"), "card_paint,card_shelf");
    }

    #[test]
    fn card_edits_and_due_hint() {
        let mut s = test_state();
        s.open_card("card_paint");
        assert_eq!(s.modal, Modal::Card);
        s.toggle_check("card_paint", "chk1");
        assert!(s.board().unwrap().find("card_paint").unwrap().0.checklist[0].done);
        s.set_card_label("card_paint", "green");
        s.input2 = "next week".into();
        assert_eq!(
            s.apply_due_draft().as_deref(),
            Some("Write the due date as YYYY-MM-DD, for example 2026-12-12.")
        );
        assert_eq!(s.board().unwrap().find("card_paint").unwrap().0.due, "2026-12-20");
        s.input2 = "2026-12-24".into();
        assert!(s.apply_due_draft().is_none());
        let c = s.board().unwrap().find("card_paint").unwrap().0;
        assert_eq!((c.label.as_str(), c.due.as_str()), ("green", "2026-12-24"));
    }

    #[test]
    fn switch_workspace_shows_its_board() {
        let mut s = test_state();
        s.switch_workspace("ws_studio");
        assert_eq!(s.data.active_workspace, "ws_studio");
        assert_eq!(s.board().unwrap().name, "Product launch");
    }

    #[test]
    fn workspace_beside_goes_round() {
        let mut s = test_state();
        s.new_workspace("Third");
        let ids: Vec<_> = s.data.workspaces.iter().map(|w| w.id.clone()).collect();
        assert_eq!(ids.len(), 3);
        for (i, id) in ids.iter().enumerate() {
            s.switch_workspace(id);
            assert_eq!(s.workspace_beside(true).as_ref(), Some(&ids[(i + 1) % 3]));
            assert_eq!(s.workspace_beside(false).as_ref(), Some(&ids[(i + 2) % 3]));
        }
        s.data.workspaces.truncate(1);
        s.data.active_workspace = ids[0].clone();
        assert_eq!(s.workspace_beside(true), None);
    }

    #[test]
    fn filter_hides_cards() {
        let mut s = test_state();
        s.filter = "garden".into();
        let b = s.board().unwrap();
        let shown: Vec<_> = b.columns.iter().flat_map(|c| &c.cards).filter(|c| s.visible(c)).map(|c| c.id.as_str()).collect();
        assert_eq!(shown, ["card_garden"]);
        assert!(s.filtering());
    }

    #[test]
    fn new_board_and_lane() {
        let mut s = test_state();
        s.open_new_board();
        assert_eq!(s.modal, Modal::NewBoard);
        s.input1 = "Garage".into();
        s.submit_modal();
        let b = s.board().unwrap();
        assert_eq!((b.name.as_str(), b.columns.len()), ("Garage", 3));
        assert_eq!(s.ws().unwrap().boards.len(), 3);
        assert_eq!(s.modal, Modal::None);
        s.add_lane("Blocked");
        assert_eq!(s.board().unwrap().columns[3].name, "Blocked");
    }

    #[test]
    fn backup_restore_asks_first() {
        let mut s = test_state();
        let backup = s.export_json();
        s.data.workspaces[0].name = "Changed".into();
        s.restore_backup(backup.as_bytes());
        assert_eq!(s.modal, Modal::Confirm);
        s.run_confirm();
        assert_eq!(s.data.workspaces[0].name, "Personal");
    }

    #[test]
    fn lane_limit_validates() {
        let mut s = test_state();
        s.open_lane_limit("col_home_doing");
        assert_eq!(s.input1, "3");
        s.input1 = "two".into();
        s.submit_modal();
        assert!(!s.modal_error.is_empty());
        s.input1 = "".into();
        s.submit_modal();
        assert_eq!(s.board().unwrap().column("col_home_doing").unwrap().limit, 0);
    }

    #[test]
    fn copy_theme_names() {
        let mut s = test_state();
        let id = s.copy_theme("dusk").unwrap();
        assert_eq!(s.data.custom_themes[0].name, "Dusk copy");
        assert_eq!(s.data.custom_themes[0].gradient_points.len(), 3);
        s.copy_theme(&id);
        assert_eq!(s.data.custom_themes[1].name, "Dusk copy 2");
        assert_eq!(s.data.settings.theme, s.data.custom_themes[1].id);
    }

    #[test]
    fn short_dates() {
        let today = jiff::civil::date(2026, 12, 12);
        assert_eq!(short_date("2026-12-20", today), "20 Dec");
        assert_eq!(short_date("2027-02-01", today), "1 Feb 2027");
        assert_eq!(short_date("soon", today), "soon");
    }
}
