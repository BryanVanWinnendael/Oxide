//! The library (library.go): what is installed on this PC, with the
//! actions that matter once an app is there.

use gpui::prelude::*;
use gpui::*;

use super::MainView;
use super::kit::*;
use crate::core::catalog::App as CatalogApp;

impl MainView {
    pub(super) fn library_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let installed: Vec<CatalogApp> = self.s.apps.iter().filter(|a| self.s.installs.contains_key(&a.id)).cloned().collect();
        if installed.is_empty() {
            return self.library_empty(cx);
        }
        let meta = format!("{} of {} apps", installed.len(), self.s.apps.len());
        let rows: Vec<AnyElement> = installed.iter().map(|a| self.library_row(a, cx)).collect();
        let errors: Vec<AnyElement> = installed.iter().filter_map(|a| self.error_line(a)).collect();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(section_label(&p, "INSTALLED", &meta))
            .children(rows)
            .children(errors)
            .into_any_element()
    }

    fn library_row(&self, app: &CatalogApp, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let version = self.s.installs.get(&app.id).map(|i| i.version.clone()).unwrap_or_default();
        let key = |what: &str| eid(&format!("lib-{what}"), &app.id);
        let controls = if self.s.confirm == app.id {
            let a = app.clone();
            div()
                .flex()
                .flex_row()
                .flex_none()
                .gap(px(8.))
                .child(danger_button(key("remove"), p, &format!("Remove {}", app.name), "trash").on_click(cx.listener(move |this, _, _, cx| {
                    this.s.start_uninstall(&a);
                    cx.notify();
                })))
                .child(quiet_button(key("keep"), p, "Keep", "", false).on_click(cx.listener(|this, _, _, cx| {
                    this.s.confirm.clear();
                    cx.notify();
                })))
        } else if self.s.busy_of(&app.id).is_some() {
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .child(spinner(&format!("lib-{}", app.id), 14., p.text))
                .child(label("Working…", 11.5, 400., p.muted))
        } else {
            let a = app.clone();
            let primary = if version != app.version {
                accent_button(key("update"), p, "Update", "refresh").on_click(cx.listener(move |this, _, _, cx| {
                    this.s.start_install(&a);
                    cx.notify();
                }))
            } else {
                accent_button(key("open"), p, "Open", "play").on_click(cx.listener(move |this, _, _, cx| {
                    this.s.launch(&a);
                    cx.notify();
                }))
            };
            let (id, a) = (app.id.clone(), app.clone());
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .child(primary)
                .child(quiet_button(key("uninstall"), p, "Uninstall", "trash", true).on_click(cx.listener(move |this, _, _, cx| {
                    this.s.confirm = id.clone();
                    cx.notify();
                })))
                .child(icon_button(&format!("folder:{}", app.id), p, "folder", "Open install folder").on_click(cx.listener(move |this, _, _, cx| {
                    this.s.open_folder(&a);
                    cx.notify();
                })))
        };
        div()
            .w_full()
            .h(px(76.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .py(px(12.))
            .px(px(14.))
            .gap(px(13.))
            .rounded(px(14.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .child(self.app_tile(app, 40.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(label_trunc(app.name.clone(), 13.5, 650., p.text))
                    .child(label_trunc(format!("Version {version} · {}", app.short), 10.5, 400., p.muted)),
            )
            .child(controls)
            .into_any_element()
    }

    fn library_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        div()
            .w_full()
            .min_h(px(430.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(9.))
            .child(
                div()
                    .size(px(46.))
                    .flex_none()
                    .rounded(px(13.))
                    .bg(hx(p.field))
                    .border_1()
                    .border_color(hx(p.border))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("library", 21., p.muted)),
            )
            .child(label("Nothing installed yet", 15., 650., p.text).mt(px(6.)))
            .child(label("Install an app from the store and it will show up here.", 12., 400., p.muted))
            .child(div().h(px(4.)))
            .child(accent_button("browse-store", p, "Browse the store", "store").on_click(cx.listener(|this, _, _, cx| this.go_store(cx))))
            .into_any_element()
    }
}
