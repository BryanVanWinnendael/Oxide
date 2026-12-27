//! The GPUI views. Layout values follow the Go app's MyGo views; one
//! `MainView` owns the app state and every view reads it.

mod board;
mod color_picker;
mod gfx;
mod github;
pub mod kit;
mod menu;
mod modals;
mod pages;
mod settings;
mod theme_editor;
mod toasts;
pub mod winstate;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{InputEvent, InputState, TextareaState};
use gpui_component::scroll::ScrollableElement;

use crate::state::{Modal, Page, State, count_cards, plural};
use crate::theme::{self, Color, Palette, contrast_text};
use kit::*;
pub use menu::Menu;

pub const SIDEBAR_DEFAULT_WIDTH: f32 = 254.0;
pub const SIDEBAR_MIN_WIDTH: f32 = 190.0;

actions!(
    oxide_board,
    [Dismiss, CommandPalette, NewCard, NewBoard, NewWorkspace, FocusFilter, OpenSettings, ToggleSidebar, ShowBoard, ShowWorkspaces, NextWorkspace, PreviousWorkspace]
);

/// Opens the workspace at this place in the list, counted from 0.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = oxide_board, no_json)]
pub struct OpenWorkspace(pub usize);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, None),
        KeyBinding::new("ctrl-space", CommandPalette, None),
        KeyBinding::new("ctrl-n", NewCard, None),
        KeyBinding::new("ctrl-b", NewBoard, None),
        KeyBinding::new("ctrl-shift-n", NewWorkspace, None),
        KeyBinding::new("ctrl-f", FocusFilter, None),
        KeyBinding::new("ctrl-t", OpenSettings, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-s", ToggleSidebar, None),
        KeyBinding::new("ctrl-tab", NextWorkspace, None),
        KeyBinding::new("ctrl-shift-tab", PreviousWorkspace, None),
    ]);
    bind_number_keys(cx);
    let mut bound = vec![cx.keyboard_layout().id().to_string()];
    cx.on_keyboard_layout_change(move |cx| {
        let id = cx.keyboard_layout().id().to_string();
        if !bound.contains(&id) {
            bound.push(id);
            bind_number_keys(cx);
        }
    })
    .detach();
}

/// Binds the number row by position: on a layout like AZERTY those keys type
/// other characters, and a binding for "1" would never match.
fn bind_number_keys(cx: &mut App) {
    let mut keys: Vec<(String, Box<dyn Action>)> =
        vec![("ctrl-1".into(), Box::new(ShowBoard)), ("ctrl-2".into(), Box::new(ShowWorkspaces))];
    keys.extend((0..9).map(|i| (format!("alt-{}", i + 1), Box::new(OpenWorkspace(i)) as Box<dyn Action>)));
    let bindings: Vec<_> = keys.into_iter().filter_map(|(k, action)| KeyBinding::load(&k, action, None, true, None, cx).ok()).collect();
    cx.bind_keys(bindings);
}

/// The values a drag carries. A lane takes cards, the lane strip takes
/// lanes, a sidebar row takes boards.
#[derive(Clone)]
pub struct CardDrag(pub String);
#[derive(Clone)]
pub struct LaneDrag(pub String);
#[derive(Clone)]
pub struct BoardDrag(pub String);

/// The picture that follows the pointer during a drag.
pub struct Ghost(Rc<dyn Fn() -> AnyElement>);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        (self.0)()
    }
}

pub struct Inputs {
    pub filter: Entity<InputState>,
    pub card_draft: Entity<InputState>,
    pub lane_draft: Entity<InputState>,
    pub name: Entity<InputState>,
    pub card_title: Entity<InputState>,
    pub card_desc: Entity<TextareaState>,
    pub due: Entity<InputState>,
    pub check: Entity<InputState>,
    pub tag: Entity<InputState>,
    pub link: Entity<InputState>,
    pub color: Entity<InputState>,
    pub search: Entity<InputState>,
}

pub struct MainView {
    pub s: State,
    pub pal: Palette,
    focus: FocusHandle,
    pub inp: Inputs,
    pub rects: Rects,
    pub menu: Option<Menu>,
    menu_seq: usize,
    color_pick: Option<color_picker::ColorPick>,
    theme_key: String,

    // What the last frame showed, to notice opens and set up their inputs.
    seen_modal: Modal,
    seen_target: String,
    seen_composer: String,
    seen_adding_lane: bool,
    seen_theme_mode: bool,
    modal_seq: usize,
    pub focus_filter: bool,

    // Drag state.
    pub dragging: Rc<RefCell<String>>,
    pub card_drop: Option<(String, String)>,
    pub lane_drop: Option<String>,
    pub board_drop: Option<(String, bool)>,

    // Sidebar.
    side_anim: Option<(Instant, f32, f32)>,
    side_expanded: f32,
    resizing: bool,
    ws_seq: usize,
    /// The open workspace and the one before it, so the dots can move between them.
    ws_dots: (String, String),

    // Command palette.
    pub theme_mode: bool,
    pub preview_base: String,
    pub preview_last: String,

    pub settings: Option<AnyWindowHandle>,
    pub settings_tab: String,
    pub github_fields: Option<github::Fields>,
    pub settings_w: f32,
    pub settings_resizing: bool,
    pub material_open: bool,
    pub editor: Option<AnyWindowHandle>,
    pub toast_timer: Option<Instant>,
    pub boot: Instant,
    material_applied: String,
    _subs: Vec<Subscription>,
}

fn new_input(window: &mut Window, cx: &mut Context<MainView>, placeholder: &str) -> Entity<InputState> {
    let placeholder = placeholder.to_string();
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

impl MainView {
    pub fn new(s: State, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inp = Inputs {
            filter: new_input(window, cx, "Filter cards  Ctrl+F"),
            card_draft: new_input(window, cx, "Card title"),
            lane_draft: new_input(window, cx, "Lane name"),
            name: new_input(window, cx, "Give it a name"),
            card_title: new_input(window, cx, "Card title"),
            card_desc: cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 10).placeholder("Add more detail")),
            due: new_input(window, cx, "YYYY-MM-DD"),
            check: new_input(window, cx, "Add an item"),
            tag: new_input(window, cx, "Add a tag"),
            color: new_input(window, cx, "#4a8cf0 or rgb(74, 140, 240)"),
            link: new_input(window, cx, "Find a card on this board"),
            search: new_input(window, cx, "Type a command…"),
        };
        let mut subs = vec![];
        let mut sync = |e: &Entity<InputState>,
                        change: fn(&mut MainView, String),
                        enter: Option<fn(&mut MainView, &mut Window, &mut Context<MainView>)>| {
            subs.push(cx.subscribe_in(e, window, move |this, st, ev: &InputEvent, window, cx| {
                match ev {
                    InputEvent::Change => {
                        let v = st.read(cx).value().to_string();
                        change(this, v);
                    }
                    InputEvent::PressEnter { .. } => {
                        if let Some(f) = enter {
                            f(this, window, cx);
                        }
                    }
                    _ => return,
                }
                cx.notify();
            }));
        };
        sync(&inp.filter, |t, v| t.s.filter = v, None);
        sync(&inp.card_draft, |t, v| t.s.card_draft = v, Some(Self::submit_card_draft));
        sync(&inp.lane_draft, |t, v| t.s.lane_draft = v, Some(Self::submit_lane_draft));
        sync(&inp.name, |t, v| t.s.input1 = v, Some(|t, _, _| t.s.submit_modal()));
        sync(
            &inp.card_title,
            |t, v| {
                let id = t.s.modal_target.clone();
                if let Some(c) = t.s.card_mut(&id) {
                    c.title = v;
                }
                t.s.autosave();
            },
            None,
        );
        sync(
            &inp.due,
            |t, v| {
                t.s.input2 = v;
                match t.s.modal {
                    Modal::LaneRules => t.s.apply_due_days_draft(),
                    Modal::Card => {
                        let _ = t.s.apply_due_draft();
                    }
                    _ => {}
                }
            },
            None,
        );
        sync(&inp.check, |t, v| t.s.check_draft = v, Some(Self::submit_check));
        sync(&inp.color, Self::type_picked_color, Some(Self::use_picked_color));
        sync(&inp.link, |t, v| t.s.link_draft = v, Some(Self::submit_link));
        sync(&inp.tag, |t, v| t.s.tag_draft = v, Some(Self::submit_tag));
        sync(&inp.search, |t, v| t.s.search = v, Some(Self::run_first_command));
        subs.push(cx.subscribe_in(&inp.card_desc, window, |this, st, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                let v = st.read(cx).value().to_string();
                let id = this.s.modal_target.clone();
                if let Some(c) = this.s.card_mut(&id) {
                    c.description = v;
                }
                this.s.autosave();
                cx.notify();
            }
        }));
        subs.push(cx.observe_window_appearance(window, |_, _, cx| cx.notify()));

        Self::start_sync_timer(cx);

        let side_w = s.sidebar_w;
        let pal = s.palette();
        MainView {
            s,
            pal,
            focus: cx.focus_handle(),
            inp,
            rects: Rects::default(),
            menu: None,
            menu_seq: 0,
            color_pick: None,
            theme_key: String::new(),
            seen_modal: Modal::None,
            seen_target: String::new(),
            seen_composer: String::new(),
            seen_adding_lane: false,
            seen_theme_mode: false,
            modal_seq: 0,
            focus_filter: false,
            dragging: Rc::default(),
            card_drop: None,
            lane_drop: None,
            board_drop: None,
            side_anim: None,
            side_expanded: side_w,
            resizing: false,
            ws_seq: 0,
            ws_dots: Default::default(),
            theme_mode: false,
            preview_base: String::new(),
            preview_last: String::new(),
            settings: None,
            settings_tab: String::new(),
            github_fields: None,
            settings_w: settings::SETTINGS_RAIL_DEFAULT_WIDTH,
            settings_resizing: false,
            material_open: false,
            editor: None,
            toast_timer: None,
            boot: Instant::now(),
            material_applied: String::new(),
            _subs: subs,
        }
    }

    pub fn focus_root(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    // Theme.

    /// Which window shows the overlays: 3 theme editor, 2 settings, 1 main.
    pub fn top_window(&self) -> u8 {
        if self.editor.is_some() {
            3
        } else if self.settings.is_some() {
            2
        } else {
            1
        }
    }

    /// The window chrome: its background and the gradient above it
    /// (paintChrome). Over a material the background is a tinted scrim.
    pub fn chrome(&self, p: &Palette) -> (Hsla, Option<Div>) {
        let vibrancy = matches!(self.s.data.settings.material.as_str(), "acrylic" | "mica");
        if vibrancy {
            (hx(p.bg.alpha(0.46)), gfx::chrome_fill(p, 0.75, 0.0))
        } else {
            (hx(p.bg), gfx::chrome_fill(p, 2.0, 0.0))
        }
    }

    /// Opens the theme editor on a custom theme, or on a new one.
    pub fn open_theme_editor(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(h) = self.editor {
            let _ = h.update(cx, |_, window, _| window.activate_window());
            return;
        }
        let p = self.pal.clone();
        self.s.open_editor(id.as_deref(), &p);
        cx.notify();
        let main = cx.entity();
        cx.defer(move |cx| theme_editor::ThemeEditorView::open(main, cx));
    }

    pub(super) fn sync_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.s.system_dark = !matches!(window.appearance(), WindowAppearance::Light | WindowAppearance::VibrantLight);
        let mut p = self.s.palette();
        if matches!(self.s.data.settings.material.as_str(), "acrylic" | "mica") {
            p = theme::vibrancy_palette(p);
        }
        let key = format!(
            "{}|{}|{}|{}|{}|{}|{}",
            p.id,
            p.accent.to_hex(),
            p.text.to_hex(),
            p.field.to_hex(),
            p.border.to_hex(),
            p.muted.to_hex(),
            p.panel.to_hex()
        );
        if key != self.theme_key {
            self.theme_key = key;
            apply_component_theme(&p, cx);
        }
        self.pal = p;
    }

    // Inputs follow the state when a dialog, composer or lane form opens.

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let modal_changed = self.s.modal != self.seen_modal
            || self.s.modal_target != self.seen_target
            || self.theme_mode != self.seen_theme_mode;
        if modal_changed {
            let opened = self.s.modal;
            self.seen_modal = opened;
            self.seen_target = self.s.modal_target.clone();
            self.seen_theme_mode = self.theme_mode;
            if opened != Modal::None {
                self.modal_seq += 1;
            }
            let input1 = self.s.input1.clone();
            let (title, desc) = self
                .s
                .board()
                .and_then(|b| b.find(&self.s.modal_target))
                .map(|(c, _)| (c.title.clone(), c.description.clone()))
                .unwrap_or_default();
            let due = self.s.input2.clone();
            cx.defer_in(window, move |this, window, cx| {
                match opened {
                    Modal::NewBoard | Modal::NewWorkspace | Modal::RenameBoard | Modal::RenameLane | Modal::RenameWorkspace | Modal::LaneLimit => {
                        let ph = match opened {
                            Modal::RenameBoard => "Board name",
                            Modal::RenameLane => "Lane name",
                            Modal::RenameWorkspace => "Workspace name",
                            Modal::LaneLimit => "No limit",
                            _ => "Give it a name",
                        };
                        this.inp.name.update(cx, |st, cx| {
                            st.set_placeholder(ph, window, cx);
                            st.set_value(input1, window, cx);
                            st.focus(window, cx);
                        });
                    }
                    Modal::Card => {
                        this.inp.card_title.update(cx, |st, cx| st.set_value(title, window, cx));
                        this.inp.card_desc.update(cx, |st, cx| st.set_value(desc, window, cx));
                        this.reset_detail_inputs("YYYY-MM-DD", due, window, cx);
                        this.focus_root(window, cx);
                    }
                    Modal::LaneRules => {
                        this.reset_detail_inputs("Days", due, window, cx);
                        this.focus_root(window, cx);
                    }
                    Modal::Palette => {
                        this.inp.search.update(cx, |st, cx| {
                            st.set_value("", window, cx);
                            st.focus(window, cx);
                        });
                    }
                    Modal::Confirm => this.focus_root(window, cx),
                    Modal::None => this.focus_root(window, cx),
                }
                cx.notify();
            });
        }
        if self.s.composer != self.seen_composer {
            self.seen_composer = self.s.composer.clone();
            let open = !self.s.composer.is_empty();
            cx.defer_in(window, move |this, window, cx| {
                if open {
                    this.inp.card_draft.update(cx, |st, cx| {
                        st.set_value("", window, cx);
                        st.focus(window, cx);
                    });
                } else if this.s.modal == Modal::None {
                    this.focus_root(window, cx);
                }
            });
        }
        if self.s.adding_lane != self.seen_adding_lane {
            self.seen_adding_lane = self.s.adding_lane;
            let open = self.s.adding_lane;
            cx.defer_in(window, move |this, window, cx| {
                if open {
                    this.inp.lane_draft.update(cx, |st, cx| {
                        st.set_value("", window, cx);
                        st.focus(window, cx);
                    });
                } else if this.s.modal == Modal::None {
                    this.focus_root(window, cx);
                }
            });
        }
        if self.inp.filter.read(cx).value().as_ref() != self.s.filter.as_str() {
            let v = self.s.filter.clone();
            cx.defer_in(window, move |this, window, cx| {
                this.inp.filter.update(cx, |st, cx| st.set_value(v, window, cx));
            });
        }
        if self.focus_filter && self.s.page == Page::Board && self.s.modal == Modal::None {
            self.focus_filter = false;
            cx.defer_in(window, |this, window, cx| {
                this.inp.filter.update(cx, |st, cx| st.focus(window, cx));
            });
        }
    }

    // Input submissions.

    fn submit_card_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let col = self.s.composer.clone();
        let draft = self.s.card_draft.clone();
        if self.s.add_card(&col, &draft).is_some() {
            self.s.card_draft.clear();
            self.inp.card_draft.update(cx, |st, cx| st.set_value("", window, cx));
        }
    }

    fn submit_lane_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.s.lane_draft.clone();
        if draft.trim().is_empty() {
            return;
        }
        self.s.add_lane(&draft);
        self.s.lane_draft.clear();
        self.inp.lane_draft.update(cx, |st, cx| st.set_value("", window, cx));
    }

    /// Prepares the fields the card and the lane rules dialogs share.
    fn reset_detail_inputs(&self, due_hint: &'static str, due: String, window: &mut Window, cx: &mut Context<Self>) {
        self.inp.due.update(cx, |st, cx| {
            st.set_placeholder(due_hint, window, cx);
            st.set_value(due, window, cx);
        });
        for input in [&self.inp.check, &self.inp.tag, &self.inp.link] {
            input.update(cx, |st, cx| st.set_value("", window, cx));
        }
    }

    fn submit_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.s.modal_target.clone();
        let draft = self.s.check_draft.trim().to_string();
        let added = if self.s.modal == Modal::LaneRules {
            if !draft.is_empty() {
                self.s.edit_rules(|r| r.checklist.push(draft.clone()));
            }
            !draft.is_empty()
        } else {
            self.s.add_check(&id, &draft)
        };
        if added {
            self.s.check_draft.clear();
            self.inp.check.update(cx, |st, cx| st.set_value("", window, cx));
        }
    }

    fn submit_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.s.tag_draft.clone();
        if self.s.add_tag(&draft) {
            self.s.tag_draft.clear();
            self.inp.tag.update(cx, |st, cx| st.set_value("", window, cx));
        }
    }

    /// Enter in the relation field links the first card it offers.
    fn submit_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.s.link_matches().first().map(|(c, _)| c.id.clone()) {
            self.link_card(&id, window, cx);
        }
    }

    pub(super) fn link_card(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.s.add_link(id) {
            self.s.link_draft.clear();
            self.inp.link.update(cx, |st, cx| st.set_value("", window, cx));
        }
    }

    /// The Done button of a dialog with details: a tag or item that was typed
    /// but not added yet still counts.
    fn finish_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_tag(window, cx);
        self.submit_check(window, cx);
        self.close_modal();
    }

    // Actions shared by shortcuts, buttons and menus.

    pub fn toggle_sidebar(&mut self) {
        let now = self.current_side_width();
        self.s.sidebar_collapsed = !self.s.sidebar_collapsed;
        if self.s.sidebar_collapsed {
            if self.side_anim.is_none() {
                self.side_expanded = self.s.sidebar_w.max(SIDEBAR_MIN_WIDTH);
            }
            self.side_anim = Some((Instant::now(), now, 0.0));
        } else {
            self.side_anim = Some((Instant::now(), now, self.side_expanded));
        }
    }

    fn current_side_width(&self) -> f32 {
        if let Some((start, from, to)) = self.side_anim {
            let t = (start.elapsed().as_secs_f32() / 0.2).min(1.0);
            return from + (to - from) * ease_out(t);
        }
        if self.s.sidebar_collapsed { 0.0 } else { self.s.sidebar_w.max(SIDEBAR_MIN_WIDTH) }
    }

    fn side_width(&mut self, window: &mut Window) -> f32 {
        if let Some((start, _, to)) = self.side_anim {
            if start.elapsed() >= Duration::from_millis(200) {
                self.side_anim = None;
                if !self.s.sidebar_collapsed {
                    self.s.sidebar_w = to;
                }
                return to;
            }
            window.request_animation_frame();
        }
        self.current_side_width()
    }

    pub fn open_palette(&mut self) {
        self.menu = None;
        self.s.open_palette();
        self.theme_mode = false;
        self.s.modal_error.clear();
    }

    pub fn set_page(&mut self, page: Page) {
        self.s.close_popovers();
        self.menu = None;
        self.s.page = page;
    }

    /// Switches workspace from the keyboard. An open dialog keeps the keys, so
    /// a shortcut never throws away what is being typed there.
    fn switch_from_keys(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let Some(id) = id else { return };
        if self.s.modal != Modal::None || self.color_pick.is_some() {
            return;
        }
        self.menu = None;
        if self.s.data.active_workspace == id {
            self.set_page(Page::Board);
        } else {
            self.s.switch_workspace(&id);
        }
        cx.notify();
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.s.close_popovers();
        self.menu = None;
        let _ = window;
        if let Some(h) = self.settings {
            let _ = h.update(cx, |_, window, _| window.activate_window());
            return;
        }
        if self.settings_tab.is_empty() {
            self.settings_tab = "appearance".into();
        }
        let main = cx.entity();
        // Opening reads this view, so it waits until this update is done.
        cx.defer(move |cx| settings::SettingsView::open(main, cx));
    }

    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            self.menu = None;
        } else if self.color_pick.is_some() {
            self.close_color_picker(window, cx);
        } else if self.s.ws_open {
            self.s.ws_open = false;
        } else if self.s.modal != Modal::None {
            self.close_modal();
        } else if !self.s.composer.is_empty() || self.s.adding_lane {
            self.s.composer.clear();
            self.s.adding_lane = false;
        } else {
            cx.propagate();
            return;
        }
        let _ = window;
        cx.notify();
    }

    /// Closes the open dialog the way its close button does.
    pub fn close_modal(&mut self) {
        if self.s.modal == Modal::Card {
            let id = self.s.modal_target.clone();
            if let Some(c) = self.s.card_mut(&id) {
                if c.title.trim().is_empty() {
                    c.title = "Untitled card".into();
                }
            }
            self.s.save();
        }
        if self.s.modal == Modal::Palette {
            self.end_theme_preview();
        }
        self.s.close_modal();
        self.s.modal_info.clear();
    }

    pub fn end_theme_preview(&mut self) {
        if !self.preview_last.is_empty() {
            self.s.data.settings.theme = self.preview_base.clone();
            self.preview_last.clear();
        }
        self.theme_mode = false;
        self.s.search.clear();
    }

    // Layout.

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let toggle = button_base("toggle-sidebar")
            .size(px(30.))
            .rounded(px(7.))
            .hover({
                let c = p.hover;
                move |s| s.bg(hx(c))
            })
            .tooltip(tooltip(p, "Toggle sidebar"))
            .child(icon("sidebar", 14., p.muted))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_sidebar();
                cx.notify();
            }));
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .pl(px(10.))
            .pr(px(12.))
            .gap(px(9.))
            .child(toggle)
            .child(div().id("drag-area").flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .child(self.page_actions(cx))
            .child(self.window_controls(window))
    }

    fn page_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        match self.s.page {
            Page::Workspaces => accent_button("new-workspace", p, "New workspace", "plus")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.s.open_new_workspace();
                    cx.notify();
                }))
                .into_any_element(),
            Page::Board => {
                let Some(b) = self.s.board() else { return div().into_any_element() };
                let bid = b.id.clone();
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.))
                    .child(plain_button("add-lane-top", p, "Add lane", "lane").h(px(30.)).on_click(cx.listener(|this, _, _, cx| {
                        this.s.close_popovers();
                        this.menu = None;
                        this.s.page = Page::Board;
                        this.s.adding_lane = true;
                        this.s.lane_draft.clear();
                        cx.notify();
                    })))
                    .child(icon_button("board-more", p, "more", "Board actions", 30.).on_click(cx.listener(
                        move |this, ev: &ClickEvent, _, cx| {
                            let items = this.board_menu(&bid);
                            this.open_menu(items, ev.position());
                            cx.notify();
                        },
                    )))
                    .into_any_element()
            }
        }
    }

    pub(super) fn window_controls(&self, window: &Window) -> impl IntoElement + use<> {
        let p = &self.pal;
        let maxed = window.is_maximized();
        let ctl = |id: &'static str, name: &'static str, area: WindowControlArea, danger: bool| {
            let group = SharedString::from(format!("wc-{id}"));
            let (bg, fg_hover) = if danger { (p.bad, contrast_text(p.bad)) } else { (p.hover, p.text) };
            let pressed = if danger { p.bad.mix(Color::rgb(0, 0, 0), 0.12) } else { p.border };
            div()
                .id(id)
                .group(group.clone())
                .w(px(36.))
                .h(px(30.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(area)
                .hover(move |s| s.bg(hx(bg)))
                .active(move |s| s.bg(hx(pressed)))
                .child(icon(name, 14., p.muted).group_hover(group, move |s| s.text_color(hx(fg_hover))))
        };
        div()
            .flex()
            .flex_row()
            .gap(px(2.))
            .flex_none()
            .child(ctl("win-min", "minimize", WindowControlArea::Min, false))
            .child(ctl("win-max", if maxed { "restore" } else { "maximize" }, WindowControlArea::Max, false))
            .child(ctl("win-close", "x", WindowControlArea::Close, true))
    }

    fn sidebar(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let inner = self.side_expanded.max(width).max(SIDEBAR_MIN_WIDTH);
        let boards = self.board_list(cx);
        let hover = p.hover;
        let col = div()
            .w(px(inner))
            .h_full()
            .flex()
            .flex_col()
            .pt(px(8.))
            .pr(px(8.))
            .pb(px(12.))
            .pl(px(10.))
            .gap(px(6.))
            .child(self.workspace_button(cx))
            .child(accent_button("new-card", p, "New card", "plus").w_full().h(px(36.)).on_click(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.s.new_card();
                cx.notify();
            })))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .p(px(4.))
                    .rounded(px(6.))
                    .child(section_label("Boards", p).px(px(4.)))
                    .child(div().flex_1())
                    .child(icon_button("new-board", p, "plus", "New board", 24.).on_click(cx.listener(|this, _, _, cx| {
                        this.s.open_new_board();
                        cx.notify();
                    }))),
            )
            .child(
                div()
                    .id("board-list")
                    .flex_1()
                    .min_h_0()
                    .child(div().flex().flex_col().gap(px(1.)).children(boards))
                    .overflow_y_scrollbar(),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .flex_none()
                    .children(self.sync_row(cx))
                    .child(
                        div()
                            .id("command")
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .py(px(7.))
                            .px(px(9.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hx(hover)))
                            .child(icon("search", 15., p.muted))
                            .child(label("Command", 12.5, 400., p.muted).flex_1())
                            .child(label("Ctrl+Space", 9.5, 400., p.muted))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.s.close_popovers();
                                this.open_palette();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("settings")
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .py(px(6.))
                            .px(px(8.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hx(hover)))
                            .child(icon("settings", 14., p.muted))
                            .child(label("Settings", 12., 400., p.muted).flex_1())
                            .child(label("Ctrl+T", 9.5, 400., p.muted))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_settings(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(self.workspace_dots(cx)),
            );
        let accent = p.accent;
        div()
            .relative()
            .w(px(width))
            .h_full()
            .flex_none()
            .child(div().size_full().overflow_hidden().child(col))
            .child(
                div()
                    .id("sidebar-divider")
                    .group("divider")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-4.))
                    .w(px(7.))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .flex()
                    .justify_center()
                    .child(div().w(px(1.)).h_full().group_hover("divider", move |s| s.bg(hx(accent))))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if this.side_anim.is_none() && !this.s.sidebar_collapsed {
                                this.resizing = true;
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }),
                    ),
            )
    }

    /// The bottom of the sidebar: a dot for each workspace, stretched into a
    /// pill for the open one.
    fn workspace_dots(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const DOT: f32 = 7.;
        const PILL: f32 = 20.;
        let p = &self.pal;
        let (open, before) = &self.ws_dots;
        let mut dots = vec![];
        for (i, ws) in self.s.data.workspaces.iter().enumerate() {
            let tip = if i < 9 { format!("{}  Alt+{}", ws.name, i + 1) } else { ws.name.clone() };
            let active = ws.id == *open;
            let id = ws.id.clone();
            let group = SharedString::from(format!("ws-dot:{}", ws.id));
            let (color, hover) = if active { (p.accent, p.accent) } else { (p.muted.alpha(0.7), p.text) };
            let to = if active { PILL } else { DOT };
            let mark = div().w(px(to)).h(px(DOT)).rounded(px(99.)).bg(hx(color)).group_hover(group.clone(), move |s| s.bg(hx(hover)));
            // Only the two dots that trade places move.
            let mark = if !before.is_empty() && (active || ws.id == *before) {
                let from = if active { DOT } else { PILL };
                mark.with_animation(
                    ElementId::Name(format!("ws-dot-mark:{}:{before}:{open}", ws.id).into()),
                    Animation::new(Duration::from_millis(200)).with_easing(ease_out),
                    move |el, t| el.w(px(from + (to - from) * t)),
                )
                .into_any_element()
            } else {
                mark.into_any_element()
            };
            dots.push(
                button_base(eid("ws-dot", &ws.id))
                    .group(group)
                    .h(px(24.))
                    .px(px(6.))
                    .tooltip(tooltip(p, tip))
                    .child(mark)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.s.data.active_workspace == id {
                            this.set_page(Page::Board);
                        } else {
                            this.menu = None;
                            this.s.switch_workspace(&id);
                        }
                        cx.notify();
                    })),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            // As wide as the button on the other side, so the dots sit centered.
            .child(div().w(px(24.)).flex_none())
            .child(
                div()
                    .id("ws-dots")
                    .flex_1()
                    .min_w_0()
                    .max_h(px(72.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .justify_center()
                    .children(dots),
            )
            .child(icon_button("ws-dot-new", p, "plus", "New workspace", 24.).on_click(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.s.open_new_workspace();
                cx.notify();
            })))
    }

    fn workspace_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let name = self.s.ws().map(|w| w.name.clone()).unwrap_or_else(|| "Workspace".into());
        let hover = p.hover;
        let open = self.s.ws_open;
        div()
            .id("workspace-switcher")
            .relative()
            .w_full()
            .h(px(48.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .px(px(9.))
            .gap(px(9.))
            .rounded(px(10.))
            .border_1()
            .border_color(hx(p.border))
            .bg(hx(p.field))
            .cursor_pointer()
            .hover(move |s| s.bg(hx(hover)))
            .child(measure(&self.rects, "ws-button"))
            .child(
                div()
                    .size(px(30.))
                    .flex_none()
                    .rounded(px(9.))
                    .bg(hx(p.accent.alpha(0.16)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(label(first_letter(&name), 13., 750., p.accent)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(label("WORKSPACE", 8., 650., p.muted))
                    .child(label_trunc(name, 12., 650., p.text)),
            )
            .child(
                icon("chevron-down", 13., p.muted).with_animation(
                    ElementId::Name(format!("ws-chev-{}-{open}", self.ws_seq).into()),
                    Animation::new(Duration::from_millis(160)),
                    move |el, t| {
                        let a = if open { t } else { 1.0 - t };
                        el.with_transformation(Transformation::rotate(radians(a * std::f32::consts::PI)))
                    },
                ),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.s.ws_open = !this.s.ws_open;
                this.ws_seq += 1;
                cx.notify();
            }))
    }

    fn workspace_popover(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.s.ws_open {
            return None;
        }
        let p = &self.pal;
        let anchor = self.rects.borrow().get("ws-button").copied()?;
        let hover = p.hover;
        let mut items = vec![];
        for ws in &self.s.data.workspaces {
            let active = ws.id == self.s.data.active_workspace;
            let id = ws.id.clone();
            let meta = format!("{} · {}", plural(ws.boards.len(), "board", "boards"), plural(count_cards(ws), "card", "cards"));
            items.push(
                div()
                    .id(eid("ws-menu", &ws.id))
                    .w_full()
                    .h(px(44.))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(8.))
                    .gap(px(8.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(hx(p.accent.alpha(0.10))))
                    .when(!active, |d| d.hover(move |s| s.bg(hx(hover))))
                    .child(
                        div()
                            .size(px(28.))
                            .flex_none()
                            .rounded(px(8.))
                            .bg(hx(p.accent.alpha(0.14)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(label(first_letter(&ws.name), 11., 750., p.accent)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(label_trunc(ws.name.clone(), 11.5, if active { 650. } else { 540. }, p.text))
                            .child(label_trunc(meta, 9.3, 400., p.muted)),
                    )
                    .when(active, |d| d.child(icon("check", 13., p.accent)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.s.data.active_workspace == id {
                            this.s.ws_open = false;
                        } else {
                            this.s.switch_workspace(&id);
                        }
                        cx.notify();
                    })),
            );
        }
        let panel = div()
            .id("workspace-menu")
            .absolute()
            .left(anchor.origin.x)
            .top(anchor.origin.y + anchor.size.height + px(6.))
            .w(px(306.))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .bg(hx(p.panel))
            .rounded(px(13.))
            .border_1()
            .border_color(hx(p.border))
            .shadow(vec![BoxShadow {
                color: hx(p.shadow),
                offset: point(px(0.), px(18.)),
                blur_radius: px(48.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .child(
                div()
                    .w_full()
                    .h(px(24.))
                    .px(px(4.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(section_label("Workspaces", p).flex_1())
                    .child(label(self.s.data.workspaces.len().to_string(), 9.5, 400., p.muted)),
            )
            .child(
                div()
                    .id("ws-scroll")
                    .max_h(px(268.))
                    .child(div().flex().flex_col().gap(px(2.)).children(items))
                    .overflow_y_scrollbar(),
            )
            .child(
                div()
                    .id("manage-workspaces")
                    .w_full()
                    .h(px(32.))
                    .px(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hx(hover)))
                    .child(icon("workspace", 13., p.muted))
                    .child(label("Manage workspaces", 10.8, 400., p.muted).flex_1())
                    .child(icon("chevron-right", 11., p.muted))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_page(Page::Workspaces);
                        cx.notify();
                    })),
            )
            .with_animation(
                ElementId::Name(format!("ws-pop-{}", self.ws_seq).into()),
                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                |el, t| el.opacity(t).mt(px(-6. * (1. - t))),
            );
        let backdrop = div()
            .id("ws-backdrop")
            .absolute()
            .size_full()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.s.ws_open = false;
                    cx.notify();
                }),
            );
        Some(layer(window, 1, div().size_full().child(backdrop).child(panel)))
    }

    fn stage(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let ws = self.s.ws().map(|w| (w.id.clone(), w.active_board.clone())).unwrap_or_default();
        let page_key = format!("page:{:?}:{}:{}", self.s.page, ws.0, ws.1);
        let body = match self.s.page {
            Page::Workspaces => self.workspaces_page(cx).into_any_element(),
            Page::Board => self.board_page(window, cx),
        };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mt(px(8.))
                    .mr(px(4.))
                    .mb(px(4.))
                    .ml(px(4.))
                    .flex()
                    .flex_col()
                    .bg(hx(p.panel))
                    .rounded(px(18.))
                    .border_1()
                    .border_color(hx(p.border))
                    .overflow_hidden()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(body)
                            .with_animation(
                                ElementId::Name(page_key.into()),
                                Animation::new(Duration::from_millis(170)).with_easing(ease_out),
                                |el, t| el.opacity(t).top(px(5. * (1. - t))),
                            ),
                    ),
            )
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        suppress_tooltips(self.menu.is_some() || self.color_pick.is_some());
        self.sync_theme(window, cx);
        self.sync_inputs(window, cx);
        if !cx.has_active_drag() {
            self.dragging.borrow_mut().clear();
            self.card_drop = None;
            self.lane_drop = None;
            self.board_drop = None;
        }
        // A theme preview is not a change to keep.
        if self.preview_last.is_empty() {
            self.s.autosave();
        }
        let p = self.pal.clone();
        let side_w = self.side_width(window);
        if self.ws_dots.0 != self.s.data.active_workspace {
            let before = std::mem::replace(&mut self.ws_dots.0, self.s.data.active_workspace.clone());
            self.ws_dots.1 = before;
        }
        let title = self.title_bar(window, cx);
        let stage = self.stage(window, cx);
        let sidebar = (side_w > 1.0).then(|| self.sidebar(side_w, cx));
        let material = self.s.data.settings.material.clone();
        let mut applied = std::mem::take(&mut self.material_applied);
        settings::apply_material(window, &mut applied, &material);
        self.material_applied = applied;
        let top = self.top_window() == 1;
        let ws_pop = top.then(|| self.workspace_popover(window, cx)).flatten();
        let modal = top.then(|| self.modal_layer(window, cx)).flatten();
        let color = top.then(|| self.color_layer(window, cx)).flatten();
        let menu = top.then(|| self.menu_layer(window, cx)).flatten();
        let toasts = top.then(|| self.toast_layer(window, cx)).flatten();
        let (chrome, fill) = self.chrome(&p);
        div()
            .id("root")
            .key_context("OxideBoard")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome)
            .children(fill)
            .text_color(hx(p.text))
            .font_family("Segoe UI")
            .text_size(px(14.))
            .line_height(relative(1.3))
            .when(self.resizing, |d| d.cursor(CursorStyle::ResizeLeftRight))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(|this, _: &CommandPalette, _, cx| {
                this.s.close_popovers();
                this.open_palette();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewCard, _, cx| {
                this.menu = None;
                this.s.new_card();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewBoard, _, cx| {
                this.menu = None;
                this.s.open_new_board();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewWorkspace, _, cx| {
                this.menu = None;
                this.s.open_new_workspace();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusFilter, _, cx| {
                this.s.close_popovers();
                this.menu = None;
                this.s.page = Page::Board;
                this.focus_filter = true;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.toggle_sidebar();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowBoard, _, cx| {
                this.set_page(Page::Board);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowWorkspaces, _, cx| {
                this.set_page(Page::Workspaces);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NextWorkspace, _, cx| {
                let id = this.s.workspace_beside(true);
                this.switch_from_keys(id, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousWorkspace, _, cx| {
                let id = this.s.workspace_beside(false);
                this.switch_from_keys(id, cx);
            }))
            .on_action(cx.listener(|this, open: &OpenWorkspace, _, cx| {
                let id = this.s.data.workspaces.get(open.0).map(|w| w.id.clone());
                this.switch_from_keys(id, cx);
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if this.resizing {
                    let max = (f32::from(window.viewport_size().width) - 420.0).max(SIDEBAR_MIN_WIDTH);
                    this.s.sidebar_w = f32::from(ev.position.x).clamp(SIDEBAR_MIN_WIDTH, max);
                    this.side_expanded = this.s.sidebar_w;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.resizing {
                        this.resizing = false;
                        cx.notify();
                    }
                }),
            )
            .child(title)
            .child(div().flex_1().min_h_0().flex().flex_row().children(sidebar).child(stage))
            .children(ws_pop)
            .children(modal)
            .children(color)
            .children(menu)
            .children(toasts)
    }
}

/// Maps the palette onto gpui-component's theme, which colors the inputs and
/// scrollbars.
fn apply_component_theme(p: &Palette, cx: &mut App) {
    gpui_component::Theme::update(cx, |t| {
        t.font_family = "Segoe UI".into();
        t.font_size = px(14.);
        t.radius = px(8.);
        // Root paints this under every window; the views paint their own
        // chrome, so a material can show through.
        t.colors.background = transparent_black();
        t.tokens.background = transparent_black().into();
        t.colors.foreground = hx(p.text);
        t.colors.caret = hx(p.text);
        t.colors.selection = hx(p.accent.alpha(0.28));
        t.colors.muted_foreground = hx(p.muted);
        t.colors.border = hx(p.border);
        t.colors.input = hx(p.border);
        t.colors.ring = hx(p.accent.alpha(0.7));
        t.colors.popover = hx(p.panel);
        t.colors.popover_foreground = hx(p.text);
        t.colors.scrollbar = hx(theme::Color::TRANSPARENT);
        t.colors.scrollbar_thumb = hx(p.text.alpha(0.18));
        t.colors.scrollbar_thumb_hover = hx(p.text.alpha(0.28));
    });
}
