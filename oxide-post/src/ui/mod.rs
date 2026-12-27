//! The GPUI views. Layout values follow the Go app's MyGo views; one
//! `MainView` owns the app state and every view reads it. This file is
//! ui_shell.go: the window chrome, title bar, sidebar with the collection
//! tree, the request tab strip, page headers and the overlay layers.

mod gfx;
mod github;
pub mod kit;
mod menu;
mod modals;
mod pages;
mod request;
mod settings;
mod theme_editor;
mod toasts;
pub mod winstate;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::*;
use gpui_component::scroll::ScrollableElement;

use crate::state::{Command, Modal, Page, State, TreeDrag, count_requests, plural};
use crate::theme::{self, Color, Palette, contrast_text};
use kit::*;
pub use menu::Menu;

pub const SIDEBAR_DEFAULT_WIDTH: f32 = 254.0;
pub const SIDEBAR_MIN_WIDTH: f32 = 190.0;

actions!(
    oxide_post,
    [
        Dismiss,
        CommandPalette,
        NewRequest,
        NewWorkspace,
        SendRequest,
        OpenSettings,
        ToggleSidebar,
        ShowRequest,
        ShowCollections,
        ShowEnvironments,
        OpenCertificates,
        ShowHistory,
        ShowWorkspaces
    ]
);

/// The Go menu's accelerators and the view's shortcuts.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, None),
        KeyBinding::new("ctrl-space", CommandPalette, None),
        KeyBinding::new("ctrl-n", NewRequest, None),
        KeyBinding::new("ctrl-shift-n", NewWorkspace, None),
        KeyBinding::new("ctrl-enter", SendRequest, None),
        KeyBinding::new("ctrl-t", OpenSettings, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-s", ToggleSidebar, None),
        KeyBinding::new("ctrl-1", ShowRequest, None),
        KeyBinding::new("ctrl-2", ShowCollections, None),
        KeyBinding::new("ctrl-3", ShowEnvironments, None),
        KeyBinding::new("ctrl-4", OpenCertificates, None),
        KeyBinding::new("ctrl-5", ShowHistory, None),
        KeyBinding::new("ctrl-6", ShowWorkspaces, None),
    ]);
}

/// The picture that follows the pointer during a drag.
pub struct Ghost(Rc<dyn Fn() -> AnyElement>);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        (self.0)()
    }
}

/// A row-shaped drag picture with a leading dot or icon.
pub fn drag_ghost(p: &Palette, text: String, lead: Option<Color>, ic: &'static str) -> Ghost {
    let p = p.clone();
    Ghost(Rc::new(move || {
        div()
            .w(px(220.))
            .h(px(28.))
            .flex()
            .flex_row()
            .items_center()
            .px(px(8.))
            .gap(px(7.))
            .rounded(px(7.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .opacity(0.92)
            .children(lead.map(|c| dot(c, 5.)))
            .when(lead.is_none(), |d| d.child(icon(ic, 13., p.muted)))
            .child(label_trunc(text.clone(), 11.5, 600., p.text))
            .into_any_element()
    }))
}

pub struct MainView {
    pub s: State,
    pub pal: Palette,
    focus: FocusHandle,
    pub rects: Rects,
    pub menu: Option<Menu>,
    menu_seq: usize,
    theme_key: String,

    /// The wave-3 views' own state: request page, pages, dialogs.
    pub req: request::RequestUi,
    pub pg: pages::PagesUi,
    pub md: modals::ModalsUi,

    // Drag state of the collection tree: the collection whose header (0) or
    // request list (1) is under a drop, the request row with the half it is
    // over (true for below), and the top-level section.
    pub col_drop: Option<(String, u8)>,
    pub req_drop: Option<(String, bool)>,
    pub top_drop: bool,
    /// Collections toggled since start, whose chevron animates.
    toggled: HashMap<String, usize>,
    toggle_seq: usize,

    // Sidebar.
    side_anim: Option<(Instant, f32, f32)>,
    side_expanded: f32,
    resizing: bool,
    ws_seq: usize,
    env_seq: usize,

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

impl MainView {
    pub fn new(s: State, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe_window_appearance(window, |_, _, cx| cx.notify())];
        Self::start_sync_timer(cx);
        let side_w = s.sidebar_w;
        let pal = s.palette();
        MainView {
            s,
            pal,
            focus: cx.focus_handle(),
            rects: Rects::default(),
            menu: None,
            menu_seq: 0,
            theme_key: String::new(),
            req: request::RequestUi::new(window, cx),
            pg: pages::PagesUi::new(window, cx),
            md: modals::ModalsUi::new(window, cx),
            col_drop: None,
            req_drop: None,
            top_drop: false,
            toggled: HashMap::new(),
            toggle_seq: 0,
            side_anim: None,
            side_expanded: side_w,
            resizing: false,
            ws_seq: 0,
            env_seq: 0,
            settings: None,
            settings_tab: "appearance".into(),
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
    }

    pub fn set_page(&mut self, page: Page) {
        self.menu = None;
        self.s.set_page(page);
    }

    /// Opens the settings window on a tab, or brings it forward.
    pub fn open_settings(&mut self, tab: &str, cx: &mut Context<Self>) {
        self.s.close_popovers();
        self.menu = None;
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

    /// Sends the open request on a background thread (sendActive).
    pub fn send_active(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.s.begin_send() else { return };
        let store = self.s.store.clone();
        let work = job.clone();
        let task = cx.background_spawn(async move { store.send(&work.send, &work.vars, &work.settings, work.cert.as_ref()) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.s.finish_send(&job, res);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Runs a command palette row, including the ones that need a window.
    pub fn run_command(&mut self, cmd: Command, cx: &mut Context<Self>) {
        match cmd {
            Command::Settings(tab) => {
                self.s.close_modal();
                self.open_settings(tab, cx);
            }
            Command::ImportPfx => {
                self.s.close_modal();
                self.pick_pfx(cx);
            }
            cmd => self.s.run_command(&cmd),
        }
        cx.notify();
    }

    /// Copies text to the clipboard and says so.
    pub fn copy_text(&mut self, text: String, title: &str, description: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.s.toast(title, description, "success");
    }

    fn dismiss(&mut self, _: &Dismiss, _window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            self.menu = None;
        } else if self.s.ws_open || self.s.env_open {
            self.s.close_popovers();
        } else if self.s.modal != Modal::None {
            self.close_modal();
        } else if !self.dismiss_request() {
            cx.propagate();
            return;
        }
        cx.notify();
    }

    /// Closes the open dialog the way its close button does.
    pub fn close_modal(&mut self) {
        self.s.close_modal();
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
            .pl(px(10.))
            .pr(px(12.))
            .gap(px(9.))
            .child(toggle)
            .child(div().id("drag-area").flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .child(self.environment_button(cx))
            .child(self.page_actions(cx))
            .child(self.window_controls(window))
    }

    fn environment_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let open = self.s.env_open;
        let hover = p.hover;
        button_base("environment-switcher")
            .relative()
            .h(px(28.))
            .px(px(9.))
            .gap(px(6.))
            .rounded(px(7.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .hover(move |s| s.bg(hx(hover)))
            .child(measure(&self.rects, "env-button"))
            .child(dot(p.good, 6.))
            .child(label(self.s.env_name(), 10.5, 550., p.muted))
            .child(chevron(10., p.muted, open, format!("env-chev-{}-{open}", self.env_seq)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.s.ws_open = false;
                this.s.env_open = !this.s.env_open;
                this.env_seq += 1;
                cx.notify();
            }))
    }

    /// The right side of the title bar: what the current page can do.
    fn page_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        match self.s.page {
            Page::Collections => accent_button("new-collection", p, "New collection", "plus")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.s.open_new_collection();
                    cx.notify();
                }))
                .into_any_element(),
            Page::Environments => accent_button("new-environment", p, "New environment", "plus")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.s.open_new_environment();
                    cx.notify();
                }))
                .into_any_element(),
            Page::Workspaces => accent_button("new-workspace", p, "New workspace", "plus")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.s.open_new_workspace();
                    cx.notify();
                }))
                .into_any_element(),
            Page::History => {
                if self.s.ws().is_none_or(|w| w.history.is_empty()) {
                    return div().into_any_element();
                }
                plain_button("clear-history", p, "Clear", "trash")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.s.open_confirm(
                            "Clear history?",
                            "All saved responses in this workspace will be removed. Collections and requests stay.",
                            |s| s.clear_history(),
                        );
                        cx.notify();
                    }))
                    .into_any_element()
            }
            Page::Request => self.request_actions(cx).into_any_element(),
        }
    }

    /// The request page's toolbar: history, copy URL and the request menu.
    fn request_actions(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let active = self.s.active_request().map(|(r, _)| (r.id.clone(), r.url.clone()));
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(9.))
            .child(icon_button("open-history", p, "history", "History", 30.).on_click(cx.listener(|this, _, _, cx| {
                this.set_page(Page::History);
                cx.notify();
            })))
            .when_some(active, |d, (id, url)| {
                d.child(icon_button("copy-url", p, "copy", "Copy URL", 30.).on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_text(url.clone(), "URL copied", &url.clone(), cx);
                    cx.notify();
                })))
                .child(
                    icon_button("request-more", p, "more", "Request actions", 30.)
                        .relative()
                        .child(measure(&self.rects, "request-more"))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            let items = this.request_menu(&id);
                            this.open_menu_below(items, "request-more", ev.position());
                            cx.notify();
                        })),
                )
            })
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

    // Popovers.

    fn menu_heading(&self, text: &str, count: String) -> Div {
        let p = &self.pal;
        div()
            .w_full()
            .h(px(24.))
            .px(px(4.))
            .flex()
            .flex_row()
            .items_center()
            .child(section_label(text, p).flex_1())
            .child(label(count, 9.5, 400., p.muted))
    }

    fn menu_footer(&self, id: &'static str, text: &str, ic: &str) -> Stateful<Div> {
        let p = &self.pal;
        let hover = p.hover;
        div()
            .id(id)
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
            .child(icon(ic, 13., p.muted))
            .child(label(text.to_string(), 10.8, 400., p.muted).flex_1())
            .child(icon("chevron-right", 11., p.muted))
    }

    fn popover_backdrop(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div().id(id).absolute().size_full().occlude().on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.s.close_popovers();
                cx.notify();
            }),
        )
    }

    /// A choice row of the workspace and environment menus.
    fn choice_row(&self, id: ElementId, h: f32, active: bool, lead: AnyElement, title: String, meta: String) -> Stateful<Div> {
        let p = &self.pal;
        let hover = p.hover;
        div()
            .id(id)
            .w_full()
            .h(px(h))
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
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(label_trunc(title, if h > 42. { 11.5 } else { 11.3 }, if active { 650. } else { 540. }, p.text))
                    .child(label_trunc(meta, 9.3, 400., p.muted)),
            )
            .when(active, |d| d.child(icon("check", 13., p.accent)))
    }

    fn workspace_popover(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.s.ws_open {
            return None;
        }
        let p = &self.pal;
        let anchor = self.rects.borrow().get("ws-button").copied()?;
        let mut items = vec![];
        for ws in &self.s.data.workspaces {
            let active = ws.id == self.s.data.active_workspace;
            let id = ws.id.clone();
            let meta = format!("{} \u{b7} {}", plural(ws.collections.len(), "collection", "collections"), plural(count_requests(ws), "request", "requests"));
            let lead = div()
                .size(px(28.))
                .flex_none()
                .rounded(px(8.))
                .bg(hx(p.accent.alpha(0.14)))
                .flex()
                .items_center()
                .justify_center()
                .child(label(first_letter(&ws.name), 11., 750., p.accent))
                .into_any_element();
            items.push(self.choice_row(eid("ws-menu", &ws.id), 44., active, lead, ws.name.clone(), meta).on_click(cx.listener(
                move |this, _, _, cx| {
                    if this.s.data.active_workspace == id {
                        this.s.ws_open = false;
                    } else {
                        this.s.switch_workspace(&id);
                    }
                    cx.notify();
                },
            )));
        }
        let body = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.menu_heading("Workspaces", self.s.data.workspaces.len().to_string()))
            .child(div().id("ws-scroll").max_h(px(268.)).child(div().flex().flex_col().gap(px(2.)).children(items)).overflow_y_scrollbar())
            .child(self.menu_footer("manage-workspaces", "Manage workspaces", "workspace").on_click(cx.listener(|this, _, _, cx| {
                this.set_page(Page::Workspaces);
                cx.notify();
            })));
        let panel = self.popover(anchor.origin.x, anchor.bottom() + px(6.), 306., "workspace-menu", self.ws_seq, body);
        let backdrop = self.popover_backdrop("ws-backdrop", cx);
        Some(layer(window, 1, div().size_full().child(backdrop).child(panel)))
    }

    /// A popover panel holding `body`, fading and rising into place.
    fn popover(&self, left: Pixels, top: Pixels, width: f32, id: &'static str, seq: usize, body: Div) -> impl IntoElement + use<> {
        let p = &self.pal;
        div()
            .id(id)
            .absolute()
            .left(left)
            .top(top)
            .w(px(width))
            .p(px(8.))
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
            .child(body)
            .with_animation(
                ElementId::Name(format!("{id}-{seq}").into()),
                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                |el, t| el.opacity(t).mt(px(-6. * (1. - t))),
            )
    }

    fn environment_popover(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.s.env_open {
            return None;
        }
        let p = &self.pal;
        let anchor = self.rects.borrow().get("env-button").copied()?;
        let w = self.s.ws()?;
        let mut items = vec![];
        let none_active = w.active_env.is_empty() || w.environment(&w.active_env).is_none();
        items.push(
            self.choice_row(
                "env-menu-none".into(),
                40.,
                none_active,
                icon("circle", 12., p.muted).into_any_element(),
                "No environment".into(),
                "No variables applied".into(),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.s.set_active_env("");
                cx.notify();
            })),
        );
        for e in &w.environments {
            let on = w.active_env == e.id;
            let id = e.id.clone();
            items.push(
                self.choice_row(eid("env-menu", &e.id), 40., on, dot(p.good, 6.).into_any_element(), e.name.clone(), plural(e.vars.len(), "variable", "variables"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.s.set_active_env(&id);
                        cx.notify();
                    })),
            );
        }
        let empty = w.environments.is_empty().then(|| label("No environments yet", 10.3, 400., p.muted).py(px(8.)).px(px(6.)));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.menu_heading("Environment", w.environments.len().to_string()))
            .child(
                div()
                    .id("env-scroll")
                    .max_h(px(268.))
                    .child(div().flex().flex_col().gap(px(2.)).children(items).children(empty))
                    .overflow_y_scrollbar(),
            )
            .child(hdivider(p))
            .child(self.menu_footer("manage-environments", "Manage environments", "environment").on_click(cx.listener(|this, _, _, cx| {
                this.set_page(Page::Environments);
                cx.notify();
            })));
        let width = 286.;
        let left = (anchor.right() - px(width)).max(px(8.));
        let panel = self.popover(left, anchor.bottom() + px(6.), width, "environment-menu", self.env_seq, body);
        let backdrop = self.popover_backdrop("env-backdrop", cx);
        Some(layer(window, 1, div().size_full().child(backdrop).child(panel)))
    }

    // Sidebar.

    fn sidebar(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let inner = self.side_expanded.max(width).max(SIDEBAR_MIN_WIDTH);
        let mut tree = vec![];
        self.collection_tree("", 0, &mut HashSet::new(), &mut tree, cx);
        let empty = self.s.ws().is_some_and(|w| w.collection_children("").is_empty());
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
            .child(accent_button("new-request", p, "New request", "plus").w_full().h(px(36.)).on_click(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.s.new_request();
                cx.notify();
            })))
            .child(self.collections_header(cx))
            .child(
                div()
                    .id("collection-tree")
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .children(tree)
                            .when(empty, |d| d.child(label("No collections yet", 11., 400., p.muted).p(px(8.)))),
                    )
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
                            .child(label(crate::state::SEARCH_SHORTCUT, 9.5, 400., p.muted))
                            .on_click(cx.listener(|this, _, _, cx| {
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
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_settings("appearance", cx);
                                cx.notify();
                            })),
                    ),
            );
        let accent = p.accent;
        // The split's one-pixel divider sits after the sidebar, in the layout.
        div()
            .relative()
            .w(px(width + 1.))
            .h_full()
            .flex_none()
            .child(div().w(px(width)).h_full().overflow_hidden().child(col))
            .child(
                div()
                    .id("sidebar-divider")
                    .group("divider")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-3.))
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
                    .child(tracked_label("WORKSPACE", 8., 650., p.muted, 0.6))
                    .child(label_trunc(name, 12., 650., p.text)),
            )
            .child(chevron(13., p.muted, open, format!("ws-chev-{}-{open}", self.ws_seq)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.s.env_open = false;
                this.s.ws_open = !this.s.ws_open;
                this.ws_seq += 1;
                cx.notify();
            }))
    }

    /// "COLLECTIONS" with collapse/expand all and New collection. It takes
    /// folders dropped on it back to the top level.
    fn collections_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let hover = p.hover;
        let has = self.s.ws().is_some_and(|w| !w.collections.is_empty());
        let all = self.s.all_collapsed();
        div()
            .id("collections-section")
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .p(px(4.))
            .rounded(px(6.))
            .when(self.top_drop, |d| d.bg(hx(p.accent.alpha(0.10))))
            .child(
                button_base("browse-collections")
                    .h(px(22.))
                    .px(px(4.))
                    .rounded(px(5.))
                    .hover(move |s| s.bg(hx(hover)))
                    .child(section_label("Collections", p))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_page(Page::Collections);
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .when(has, |d| {
                let (ic, tip) = if all { ("chevrons-down-up", "Expand all") } else { ("chevrons-up-down", "Collapse all") };
                d.child(icon_button("collapse-all", p, ic, tip, 24.).on_click(cx.listener(move |this, _, _, cx| {
                    if all {
                        this.s.expand_all();
                    } else {
                        this.s.collapse_all();
                    }
                    cx.notify();
                })))
            })
            .child(icon_button("new-collection-side", p, "plus", "New collection", 24.).on_click(cx.listener(|this, _, _, cx| {
                this.s.open_new_collection();
                cx.notify();
            })))
            .on_drag_move::<TreeDrag>(cx.listener(|this, ev: &DragMoveEvent<TreeDrag>, _, cx| {
                let inside = ev.bounds.contains(&ev.event.position);
                let ok = inside && matches!(ev.drag(cx), TreeDrag::Collection(id) if this.s.can_move_collection(id, ""));
                if this.top_drop != ok {
                    this.top_drop = ok;
                    cx.notify();
                }
            }))
            .on_drop::<TreeDrag>(cx.listener(|this, d: &TreeDrag, _, cx| {
                this.top_drop = false;
                if let TreeDrag::Collection(id) = d {
                    this.s.move_collection(id, "");
                }
                cx.notify();
            }))
    }

    /// Records whether a drag is over a drop region of a collection.
    fn track_col_drop(&mut self, ev: &DragMoveEvent<TreeDrag>, col: &str, region: u8, cx: &mut Context<Self>) {
        let inside = ev.bounds.contains(&ev.event.position);
        let next = if inside && self.s.can_drop_on(ev.drag(cx), col) {
            Some((col.to_string(), region))
        } else if self.col_drop.as_ref().is_some_and(|(c, r)| c == col && *r == region) {
            None
        } else {
            return;
        };
        if self.col_drop != next {
            self.col_drop = next;
            cx.notify();
        }
    }

    /// The tree under `parent`: each collection's header, its folders, then
    /// its requests (collectionTree / collectionPreview).
    fn collection_tree(&self, parent: &str, depth: usize, seen: &mut HashSet<String>, out: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let Some(w) = self.s.ws() else { return };
        let p = &self.pal;
        let hover = p.hover;
        for col in w.collection_children(parent) {
            if !seen.insert(col.id.clone()) {
                continue;
            }
            let open = !self.s.collapsed.contains(&col.id);
            let indent = depth as f32 * 14.;
            let drop_here = self.col_drop.as_ref().is_some_and(|(c, _)| *c == col.id);
            let anim = self.toggled.get(&col.id).copied();
            let chev = icon("chevron-down", 11., p.muted);
            let chev = match anim {
                Some(seq) => chev
                    .with_animation(
                        ElementId::Name(format!("tree-chev-{}-{seq}", col.id).into()),
                        Animation::new(Duration::from_millis(160)).with_easing(ease_out),
                        move |el, t| {
                            let a = if open { t } else { 1. - t };
                            el.with_transformation(Transformation::rotate(radians((a - 1.) * std::f32::consts::FRAC_PI_2)))
                        },
                    )
                    .into_any_element(),
                None => chev
                    .with_transformation(Transformation::rotate(radians(if open { 0. } else { -std::f32::consts::FRAC_PI_2 })))
                    .into_any_element(),
            };
            let (id1, id2, id3, id4, id5) = (col.id.clone(), col.id.clone(), col.id.clone(), col.id.clone(), col.id.clone());
            let gp = p.clone();
            let gname = col.name.clone();
            out.push(
                div()
                    .id(eid("col", &col.id))
                    .w_full()
                    .h(px(28.))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .pl(px(6. + indent))
                    .pr(px(6.))
                    .gap(px(7.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(drop_here, |d| d.bg(hx(p.accent.alpha(0.14))))
                    .when(!drop_here, |d| d.hover(move |s| s.bg(hx(hover))))
                    .child(chev)
                    .child(icon("folder", 13., p.muted))
                    .child(label_trunc(col.name.clone(), 11.5, 560., p.text).flex_1())
                    .child(label(w.collection_request_count(&col.id).to_string(), 9.5, 400., p.muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.s.toggle_collapsed(&id1);
                        this.toggle_seq += 1;
                        this.toggled.insert(id1.clone(), this.toggle_seq);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            let items = this.collection_menu(&id2);
                            this.open_menu(items, ev.position);
                            cx.notify();
                        }),
                    )
                    .on_drag(TreeDrag::Collection(col.id.clone()), move |_, _, _, cx| {
                        cx.new(|_| drag_ghost(&gp, gname.clone(), None, "folder"))
                    })
                    .on_drag_move::<TreeDrag>(cx.listener(move |this, ev: &DragMoveEvent<TreeDrag>, _, cx| {
                        this.track_col_drop(ev, &id3, 0, cx);
                    }))
                    .on_drop::<TreeDrag>(cx.listener(move |this, d: &TreeDrag, _, cx| {
                        this.col_drop = None;
                        this.s.drop_on(d, &id4);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            if !open {
                continue;
            }
            let mut kids = vec![];
            self.collection_tree(&col.id, depth + 1, seen, &mut kids, cx);
            let mut rows = vec![];
            for (ri, r) in col.requests.iter().enumerate() {
                rows.push(self.request_row(w, &col.id, ri, r, indent, cx));
            }
            let fade = anim.map(|seq| format!("tree-open-{}-{seq}", col.id));
            let block = div()
                .id(eid("col-requests", &col.id))
                .w_full()
                .flex()
                .flex_col()
                .gap(px(1.))
                .children(rows)
                .on_drag_move::<TreeDrag>(cx.listener(move |this, ev: &DragMoveEvent<TreeDrag>, _, cx| {
                    this.track_col_drop(ev, &id5, 1, cx);
                }))
                .on_drop::<TreeDrag>(cx.listener({
                    let id = col.id.clone();
                    move |this, d: &TreeDrag, _, cx| {
                        this.col_drop = None;
                        this.s.drop_on(d, &id);
                        cx.notify();
                    }
                }));
            let group = div().w_full().flex().flex_col().gap(px(1.)).children(kids).child(block);
            out.push(match fade {
                Some(key) => group
                    .with_animation(ElementId::Name(key.into()), Animation::new(Duration::from_millis(160)).with_easing(ease_out), |el, t| {
                        el.opacity(t)
                    })
                    .into_any_element(),
                None => group.into_any_element(),
            });
        }
    }

    fn request_row(
        &self,
        w: &crate::core::Workspace,
        col_id: &str,
        ri: usize,
        r: &crate::core::Request,
        indent: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.pal;
        let hover = p.hover;
        let active = w.active_tab == r.id;
        let drop = self.req_drop.as_ref().filter(|(id, _)| *id == r.id).map(|(_, after)| *after);
        let (rid1, rid2, rid3, rid4) = (r.id.clone(), r.id.clone(), r.id.clone(), r.id.clone());
        let col = col_id.to_string();
        let (gp, gname, gcolor) = (p.clone(), r.name.clone(), method_color(p, &r.method));
        div()
            .id(eid("req", &r.id))
            .relative()
            .w_full()
            .h(px(27.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .pl(px(30. + indent))
            .pr(px(6.))
            .gap(px(7.))
            .rounded(px(6.))
            .cursor_pointer()
            .border_1()
            .border_color(transparent_black())
            .when(active, |d| d.bg(hx(p.field)).border_color(hx(p.border)))
            .when(!active, |d| d.hover(move |s| s.bg(hx(hover))))
            .child(dot(method_color(p, &r.method), 4.))
            .child(label_trunc(r.name.clone(), 11., if active { 620. } else { 480. }, if active { p.text } else { p.muted }).flex_1())
            .when_some(drop, |d, after| {
                let line = div().absolute().left(px(4.)).right(px(4.)).h(px(2.)).rounded(px(1.)).bg(hx(p.accent));
                d.child(if after { line.bottom(px(-1.)) } else { line.top(px(-1.)) })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = None;
                this.s.open_request(&rid1);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let items = this.request_menu(&rid2);
                    this.open_menu(items, ev.position);
                    cx.notify();
                }),
            )
            .on_drag(TreeDrag::Request { col: col.clone(), req: r.id.clone() }, move |_, _, _, cx| {
                cx.new(|_| drag_ghost(&gp, gname.clone(), Some(gcolor), ""))
            })
            .on_drag_move::<TreeDrag>(cx.listener(move |this, ev: &DragMoveEvent<TreeDrag>, _, cx| {
                let inside = ev.bounds.contains(&ev.event.position);
                let other_request = matches!(ev.drag(cx), TreeDrag::Request { req, .. } if *req != rid3);
                let next = if inside && other_request {
                    let after = ev.event.position.y >= ev.bounds.origin.y + ev.bounds.size.height / 2.;
                    Some((rid3.clone(), after))
                } else if this.req_drop.as_ref().is_some_and(|(id, _)| *id == rid3) {
                    None
                } else {
                    return;
                };
                if this.req_drop != next {
                    this.req_drop = next;
                    cx.notify();
                }
            }))
            .on_drop::<TreeDrag>(cx.listener(move |this, d: &TreeDrag, _, cx| {
                let after = this.req_drop.take().filter(|(id, _)| *id == rid4).is_some_and(|(_, after)| after);
                this.col_drop = None;
                match d {
                    TreeDrag::Request { col: src, req } if *req != rid4 => {
                        let at = if after { ri + 1 } else { ri };
                        this.s.reorder_request(src, req, &col, Some(at));
                    }
                    TreeDrag::Request { .. } => {}
                    TreeDrag::Collection(_) => this.s.drop_on(d, &col),
                }
                cx.notify();
            }))
            .into_any_element()
    }

    // Stage.

    /// The open request tabs above the request page (openTabs).
    fn open_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let hover = p.hover;
        let mut tabs = vec![];
        if let Some(w) = self.s.ws() {
            for id in &w.open_tabs {
                let Some((r, _)) = w.request(id) else { continue };
                let on = w.active_tab == *id;
                let (id1, id2) = (id.clone(), id.clone());
                tabs.push(
                    div()
                        .id(eid("tab", id))
                        .h(px(28.))
                        .flex_none()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(1.))
                        .pl(px(2.))
                        .pr(px(4.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(transparent_black())
                        .when(on, |d| d.bg(hx(p.field)).border_color(hx(p.border)))
                        .when(!on, |d| d.hover(move |s| s.bg(hx(hover))))
                        .child(
                            button_base(eid("tab-label", id))
                                .h(px(26.))
                                .px(px(6.))
                                .gap(px(6.))
                                .child(dot(method_color(p, &r.method), 5.))
                                .child(label_trunc(r.name.clone(), 10.8, if on { 620. } else { 480. }, if on { p.text } else { p.muted }).max_w(px(126.)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.s.activate_tab(&id1);
                                    cx.notify();
                                })),
                        )
                        .child(icon_button(eid("tab-close", id), p, "x", "Close tab", 21.).on_click(cx.listener(move |this, _, _, cx| {
                            this.s.close_tab(&id2);
                            cx.notify();
                        })))
                        .with_animation(
                            ElementId::Name(format!("tab-in-{id}").into()),
                            Animation::new(Duration::from_millis(150)).with_easing(ease_out),
                            |el, t| el.opacity(t),
                        ),
                );
            }
        }
        div()
            .h(px(38.))
            .pt(px(1.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .px(px(8.))
            .gap(px(5.))
            .border_b_1()
            .border_color(hx(p.border))
            .child(
                div()
                    .id("tabs-scroll")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .overflow_x_scroll()
                    .child(div().flex().flex_row().items_center().gap(px(4.)).children(tabs)),
            )
            .child(icon_button("tabs-new", p, "plus", "New request", 26.).on_click(cx.listener(|this, _, _, cx| {
                this.s.new_request();
                cx.notify();
            })))
    }

    /// The request page: its tabs, then the editor or an empty state.
    fn request_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let tabs = self.open_tabs(cx);
        let body = if self.s.ws().is_none() {
            empty_state(&p, "send", "No workspace", "Create a workspace to start sending requests.", None).into_any_element()
        } else if self.s.active_request().is_none() {
            let action = accent_button("empty-new-request", &p, "New request", "plus")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.s.new_request();
                    cx.notify();
                }))
                .into_any_element();
            empty_state(&p, "send", "Nothing open yet", "Pick a request from a collection, or start with a blank one.", Some(action))
                .into_any_element()
        } else {
            self.request_area(window, cx)
        };
        // requestStage: the tabs sit against the stage's top border.
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .px(px(24.))
            .pb(px(28.))
            .child(tabs)
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .into_any_element()
    }

    /// A secondary page's header: Back, the page icon and title (pageHeader).
    fn page_header(&self, page: Page, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let (title, ic) = page.meta();
        let (hover, hover_border) = (p.hover, p.muted.alpha(0.45));
        div()
            .w_full()
            .h(px(48.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .px(px(16.))
            .gap(px(11.))
            .border_b_1()
            .border_color(hx(p.border))
            .child(
                button_base("page-back")
                    .h(px(30.))
                    .px(px(10.))
                    .gap(px(6.))
                    .rounded(px(8.))
                    .bg(hx(p.field))
                    .border_1()
                    .border_color(hx(p.border))
                    .hover(move |s| s.bg(hx(hover)).border_color(hx(hover_border)))
                    .tooltip(tooltip(p, "Back to requests"))
                    .child(icon("arrow-left", 14., p.text))
                    .child(label("Back", 12., 620., p.text))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_page(Page::Request);
                        cx.notify();
                    })),
            )
            .child(div().w(px(1.)).h(px(18.)).flex_none().bg(hx(p.border)))
            .child(icon(ic, 15., p.muted))
            .child(label(title, 13.5, 650., p.text))
    }

    fn stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = self.s.page;
        let page_key = format!("page:{:?}:{}", page, self.s.data.active_workspace);
        let body = match page {
            Page::Request => self.request_page(window, cx),
            _ => {
                let header = self.page_header(page, cx);
                let content = match page {
                    Page::Collections => self.collections_page(window, cx),
                    Page::Workspaces => self.workspaces_page(window, cx),
                    Page::Environments => self.environments_page(window, cx),
                    _ => self.history_page(window, cx),
                };
                // stageBezel: tool-style pages keep the stage's inset.
                let content = if matches!(page, Page::Environments | Page::History) {
                    div().flex_1().min_h_0().w_full().flex().flex_col().pt(px(22.)).px(px(24.)).pb(px(28.)).child(content).into_any_element()
                } else {
                    div().flex_1().min_h_0().w_full().flex().flex_col().child(content).into_any_element()
                };
                div().flex_1().min_h_0().flex().flex_col().child(header).child(content).into_any_element()
            }
        };
        let p = &self.pal;
        div().flex_1().min_w_0().h_full().flex().flex_col().child(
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

/// A chevron that turns to point up while its menu is open.
fn chevron(size: f32, color: Color, open: bool, key: String) -> impl IntoElement {
    icon("chevron-down", size, color).with_animation(ElementId::Name(key.into()), Animation::new(Duration::from_millis(160)), move |el, t| {
        let a = if open { t } else { 1.0 - t };
        el.with_transformation(Transformation::rotate(radians(a * std::f32::consts::PI)))
    })
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        suppress_tooltips(self.menu.is_some());
        self.sync_theme(window, cx);
        self.sync_request(window, cx);
        self.sync_pages(window, cx);
        self.sync_modals(window, cx);
        if !cx.has_active_drag() {
            self.col_drop = None;
            self.req_drop = None;
            self.top_drop = false;
        }
        // A theme preview is not a change to keep.
        if self.s.theme_preview_last.is_empty() {
            self.s.autosave();
        }
        let p = self.pal.clone();
        let side_w = self.side_width(window);
        let title = self.title_bar(window, cx);
        let stage = self.stage(window, cx);
        let sidebar = (side_w > 1.0).then(|| self.sidebar(side_w, cx));
        let material = self.s.data.settings.material.clone();
        let mut applied = std::mem::take(&mut self.material_applied);
        settings::apply_material(window, &mut applied, &material);
        self.material_applied = applied;
        let top = self.top_window() == 1;
        let ws_pop = top.then(|| self.workspace_popover(window, cx)).flatten();
        let env_pop = top.then(|| self.environment_popover(window, cx)).flatten();
        let overlays = top.then(|| self.request_overlays(window, cx)).flatten();
        let modal = top.then(|| self.modal_layer(window, cx)).flatten();
        let menu = top.then(|| self.menu_layer(window, cx)).flatten();
        let toasts = top.then(|| self.toast_layer(window, cx)).flatten();
        let (chrome, fill) = self.chrome(&p);
        div()
            .id("root")
            .key_context("OxidePost")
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
            // The frameless window's top pixel is the system's edge line.
            .when(!window.is_maximized() && !window.is_fullscreen(), |d| d.pt(px(1.)))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(|this, _: &CommandPalette, _, cx| {
                this.open_palette();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewRequest, _, cx| {
                this.menu = None;
                this.s.new_request();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewWorkspace, _, cx| {
                this.menu = None;
                this.s.open_new_workspace();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SendRequest, _, cx| {
                this.send_active(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.open_settings("appearance", cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenCertificates, _, cx| {
                this.open_settings("certificates", cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.toggle_sidebar();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowRequest, _, cx| {
                this.set_page(Page::Request);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowCollections, _, cx| {
                this.set_page(Page::Collections);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowEnvironments, _, cx| {
                this.set_page(Page::Environments);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowHistory, _, cx| {
                this.set_page(Page::History);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowWorkspaces, _, cx| {
                this.set_page(Page::Workspaces);
                cx.notify();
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
            .children(env_pop)
            .children(overlays)
            .children(modal)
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
