//! The dialogs: the command palette (search.go) and the confirm dialog
//! (settings.go confirmDialog).

use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement;

use super::MainView;
use super::kit::*;
use super::menu::field_menu;
use crate::state::Command;
use crate::theme::Color;

impl MainView {
    /// Runs a palette row: the state's part, then the window work.
    fn run_command(&mut self, cmd: &Command, cx: &mut Context<Self>) {
        self.s.run_palette(cmd);
        match cmd {
            Command::Settings => self.open_settings("appearance", cx),
            Command::Accounts => self.open_settings("accounts", cx),
            Command::ToggleSidebar => {
                // The state flipped the flag; animate from where it was.
                self.s.sidebar_collapsed = !self.s.sidebar_collapsed;
                self.toggle_sidebar();
            }
            _ => {}
        }
    }

    /// Enter in the palette's search runs the first match.
    pub fn run_first_command(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.s.palette_rows().into_iter().next() {
            self.run_command(&row.cmd, cx);
            cx.notify();
        }
    }

    /// A centered dialog over a dimmed window.
    fn dialog(&self, window: &Window, key: (&'static str, usize), title: String, width: f32, body: Div, close: fn(&mut MainView), cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let panel = div()
            .id("dialog")
            .w(px(width))
            .max_w(relative(0.94))
            .max_h(relative(0.92))
            .flex()
            .flex_col()
            .p(px(20.))
            .gap(px(14.))
            .bg(hx(p.panel))
            .rounded(px(16.))
            .border_1()
            .border_color(hx(p.border))
            .shadow(vec![BoxShadow {
                color: hx(Color::rgb(0, 0, 0).alpha(0.34)),
                offset: point(px(0.), px(22.)),
                blur_radius: px(60.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(label_trunc(title, 16., 700., p.text).flex_1())
                    .child(icon_button("dialog-close", p, "x", "Close", 28.).on_click(cx.listener(move |this, _, _, cx| {
                        close(this);
                        cx.notify();
                    }))),
            )
            .child(div().id("dialog-body").w_full().flex_shrink(1.).min_h_0().child(body).overflow_y_scrollbar());
        let seq = key.1 as u64;
        let root = div()
            .id("dialog-backdrop")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hx(Color::rgb(0, 0, 0).alpha(0.62)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    close(this);
                    cx.notify();
                }),
            )
            .child(panel.with_animation(
                ElementId::NamedInteger(format!("{}-in", key.0).into(), seq),
                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                |el, t| el.opacity(t).mt(px(-16. * (1. - t))),
            ))
            .with_animation(
                ElementId::NamedInteger(format!("{}-backdrop", key.0).into(), seq),
                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                |el, t| el.opacity(t),
            );
        layer(window, 2, root)
    }

    /// The confirmation popup (confirmDialog).
    pub fn confirm_layer(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let c = self.s.confirm.as_ref()?;
        let p = &self.pal;
        let title = if c.title.is_empty() { "Are you sure?".to_string() } else { c.title.clone() };
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(para(c.info.clone(), 11.2, p.muted))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(div().flex_1())
                    .child(plain_button("confirm-cancel", p, "Cancel", "").on_click(cx.listener(|this, _, _, cx| {
                        this.s.confirm = None;
                        cx.notify();
                    })))
                    .child(danger_button("confirm-ok", p, &c.action, c.icon).on_click(cx.listener(|this, _, _, cx| {
                        this.s.run_confirm();
                        cx.notify();
                    }))),
            );
        Some(self.dialog(window, ("confirm", 0), title, 430., body, |this| this.s.confirm = None, cx))
    }

    /// The command palette (search.go).
    pub fn palette_layer(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.s.search_open {
            return None;
        }
        let p = &self.pal;
        let field_bg = p.field;
        let rows = self.s.palette_rows();
        let mut list = div().w_full().flex().flex_col().gap(px(2.));
        if rows.is_empty() {
            list = list.child(label("No commands match.", 11., 400., p.muted).p(px(10.)));
        }
        for (i, row) in rows.into_iter().enumerate() {
            let theme = match &row.cmd {
                Command::Theme(id) => id.clone(),
                _ => String::new(),
            };
            let cmd = row.cmd.clone();
            list = list.child(
                div()
                    .id(ElementId::NamedInteger("cmd".into(), i as u64))
                    .w_full()
                    .h(px(38.))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(9.))
                    .gap(px(9.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hx(field_bg)))
                    .child(icon(row.icon, 15., p.muted))
                    .child(label_trunc(row.label, 11.5, 560., p.text).flex_1())
                    .child(label_trunc(row.hint, 9.5, 400., p.muted).max_w(px(240.)))
                    .when(!theme.is_empty(), |d| {
                        d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered {
                                this.s.preview_theme(&theme);
                                cx.notify();
                            }
                        }))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run_command(&cmd, cx);
                        cx.notify();
                    })),
            );
        }
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                input_frame(p, 36.).relative().child(focus_ring(self.inp.search.read(cx).focus_handle(cx), p.accent, 8.)).child(
                    Input::new(&self.inp.search)
                        .context_menu(field_menu(cx.weak_entity(), self.inp.search.clone()))
                        .appearance(false)
                        .w_full()
                        .h_full()
                        .px(px(0.))
                        .text_size(px(12.5)),
                ),
            )
            .child(div().id("palette-scroll").w_full().max_h(px(400.)).child(list).overflow_y_scrollbar());
        let title = if self.s.search_theme_mode { "Choose theme" } else { "Commands" };
        Some(self.dialog(window, ("palette", self.palette_seq), title.into(), 560., body, |this| this.s.close_palette(), cx))
    }
}
