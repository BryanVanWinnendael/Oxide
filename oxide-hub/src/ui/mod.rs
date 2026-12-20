//! The GPUI views. Layout values follow the Go app's MyGo views; one
//! `MainView` owns the state. This file is the shell (app.go, shell.go):
//! window frame, sidebar, stage and its header, shortcuts, theme and the
//! background job runner. The pages live in `store.rs`, `library.rs`,
//! `detail.rs` (with the lightbox) and `about.rs`.

mod about;
mod detail;
pub mod kit;
mod library;
mod store;
pub mod winstate;

use gpui::prelude::*;
use gpui::*;
use gpui_component::scroll::ScrollableElement;

use crate::core::catalog::App as CatalogApp;
use crate::state::{Page, Picture, State};
use crate::theme::{self, Color, Palette, contrast_text};
use kit::*;

/// The sidebar's width (shell.go sidebarWidth).
pub const SIDEBAR_WIDTH: f32 = 246.0;

actions!(oxide_hub, [GoStore, GoLibrary, GoAbout, RefreshAll, Dismiss, PrevShot, NextShot]);

/// app.go's shortcuts: Ctrl+1/2/3 pick a page, Ctrl+R refreshes; the
/// lightbox takes Esc and the arrow keys.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-1", GoStore, None),
        KeyBinding::new("ctrl-2", GoLibrary, None),
        KeyBinding::new("ctrl-3", GoAbout, None),
        KeyBinding::new("ctrl-r", RefreshAll, None),
        KeyBinding::new("escape", Dismiss, None),
        KeyBinding::new("left", PrevShot, None),
        KeyBinding::new("right", NextShot, None),
    ]);
}

pub struct MainView {
    pub s: State,
    pub pal: Palette,
    focus: FocusHandle,
    theme_key: String,
    /// Oxide Hub's own mark, from resources/icon.png.
    hub_icon: Option<Picture>,
    /// The control under the pointer whose label lifts on hover; GPUI lays
    /// text out with its color, so hover styles cannot recolor labels.
    pub hovered: SharedString,
    _subs: Vec<Subscription>,
}

impl MainView {
    pub fn new(s: State, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe_window_appearance(window, |_, _, cx| cx.notify())];
        let pal = s.palette();
        MainView {
            s,
            pal,
            focus: cx.focus_handle(),
            theme_key: String::new(),
            hub_icon: crate::state::decode_max(include_bytes!("../../resources/icon.png"), 72),
            hovered: SharedString::default(),
            _subs: subs,
        }
    }

    /// An `on_hover` handler that keeps [`MainView::hovered`] on `key`.
    pub fn track_hover(&self, key: impl Into<SharedString>, cx: &mut Context<Self>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let key: SharedString = key.into();
        cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered {
                this.hovered = key.clone();
            } else if this.hovered == key {
                this.hovered = SharedString::default();
            } else {
                return;
            }
            cx.notify();
        })
    }

    pub fn focus_root(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// Runs the state's queued jobs on background threads and applies their
    /// results here, which may queue more.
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

    fn sync_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.s.system_dark = !matches!(window.appearance(), WindowAppearance::Light | WindowAppearance::VibrantLight);
        let p = self.s.palette();
        if p.id != self.theme_key {
            self.theme_key = p.id.to_string();
            theme::apply_component_theme(&p, cx);
        }
        self.pal = p;
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        if self.s.shot_open {
            self.s.shot_open = false;
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    /// The gallery length of the app the lightbox shows, if it is open.
    fn open_gallery_len(&self) -> Option<usize> {
        if !self.s.shot_open || self.s.page != Page::Detail {
            return None;
        }
        let app = self.s.app_by_id(&self.s.detail_id)?;
        Some(app.screenshot_refs(self.pal.dark).len())
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        match self.open_gallery_len() {
            Some(n) => {
                self.s.step_shot(delta, n);
                cx.notify();
            }
            None => cx.propagate(),
        }
    }

    // Sidebar (shell.go).

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let brand = div()
            .id("brand")
            .h(px(38.))
            .flex_none()
            .px(px(6.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(9.))
            .window_control_area(WindowControlArea::Drag)
            .child(self.brand_tile())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(tracked("Oxide Hub", 13., 750., p.text, -0.15).line_height(px(16.)))
                    .child(tracked("Oxide suite", 9., 400., p.muted, 0.2).line_height(px(12.))),
            );
        let badge = self.s.installed_badge();
        let nav = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .mt(px(8.))
            .mx(px(2.))
            .child(self.nav_item(Page::Store, "store", "Store", String::new(), cx))
            .child(self.nav_item(Page::Library, "library", "Library", badge, cx))
            .child(self.nav_item(Page::About, "info", "About", String::new(), cx));
        let apps = self.s.apps.clone();
        let suite = div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .mt(px(16.))
            .mx(px(2.))
            .child(div().h(px(20.)).flex_none().px(px(6.)).flex().items_center().child(tracked("SUITE", 9.5, 700., p.muted, 1.2)))
            .children(apps.iter().map(|a| self.suite_row(a, cx)));
        div()
            .w(px(SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .pt(px(8.))
            .pr(px(8.))
            .pb(px(12.))
            .pl(px(10.))
            .gap(px(4.))
            .child(brand)
            .child(nav)
            .child(suite)
            .child(div().flex_1())
            .child(self.theme_toggle(cx))
    }

    /// The hub's logo on a white face in both themes.
    fn brand_tile(&self) -> Div {
        let tile = div().size(px(26.)).flex_none().rounded(px(8.)).bg(hx(Color::hex("#ffffff"))).flex().items_center().justify_center();
        match &self.hub_icon {
            Some(img_) => tile.child(img(img_.clone()).size(px(18.)).object_fit(ObjectFit::Contain)),
            None => tile.child(icon("tiles", 15., Color::hex("#111111"))),
        }
    }

    fn nav_item(&self, target: Page, ic: &str, text: &str, meta: String, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let on = self.s.page == target || (target == Page::Store && self.s.page == Page::Detail);
        let key = SharedString::from(format!("nav:{text}"));
        let hover_bg = p.field.alpha(0.55);
        let fg = if on || self.hovered == key { p.text } else { p.muted };
        button_base(eid("nav", text))
            .w_full()
            .h(px(34.))
            .px(px(10.))
            .gap(px(9.))
            .rounded(px(9.))
            .justify_start()
            .when(on, |b| b.bg(hx(p.field)))
            .when(!on, |b| b.hover(move |s| s.bg(hx(hover_bg))))
            .on_hover(self.track_hover(key, cx))
            .child(icon(ic, 15., fg))
            .child(label_trunc(text.to_string(), 12.5, 600., fg).flex_1())
            .when(!meta.is_empty(), |b| b.child(label(meta, 10.5, 600., p.muted)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.s.go_page(target);
                cx.notify();
            }))
    }

    /// One app in the suite list: a dot for its state, its version, and a
    /// play glyph when a click opens it.
    fn suite_row(&self, app: &CatalogApp, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let info = self.s.installs.get(&app.id);
        let busy = self.s.busy_of(&app.id).is_some();
        let (mut dot_c, mut version) = (p.muted.alpha(0.5), String::new());
        if let Some(i) = info {
            dot_c = p.good;
            version = i.version.clone();
        }
        if busy {
            dot_c = p.warn;
            version.clear();
        }
        let opens = info.is_some() && !busy;
        let tip = if opens { format!("Open {}", app.name) } else { format!("View {} in the store", app.name) };
        let hover = p.field.alpha(0.55);
        let app_c = app.clone();
        button_base(eid("suite", &app.id))
            .w_full()
            .h(px(28.))
            .px(px(6.))
            .gap(px(8.))
            .rounded(px(7.))
            .justify_start()
            .hover(move |s| s.bg(hx(hover)))
            .tooltip(tooltip(p, tip))
            .child(dot(dot_c, 6.))
            .child(label_trunc(app.name.clone(), 12., 550., p.text).flex_1())
            .when(!version.is_empty(), |b| b.child(label(version, 10., 400., p.muted)))
            .when(opens, |b| b.child(icon("play", 11., p.muted)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if opens {
                    this.s.launch(&app_c);
                } else {
                    this.s.go_page(Page::Store);
                }
                cx.notify();
            }))
    }

    /// The three-way theme choice at the foot of the sidebar.
    fn theme_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        div()
            .w_full()
            .h(px(30.))
            .flex_none()
            .p(px(3.))
            .rounded(px(9.))
            .gap(px(2.))
            .flex()
            .flex_row()
            .items_center()
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .child(self.theme_segment("system", "Auto", "monitor", cx))
            .child(self.theme_segment("nocturne", "Night", "moon", cx))
            .child(self.theme_segment("daylight", "Day", "sun", cx))
    }

    fn theme_segment(&self, id: &'static str, text: &str, ic: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let on = self.s.theme_setting == id;
        let key = SharedString::from(format!("theme:{id}"));
        let fg = if on || self.hovered == key { p.text } else { p.muted };
        button_base(eid("theme", id))
            .flex_1()
            .h(px(22.))
            .rounded(px(7.))
            .gap(px(5.))
            .when(on, |b| b.bg(hx(p.field.mix(p.text, 0.10))))
            .on_hover(self.track_hover(key, cx))
            .child(icon(ic, 11., fg))
            .child(label(text.to_string(), 10., 600., fg))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.s.set_theme(id);
                cx.notify();
            }))
    }

    // Stage.

    fn stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = self.pal.clone();
        let page = match self.s.page {
            Page::Store => self.store_page(cx),
            Page::Library => self.library_page(cx),
            Page::About => self.about_page(),
            Page::Detail => self.detail_page(cx),
        };
        // A page starts at its top, as each MyGo page is its own scroll.
        let scroll_id = SharedString::from(format!("stage-scroll:{:?}:{}", self.s.page, self.s.detail_id));
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(52.))
                    .flex_none()
                    .pr(px(8.))
                    .pl(px(20.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(div().id("stage-drag").flex_1().h_full().window_control_area(WindowControlArea::Drag))
                    .child(self.window_controls(window)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mr(px(4.))
                    .mb(px(4.))
                    .ml(px(4.))
                    .flex()
                    .flex_col()
                    .rounded(px(18.))
                    .bg(hx(p.panel))
                    .border_1()
                    .border_color(hx(p.border))
                    .overflow_hidden()
                    .child(
                        div()
                            .id(scroll_id)
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(div().w_full().pt(px(22.)).px(px(24.)).pb(px(28.)).flex().flex_col().child(page))
                            .overflow_y_scrollbar(),
                    ),
            )
    }

    fn window_controls(&self, window: &Window) -> impl IntoElement + use<> {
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
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        set_text_system(window);
        // The back link leaves with its page, without a hover-out.
        if self.s.page != Page::Detail && self.hovered == "link:back" {
            self.hovered = SharedString::default();
        }
        self.sync_theme(window, cx);
        self.run_jobs(cx);
        let p = self.pal.clone();
        let sidebar = self.sidebar(cx);
        let stage = self.stage(window, cx);
        let lightbox = self.lightbox(window, cx);
        div()
            .id("root")
            .key_context("OxideHub")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .bg(hx(p.bg))
            .text_color(hx(p.text))
            .font_family("Segoe UI")
            .text_size(px(13.))
            // MyGo lays text out at the font's own line height (Segoe UI:
            // ascent + descent = 1.33 em).
            .line_height(relative(1.33))
            // The frameless window's top pixel is the system's edge line.
            .when(!window.is_maximized() && !window.is_fullscreen(), |d| d.pt(px(1.)))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(|this, _: &GoStore, _, cx| {
                this.s.go_page(Page::Store);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &GoLibrary, _, cx| {
                this.s.go_page(Page::Library);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &GoAbout, _, cx| {
                this.s.go_page(Page::About);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &RefreshAll, _, cx| {
                this.s.refresh_all();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PrevShot, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &NextShot, _, cx| this.step(1, cx)))
            .child(sidebar)
            .child(stage)
            .children(lightbox)
    }
}
