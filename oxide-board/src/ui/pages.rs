//! The workspaces page (ui_pages.go) and the shared empty state.

use gpui::prelude::*;
use gpui::*;
use gpui_component::scroll::ScrollableElement;

use super::MainView;
use super::kit::*;
use crate::state::{count_cards, plural};

impl MainView {
    pub fn workspaces_page(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let many = self.s.data.workspaces.len() > 1;
        let mut col = div()
            .w_full()
            .max_w(px(1000.))
            .flex()
            .flex_col()
            .pt(px(22.))
            .pr(px(24.))
            .pb(px(28.))
            .pl(px(24.))
            .gap(px(12.))
            .child(para("Each workspace keeps its own boards and its own look. Switching workspaces switches both.", 10.8, p.muted));
        for ws in &self.s.data.workspaces {
            let active = ws.id == self.s.data.active_workspace;
            let meta = format!("{} · {}", plural(ws.boards.len(), "board", "boards"), plural(count_cards(ws), "card", "cards"));
            let (open_id, rename_id, del_id, del_name) = (ws.id.clone(), ws.id.clone(), ws.id.clone(), ws.name.clone());
            let mut name_row = div().flex().flex_row().items_center().gap(px(8.)).min_w_0().child(label_trunc(ws.name.clone(), 13., 650., p.text));
            if active {
                name_row = name_row.child(badge("active", p.good));
            }
            let row = div()
                .id(eid("workspace", &ws.id))
                .w_full()
                .h(px(74.))
                .flex()
                .flex_row()
                .items_center()
                .px(px(16.))
                .gap(px(12.))
                .bg(hx(p.panel))
                .rounded(px(14.))
                .border_1()
                .border_color(hx(if active { p.accent.alpha(0.28) } else { p.border }))
                .child(
                    div()
                        .size(px(38.))
                        .flex_none()
                        .rounded(px(10.))
                        .bg(hx(p.accent.alpha(0.14)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(label(first_letter(&ws.name), 15., 750., p.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(name_row)
                        .child(label_trunc(meta, 9.8, 400., p.muted)),
                )
                .when(!active, |d| {
                    d.child(plain_button(eid("ws-open", &ws.id), p, "Open", "").on_click(cx.listener(move |this, _, _, cx| {
                        this.s.switch_workspace(&open_id);
                        cx.notify();
                    })))
                })
                .child(icon_button(eid("ws-rename", &ws.id), p, "edit", "Rename workspace", 30.).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.s.open_rename_workspace(&rename_id);
                        cx.notify();
                    },
                )))
                .when(many, |d| {
                    d.child(icon_button(eid("ws-delete", &ws.id), p, "trash", "Delete workspace", 30.).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let id = del_id.clone();
                            this.s.open_confirm(
                                "Delete workspace?",
                                &format!("\u{201c}{del_name}\u{201d} and everything inside it will be removed."),
                                move |s| s.delete_workspace(&id),
                            );
                            cx.notify();
                        },
                    )))
                });
            col = col.child(row);
        }
        div().id("workspaces-page").flex_1().min_h_0().size_full().child(col).overflow_y_scrollbar()
    }

    pub fn empty_state<F: Fn(&mut MainView) + 'static>(
        &self,
        ic: &str,
        title: &str,
        body: &str,
        action: &str,
        cx: &mut Context<Self>,
        f: F,
    ) -> impl IntoElement + use<F> {
        let p = &self.pal;
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .p(px(28.))
            .child(
                div()
                    .size(px(52.))
                    .rounded(px(16.))
                    .bg(hx(p.accent.alpha(0.10)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(ic, 24., p.accent)),
            )
            .child(label(title.to_string(), 15., 650., p.text))
            .child(para(body.to_string(), 12., p.muted).max_w(px(330.)).text_center())
            .when(!action.is_empty(), |d| {
                d.child(accent_button("empty-action", p, action, "plus").on_click(cx.listener(move |this, _, _, cx| {
                    f(this);
                    cx.notify();
                })))
            })
    }
}
