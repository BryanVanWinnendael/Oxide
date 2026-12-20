//! The storefront (store.go): the hub's own update, a failed catalog check,
//! the featured hero and the whole suite as wide capsules. The shared app
//! pieces (tile, state pill, actions, error line) live here too.

use gpui::prelude::*;
use gpui::*;

use super::MainView;
use super::kit::*;
use crate::core::catalog::{self, App as CatalogApp};
use crate::core::hub::{self, Pill};
use crate::icons::app_glyph;
use crate::state::Page;
use crate::theme::{Color, contrast_text, readable_ink};

impl MainView {
    pub(super) fn store_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let mut col = div().w_full().flex().flex_col().gap(px(16.));
        col = col.children(self.self_update_notice(cx)).children(self.store_notice(cx));
        if self.s.apps.is_empty() {
            return col
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .child(label("No apps in the catalog", 15., 650., p.text))
                        .child(label("Publish a catalog.json in the project's latest GitHub release.", 12., 400., p.muted)),
                )
                .into_any_element();
        }
        let apps = self.s.apps.clone();
        for app in catalog::featured(&apps) {
            col = col.child(self.hero(app, cx));
        }
        col = col.child(section_label(&p, "ALL APPS", &hub::store_meta(apps.len(), &self.s.catalog_updated)));
        let rows: Vec<AnyElement> = apps.iter().map(|a| self.store_row(a, cx)).collect();
        col.child(div().w_full().flex().flex_col().gap(px(10.)).children(rows)).into_any_element()
    }

    /// The hub's own update, where it cannot be missed.
    fn self_update_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.s.hub_update_available() {
            return None;
        }
        let p = &self.pal;
        let ink = readable_ink(p.warn, p);
        let text = format!("Oxide Hub {} is available (you have {}).", self.s.hub.version, catalog::VERSION);
        let busy = self.s.busy_of(catalog::SELF_ID).is_some();
        let row = div()
            .w_full()
            .h(px(38.))
            .flex_none()
            .px(px(10.))
            .rounded(px(9.))
            .gap(px(9.))
            .flex()
            .flex_row()
            .items_center()
            .bg(hx(p.warn.alpha(0.1)))
            .border_1()
            .border_color(hx(p.warn.alpha(0.30)))
            .child(icon("refresh", 14., ink))
            .child(label_trunc(text, 11., 400., ink).flex_1());
        let row = if busy {
            row.child(spinner("self-update", 13., ink)).child(label("Updating…", 11., 400., ink))
        } else {
            row.child(accent_button("self-update", p, "Update Oxide Hub", "refresh").on_click(cx.listener(|this, _, _, cx| {
                this.s.start_self_update();
                cx.notify();
            })))
        };
        Some(row.into_any_element())
    }

    /// A failed catalog check: the built-in list stays, Retry asks again.
    fn store_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.s.catalog_err.is_empty() {
            return None;
        }
        let p = &self.pal;
        let ink = readable_ink(p.bad, p);
        Some(
            div()
                .w_full()
                .h(px(36.))
                .flex_none()
                .px(px(10.))
                .rounded(px(9.))
                .gap(px(9.))
                .flex()
                .flex_row()
                .items_center()
                .bg(hx(p.bad.alpha(0.09)))
                .border_1()
                .border_color(hx(p.bad.alpha(0.30)))
                .child(icon("alert", 14., ink))
                .child(label_trunc(format!("Showing the built-in apps: {}", self.s.catalog_err), 11., 400., ink).flex_1())
                .child(quiet_button("catalog-retry", p, "Retry", "refresh", false).on_click(cx.listener(|this, _, _, cx| {
                    this.s.load_catalog();
                    cx.notify();
                })))
                .into_any_element(),
        )
    }

    fn hero(&self, app: &CatalogApp, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let hover_border = p.border.mix(p.text, 0.10);
        let id = app.id.clone();
        let text_col = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .items_start()
            .py(px(20.))
            .px(px(22.))
            .gap(px(7.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .child(self.app_tile(app, 34.))
                    .child(div().flex().flex_col().child(tracked("FEATURED APP", 9., 700., p.muted, 1.3)).child(label(app.short.clone(), 10.5, 400., p.muted))),
            )
            .child(tracked(&app.name, 27., 720., p.text, -0.6).mt(px(2.)))
            .child(para(app.tagline.clone(), 12.5, p.muted, 2).max_w(px(430.)).flex_none())
            .child(div().flex().flex_row().flex_none().gap(px(6.)).mt(px(2.)).children(app.facts.iter().map(|f| chip(p, f))))
            .child(div().flex_1())
            .child(label_trunc(self.s.meta_line(app, true), 10.5, 400., p.muted).flex_none())
            .child(div().flex().flex_row().flex_none().items_center().gap(px(8.)).children(self.actions(app, false, "hero", cx)))
            .children(self.error_line(app));
        div()
            .id(eid("hero", &app.id))
            .w_full()
            .h(px(258.))
            .flex_none()
            .flex()
            .flex_row()
            .rounded(px(16.))
            .border_1()
            .border_color(hx(p.border))
            .overflow_hidden()
            .cursor_pointer()
            .bg(linear_gradient(150., linear_color_stop(hx(p.field), 0.), linear_color_stop(hx(p.panel), 1.)))
            .hover(move |s| s.border_color(hx(hover_border)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.s.go_detail(&id);
                cx.notify();
            }))
            .child(text_col)
            .child(div().w(px(1.)).h_full().flex_none().bg(hx(p.border)))
            .child(div().w(px(412.)).h_full().flex_none().child(self.hero_shot(app)))
            .into_any_element()
    }

    /// The featured app's real screen, full bleed.
    fn hero_shot(&self, app: &CatalogApp) -> AnyElement {
        let p = &self.pal;
        match self.s.hero(app, p.dark) {
            Some(pic) => img(pic).size_full().object_fit(ObjectFit::Cover).rounded_tr(px(15.)).rounded_br(px(15.)).into_any_element(),
            None => div()
                .size_full()
                .bg(hx(p.bg))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(app_glyph(&app.id), 26., p.muted))
                .into_any_element(),
        }
    }

    /// One capsule in the suite index.
    fn store_row(&self, app: &CatalogApp, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let hover = p.hover;
        let id = app.id.clone();
        let err = self.s.error_of(&app.id);
        let small = if err.is_empty() {
            label_trunc(self.s.meta_line(app, false), 10.5, 400., p.muted)
        } else {
            label_trunc(err.to_string(), 10.5, 400., readable_ink(p.bad, p))
        };
        div()
            .id(eid("row", &app.id))
            .w_full()
            .h(px(126.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .p(px(12.))
            .gap(px(14.))
            .rounded(px(14.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .cursor_pointer()
            .hover(move |s| s.bg(hx(hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.s.go_detail(&id);
                cx.notify();
            }))
            .child(self.preview(app, 163., 102., 10.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(tracked(&app.name, 14.5, 680., p.text, -0.15))
                            .children(self.state_pill(app)),
                    )
                    .child(label_trunc(app.tagline.clone(), 11.5, 400., p.muted))
                    .child(small),
            )
            .children(self.actions(app, true, "row", cx))
            .into_any_element()
    }

    /// A real capture of the app in a framed, shadowed box.
    fn preview(&self, app: &CatalogApp, w_: f32, h_: f32, radius: f32) -> AnyElement {
        let p = &self.pal;
        let frame = div()
            .w(px(w_))
            .h(px(h_))
            .flex_none()
            .rounded(px(radius))
            .overflow_hidden()
            .bg(hx(p.bg))
            .border_1()
            .border_color(hx(p.border))
            .shadow(vec![BoxShadow {
                color: hx(Color::rgba(0, 0, 0, 0.28)),
                offset: point(px(0.), px(10.)),
                // MyGo's Shadow(0, 10, 24): GPUI's blur reaches twice as
                // far for the same radius.
                blur_radius: px(12.),
                spread_radius: px(0.),
                inset: false,
            }]);
        match self.s.preview(app, p.dark) {
            Some(pic) => frame.child(img(pic).size_full().object_fit(ObjectFit::Cover).rounded(px(radius - 1.))),
            None => frame.flex().items_center().justify_center().child(icon(app_glyph(&app.id), 22., p.muted)),
        }
        .into_any_element()
    }

    /// The app's mark, or its line glyph on its accent.
    pub(super) fn app_tile(&self, app: &CatalogApp, size: f32) -> AnyElement {
        let p = &self.pal;
        let tile = div().size(px(size)).flex_none().rounded(px(size * 0.26)).flex().items_center().justify_center();
        if let Some(pic) = self.s.logo(app) {
            return tile.child(img(pic).size(px(size)).object_fit(ObjectFit::Contain)).into_any_element();
        }
        let accent = if app.accent.is_empty() { p.accent } else { Color::hex(&app.accent) };
        tile.bg(hx(accent)).child(icon(app_glyph(&app.id), size * 0.5, contrast_text(accent))).into_any_element()
    }

    /// The install state in words, with color as a second cue.
    pub(super) fn state_pill(&self, app: &CatalogApp) -> Option<AnyElement> {
        let p = &self.pal;
        let pill = Pill::of(app, self.s.installs.get(&app.id))?;
        let color = match pill {
            Pill::Installed => p.good,
            Pill::UpdateReady => p.warn,
        };
        let ink = readable_ink(color, p);
        Some(
            div()
                .h(px(20.))
                .px(px(7.))
                .rounded(px(6.))
                .gap(px(5.))
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .bg(hx(color.alpha(0.14)))
                .child(dot(ink, 5.))
                .child(label(pill.label(), 9.5, 650., ink))
                .into_any_element(),
        )
    }

    /// The one primary action the app's state calls for, plus uninstall
    /// when it is installed. `at` keeps the ids of the hero, the row and
    /// the detail page apart.
    pub(super) fn actions(&self, app: &CatalogApp, compact: bool, at: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = &self.pal;
        let key = |what: &str| eid(&format!("{what}-{at}"), &app.id);
        if let Some(busy) = self.s.busy_of(&app.id) {
            return vec![
                div()
                    .h(px(34.))
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(9.))
                    .child(spinner(&format!("{at}-{}", app.id), 14., p.text))
                    .child(label(busy.label(&app.name), 12., 600., p.text))
                    .into_any_element(),
            ];
        }
        if self.s.confirm == app.id {
            let a1 = app.clone();
            return vec![
                div()
                    .h(px(34.))
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .child(label(format!("Remove {}?", app.name), 11.5, 400., p.muted))
                    .child(danger_button(key("remove"), p, "Remove", "trash").on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.s.start_uninstall(&a1);
                        cx.notify();
                    })))
                    .child(quiet_button(key("keep"), p, "Keep", "", false).on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.s.confirm.clear();
                        cx.notify();
                    })))
                    .into_any_element(),
            ];
        }
        let named = |verb: &str| if compact { verb.to_string() } else { format!("{verb} {}", app.name) };
        let a = app.clone();
        let Some(info) = self.s.installs.get(&app.id) else {
            return vec![
                accent_button(key("install"), p, &named("Install"), "download")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.s.start_install(&a);
                        cx.notify();
                    }))
                    .into_any_element(),
            ];
        };
        let primary = if info.version != app.version {
            accent_button(key("update"), p, &named("Update"), "refresh").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.s.start_install(&a);
                cx.notify();
            }))
        } else {
            accent_button(key("open"), p, &named("Open"), "play").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.s.launch(&a);
                cx.notify();
            }))
        };
        let id = app.id.clone();
        let uninstall = quiet_button(key("uninstall"), p, "Uninstall", "trash", true).on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.s.confirm = id.clone();
            cx.notify();
        }));
        vec![primary.into_any_element(), uninstall.into_any_element()]
    }

    /// The app's last error, beside an alert glyph.
    pub(super) fn error_line(&self, app: &CatalogApp) -> Option<AnyElement> {
        let msg = self.s.error_of(&app.id);
        if msg.is_empty() {
            return None;
        }
        let p = &self.pal;
        let ink = readable_ink(p.bad, p);
        Some(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_none()
                .items_start()
                .gap(px(7.))
                .child(icon("alert", 13., ink))
                .child(para(msg.to_string(), 11., ink, 2).flex_1().min_w_0())
                .into_any_element(),
        )
    }

    /// Back to the store from anywhere (shared by detail and library).
    pub(super) fn go_store(&mut self, cx: &mut Context<Self>) {
        self.s.go_page(Page::Store);
        cx.notify();
    }
}
