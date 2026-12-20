//! The GPUI views. Layout values follow the Go app's MyGo views (app.go);
//! one `MainView` owns the app state and every window reads it. This file is
//! the shell: window chrome, title bar, the app faces (setup, connecting,
//! mail), the mail stage with its list/reader split, background jobs and
//! the overlay layers. The sidebar and message list live in `sidebar.rs`
//! and `list.rs`; the reader, compose, setup form and signature editor are
//! the wave-3 modules.

mod accounts;
mod compose;
mod gfx;
pub mod kit;
mod list;
mod menu;
mod modals;
mod reader;
mod richedit;
mod settings;
mod sidebar;
mod signature;
mod theme_editor;
pub mod winstate;

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{InputEvent, InputState};

use crate::state::{Face, State};
use crate::theme::{self, CHROME_ACRYLIC_GRADIENT_SCALE, CHROME_SCRIM_ALPHA, Color, Palette, contrast_text};
use kit::*;
pub use menu::Menu;

/// The sidebar's width (app.go's sidebar animates between this and 0).
pub const SIDEBAR_WIDTH: f32 = 250.0;
/// The narrowest a pane of the list/reader split gets.
pub const SPLIT_MIN_PANE: f32 = 260.0;

actions!(oxide_mail, [Dismiss, CommandPalette, OpenSettings, ToggleSidebar]);

/// The Go view's shortcuts: Ctrl+Space palette, Ctrl+S sidebar, Ctrl+T
/// settings (Ctrl+, too, as in the sister apps), Esc closes what is open.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, None),
        KeyBinding::new("ctrl-space", CommandPalette, None),
        KeyBinding::new("ctrl-t", OpenSettings, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-s", ToggleSidebar, None),
    ]);
}

/// The text fields the shell owns. Each mirrors a `State` string.
pub struct Inputs {
    pub filter: Entity<InputState>,
    pub search: Entity<InputState>,
    pub filter_from: Entity<InputState>,
    pub filter_to: Entity<InputState>,
    pub date_from: Entity<InputState>,
    pub date_to: Entity<InputState>,
}

/// A mailbox row being dragged in the sidebar (folderDrag).
#[derive(Clone)]
pub struct FolderDrag(pub String);

/// The picture that follows the pointer during a drag.
pub struct Ghost(pub std::rc::Rc<dyn Fn() -> AnyElement>);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        (self.0)()
    }
}

pub struct MainView {
    pub s: State,
    pub pal: Palette,
    focus: FocusHandle,
    pub inp: Inputs,
    pub rects: Rects,
    pub menu: Option<Menu>,
    menu_seq: usize,
    theme_key: String,

    /// The message list's scroll.
    pub list_scroll: UniformListScrollHandle,
    /// The sidebar row a dragged folder is over, and whether it lands below.
    pub folder_drop: Option<(String, bool)>,
    /// Sequence numbers that restart open animations.
    pub account_seq: usize,
    pub filter_seq: usize,
    pub palette_seq: usize,
    seen_search_open: bool,
    seen_folder: String,

    side_anim: Option<(Instant, f32, f32)>,
    split_resizing: bool,

    pub settings: Option<AnyWindowHandle>,
    pub settings_tab: String,
    pub settings_w: f32,
    pub settings_resizing: bool,
    pub material_open: bool,
    pub editor: Option<AnyWindowHandle>,
    material_applied: String,

    /// The wave-3 views' own state.
    pub reader: reader::ReaderUi,
    pub compose: compose::ComposeUi,
    pub setup: accounts::SetupUi,
    pub sig: signature::SignatureUi,

    _subs: Vec<Subscription>,
    _timer: Task<()>,
}

fn new_input(window: &mut Window, cx: &mut Context<MainView>, placeholder: &str) -> Entity<InputState> {
    let placeholder = placeholder.to_string();
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

impl MainView {
    pub fn new(s: State, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inp = Inputs {
            filter: new_input(window, cx, "Search this mailbox…"),
            search: new_input(window, cx, "Type a command…"),
            filter_from: new_input(window, cx, ""),
            filter_to: new_input(window, cx, ""),
            date_from: new_input(window, cx, "YYYY-MM-DD"),
            date_to: new_input(window, cx, "YYYY-MM-DD"),
        };
        let mut subs = vec![];
        let mut sync = |e: &Entity<InputState>, change: fn(&mut MainView, String), enter: Option<fn(&mut MainView, &mut Window, &mut Context<MainView>)>| {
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
        sync(&inp.filter, |t, v| t.s.filter_query = v, None);
        sync(&inp.search, |t, v| t.s.search_query = v, Some(Self::run_first_command));
        sync(&inp.filter_from, |t, v| t.s.filter_from = v, None);
        sync(&inp.filter_to, |t, v| t.s.filter_to = v, None);
        sync(
            &inp.date_from,
            |t, v| {
                if t.s.filter_date_from_open
                    && let Some(d) = crate::state::parse_filter_date(&v)
                {
                    t.s.date_cursor = Some(d.first_of_month());
                    t.s.date_cursor_key = "dateFrom".into();
                }
                t.s.filter_date_from = v;
            },
            None,
        );
        sync(
            &inp.date_to,
            |t, v| {
                if t.s.filter_date_to_open
                    && let Some(d) = crate::state::parse_filter_date(&v)
                {
                    t.s.date_cursor = Some(d.first_of_month());
                    t.s.date_cursor_key = "dateTo".into();
                }
                t.s.filter_date_to = v;
            },
            None,
        );
        subs.push(cx.observe_window_appearance(window, |_, _, cx| cx.notify()));

        // The keep-alive and poll clock (startKeepAlive's tickers).
        let timer = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let alive = this.update(cx, |this, cx| {
                    this.s.tick(Instant::now());
                    if !this.s.jobs.is_empty() {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let pal = s.palette();
        let seen_folder = s.folder.clone();
        MainView {
            s,
            pal,
            focus: cx.focus_handle(),
            inp,
            rects: Rects::default(),
            menu: None,
            menu_seq: 0,
            theme_key: String::new(),
            list_scroll: UniformListScrollHandle::new(),
            folder_drop: None,
            account_seq: 0,
            filter_seq: 0,
            palette_seq: 0,
            seen_search_open: false,
            seen_folder,
            side_anim: None,
            split_resizing: false,
            settings: None,
            settings_tab: "appearance".into(),
            settings_w: settings::SETTINGS_RAIL_DEFAULT_WIDTH,
            settings_resizing: false,
            material_open: false,
            editor: None,
            material_applied: String::new(),
            reader: reader::ReaderUi::new(window, cx),
            compose: compose::ComposeUi::new(window, cx),
            setup: accounts::SetupUi::new(window, cx),
            sig: signature::SignatureUi::new(window, cx),
            _subs: subs,
            _timer: timer,
        }
    }

    pub fn focus_root(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    // Background jobs.

    /// Runs the state's queued jobs on background threads and applies their
    /// results here, which may queue more (the Go app's goroutines).
    pub fn run_jobs(&mut self, cx: &mut Context<Self>) {
        for job in std::mem::take(&mut self.s.jobs) {
            let task = cx.background_spawn(async move { (job.work)() });
            cx.spawn(async move |this, cx| {
                let done = task.await;
                let _ = this.update(cx, |this, cx| {
                    done(&mut this.s);
                    this.run_jobs(cx);
                    cx.notify();
                });
            })
            .detach();
        }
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

    pub fn vibrancy(&self) -> bool {
        matches!(self.s.config.theme.material.as_str(), "acrylic" | "mica")
    }

    /// The window chrome: its background and the gradient above it
    /// (paintChrome). Over a material the background is a tinted scrim.
    pub fn chrome(&self, p: &Palette) -> (Hsla, Option<Div>) {
        if self.vibrancy() {
            (hx(p.bg.alpha(CHROME_SCRIM_ALPHA)), gfx::chrome_fill(p, CHROME_ACRYLIC_GRADIENT_SCALE, 0.0))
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
        let p = self.s.palette();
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

    // Inputs follow the state when it changes them.

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pairs = [
            (self.inp.filter.clone(), self.s.filter_query.clone()),
            (self.inp.filter_from.clone(), self.s.filter_from.clone()),
            (self.inp.filter_to.clone(), self.s.filter_to.clone()),
            (self.inp.date_from.clone(), self.s.filter_date_from.clone()),
            (self.inp.date_to.clone(), self.s.filter_date_to.clone()),
            (self.inp.search.clone(), self.s.search_query.clone()),
        ];
        for (input, value) in pairs {
            if input.read(cx).value().as_ref() != value.as_str() {
                cx.defer_in(window, move |_, window, cx| input.update(cx, |st, cx| st.set_value(value, window, cx)));
            }
        }
        if self.s.search_open != self.seen_search_open {
            self.seen_search_open = self.s.search_open;
            if self.s.search_open {
                self.palette_seq += 1;
                cx.defer_in(window, |this, window, cx| this.inp.search.update(cx, |st, cx| st.focus(window, cx)));
            } else {
                cx.defer_in(window, |this, window, cx| this.focus_root(window, cx));
            }
        }
        if self.s.folder != self.seen_folder {
            self.seen_folder = self.s.folder.clone();
            self.s.filter_panel_open = false;
        }
    }

    // Actions shared by shortcuts, buttons and menus.

    pub fn toggle_sidebar(&mut self) {
        let now = self.current_side_width();
        self.s.sidebar_collapsed = !self.s.sidebar_collapsed;
        let to = if self.s.sidebar_collapsed { 0.0 } else { SIDEBAR_WIDTH };
        self.side_anim = Some((Instant::now(), now, to));
    }

    fn current_side_width(&self) -> f32 {
        if let Some((start, from, to)) = self.side_anim {
            let t = (start.elapsed().as_secs_f32() / 0.2).min(1.0);
            return from + (to - from) * ease_out(t);
        }
        if self.s.sidebar_collapsed { 0.0 } else { SIDEBAR_WIDTH }
    }

    fn side_width(&mut self, window: &mut Window) -> f32 {
        if let Some((start, _, to)) = self.side_anim {
            if start.elapsed() >= Duration::from_millis(200) {
                self.side_anim = None;
                return to;
            }
            window.request_animation_frame();
        }
        self.current_side_width()
    }

    pub fn open_palette(&mut self) {
        self.menu = None;
        self.s.account_open = false;
        self.s.filter_panel_open = false;
        self.s.open_palette();
    }

    /// Closes every popover (closePopovers plus the main window's own).
    pub fn close_popovers(&mut self) {
        self.menu = None;
        self.material_open = false;
        self.s.account_open = false;
        self.s.filter_panel_open = false;
        self.s.filter_date_from_open = false;
        self.s.filter_date_to_open = false;
    }

    /// Opens the settings window on a tab, or brings it forward.
    pub fn open_settings(&mut self, tab: &str, cx: &mut Context<Self>) {
        self.close_popovers();
        if !tab.is_empty() {
            self.settings_tab = tab.into();
        }
        if let Some(h) = self.settings {
            let _ = h.update(cx, |_, window, _| window.activate_window());
            return;
        }
        let main = cx.entity();
        // Opening reads this view, so it waits until this update is done.
        cx.defer(move |cx| settings::SettingsView::open(main, cx));
    }

    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            self.menu = None;
        } else if self.s.search_open {
            self.s.close_palette();
        } else if self.s.confirm.is_some() {
            self.s.confirm = None;
        } else if self.s.filter_date_from_open || self.s.filter_date_to_open {
            self.s.filter_date_from_open = false;
            self.s.filter_date_to_open = false;
        } else if self.s.account_open || self.s.filter_panel_open {
            self.close_popovers();
        } else {
            let _ = window;
            cx.propagate();
            return;
        }
        cx.notify();
    }

    // Title bar.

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
            .pl(px(16.))
            .pr(px(12.))
            .gap(px(9.))
            // Go shows the toggle on every face, the setup screen included.
            .child(toggle)
            .child(div().id("drag-area").flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .when(self.s.connecting, |d| d.child(label("Connecting…", 11., 400., p.muted)))
            .child(self.window_controls(window))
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

    // Faces.

    /// loadingView: the app icon while the saved account connects.
    fn loading_view(&self) -> AnyElement {
        let p = &self.pal;
        let email = self.s.form.email.clone();
        div()
            .flex_1()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .child(
                div()
                    .size(px(54.))
                    .rounded(px(15.))
                    .bg(hx(p.accent))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("mail", 25., Color::hex("#ffffff"))),
            )
            .child(label("Connecting…", 15., 600., p.text))
            .when(!email.is_empty(), |d| d.child(label(email, 12., 400., p.muted)))
            .into_any_element()
    }

    /// The rounded stage with the list/reader split (mailView).
    fn stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let list = self.list_pane(window, cx);
        let reader = self.reader_pane(window, cx);
        let p = &self.pal;
        let split = self.split_width(window);
        let accent = p.accent;
        let border = p.border;
        div().flex_1().min_w_0().h_full().flex().flex_col().child(
            div()
                .flex_1()
                .min_h_0()
                .mr(px(4.))
                .mb(px(4.))
                .ml(px(4.))
                .flex()
                .flex_col()
                .bg(hx(theme::pane_color(p)))
                .rounded(px(18.))
                .border_1()
                .border_color(hx(p.border))
                .overflow_hidden()
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_row()
                        .pt(px(22.))
                        .px(px(24.))
                        .pb(px(28.))
                        .child(div().w(px(split)).flex_none().h_full().flex().flex_col().min_w_0().child(list))
                        .child(
                            div()
                                .id("split-divider")
                                .group("split")
                                .w(px(7.))
                                .mx(px(-3.))
                                .h_full()
                                .flex_none()
                                .flex()
                                .justify_center()
                                .cursor(CursorStyle::ResizeLeftRight)
                                .child(div().w(px(1.)).h_full().bg(hx(border)).group_hover("split", move |s| s.bg(hx(accent))))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.split_resizing = true;
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(div().flex_1().min_w_0().h_full().flex().flex_col().child(reader)),
                ),
        )
    }

    /// The list pane's width, kept so both panes stay usable.
    fn split_width(&self, window: &Window) -> f32 {
        let side = self.current_side_width();
        let avail = f32::from(window.viewport_size().width) - side - 8. - 48.;
        let max = (avail - SPLIT_MIN_PANE).max(SPLIT_MIN_PANE);
        self.s.split.clamp(SPLIT_MIN_PANE, max)
    }

    /// The reader side: compose, a message, or the empty view (reader).
    fn reader_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.s.show_compose {
            return self.render_compose(window, cx);
        }
        match self.s.reader_message().cloned() {
            Some(m) => self.render_message(&m, window, cx),
            None => self.empty_view(),
        }
    }

    /// emptyView.
    fn empty_view(&self) -> AnyElement {
        let p = &self.pal;
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .p(px(40.))
            .child(div().size(px(56.)).rounded(px(28.)).bg(hx(p.field)).flex().items_center().justify_center().child(icon("mail", 24., p.muted)))
            .child(label("Select a message", 15., 600., p.text))
            .child(label("Pick a conversation on the left to read it here.", 12.5, 400., p.muted))
            .into_any_element()
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        suppress_tooltips(self.menu.is_some());
        self.sync_theme(window, cx);
        self.sync_inputs(window, cx);
        self.sync_reader(window, cx);
        self.sync_compose(window, cx);
        self.sync_setup(window, cx);
        if !cx.has_active_drag() {
            self.folder_drop = None;
        }
        self.track_list_scroll();
        self.run_jobs(cx);
        let p = self.pal.clone();
        let side_w = self.side_width(window);
        let title = self.title_bar(window, cx);
        let body = match self.s.face() {
            Face::Mail => {
                let stage = self.stage(window, cx).into_any_element();
                let sidebar = (side_w > 1.0).then(|| self.sidebar(side_w, cx));
                div().flex_1().min_h_0().flex().flex_row().children(sidebar).child(stage).into_any_element()
            }
            Face::Loading => self.loading_view(),
            Face::Setup => self.render_setup(window, cx),
        };
        let face_key = format!("app-face:{:?}", self.s.face());
        let body = div().flex_1().min_h_0().flex().flex_col().overflow_hidden().child(body).with_animation(
            ElementId::Name(face_key.into()),
            Animation::new(Duration::from_millis(170)).with_easing(ease_out),
            |el, t| el.opacity(t).mt(px(5. * (1. - t))),
        );
        let material = self.s.config.theme.material.clone();
        let mut applied = std::mem::take(&mut self.material_applied);
        settings::apply_material(window, &mut applied, &material);
        self.material_applied = applied;
        let top = self.top_window() == 1;
        let account_pop = top.then(|| self.account_popover(window, cx)).flatten();
        let filter_pop = top.then(|| self.filter_popover(window, cx)).flatten();
        let palette = top.then(|| self.palette_layer(window, cx)).flatten();
        let confirm = top.then(|| self.confirm_layer(window, cx)).flatten();
        let menu = top.then(|| self.menu_layer(window, cx)).flatten();
        let (chrome, fill) = self.chrome(&p);
        div()
            .id("root")
            .key_context("OxideMail")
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
            .when(self.split_resizing, |d| d.cursor(CursorStyle::ResizeLeftRight))
            // The frameless window's top pixel is the system's edge line.
            .when(!window.is_maximized() && !window.is_fullscreen(), |d| d.pt(px(1.)))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(|this, _: &CommandPalette, _, cx| {
                this.open_palette();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.open_settings("appearance", cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.toggle_sidebar();
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.split_resizing {
                    let left = this.current_side_width() + 4. + 24.;
                    this.s.split = (f32::from(ev.position.x) - left).max(SPLIT_MIN_PANE);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.split_resizing {
                        this.split_resizing = false;
                        cx.notify();
                    }
                }),
            )
            .child(title)
            .child(body)
            .children(account_pop)
            .children(filter_pop)
            .children(palette)
            .children(confirm)
            .children(menu)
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
