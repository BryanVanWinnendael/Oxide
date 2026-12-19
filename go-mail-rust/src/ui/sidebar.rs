//! The sidebar (app.go sidebar, folderRow, reorderFolder): the account
//! switcher, Compose, the mailboxes with drag-to-reorder, the shared mailbox,
//! and Command / Settings / Log out at the bottom.

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::scroll::ScrollableElement;

use super::kit::*;
use super::{FolderDrag, Ghost, MainView, SIDEBAR_WIDTH};
use crate::core::SHARED;
use crate::mail::Folder;
use crate::theme::{Color, contrast_text};

/// The icon of a mailbox kind (folderIcon).
pub fn folder_icon(kind: &str) -> &'static str {
    match kind {
        "inbox" => "inbox",
        "sent" => "sent",
        "drafts" => "drafts",
        "trash" => "trash",
        "junk" => "junk",
        "flagged" => "flag",
        "archive" => "archive",
        "shared" => "shared",
        _ => "folder",
    }
}

/// A chevron that turns to point up while its menu is open.
pub fn chevron(size: f32, color: Color, open: bool, key: String) -> impl IntoElement {
    icon("chevron-down", size, color).with_animation(ElementId::Name(key.into()), Animation::new(Duration::from_millis(160)), move |el, t| {
        let a = if open { t } else { 1.0 - t };
        el.with_transformation(Transformation::rotate(radians(a * std::f32::consts::PI)))
    })
}

impl MainView {
    pub(super) fn sidebar(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let hover = p.hover;
        let mut rows = vec![];
        for (i, f) in self.s.folders.iter().enumerate() {
            rows.push(self.folder_row(f, Some(i), cx));
        }
        let shared = self
            .s
            .config
            .shared_mailbox
            .then(|| self.folder_row(&Folder { name: SHARED.into(), label: "Shared Mailbox".into(), kind: "shared".into(), unread: 0 }, None, cx));
        let note = (!self.s.note.is_empty()).then(|| para(self.s.note.clone(), 11., p.muted).py(px(4.)).px(px(8.)));
        let fg = contrast_text(p.accent);
        let (ahover, apressed) = (accent_hover(p), accent_pressed(p));
        let col = div()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .p(px(10.))
            .gap(px(8.))
            .child(self.account_button(cx))
            .child(
                button_base("compose")
                    .w_full()
                    .py(px(9.))
                    .px(px(12.))
                    .gap(px(7.))
                    .rounded(px(9.))
                    .bg(hx(p.accent))
                    .hover(move |s| s.bg(hx(ahover)))
                    .active(move |s| s.bg(hx(apressed)))
                    .child(icon("pen", 14., fg))
                    .child(label("Compose", 12.5, 600., fg))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_popovers();
                        this.s.start_compose();
                        cx.notify();
                    })),
            )
            .child(div().pt(px(8.)).px(px(8.)).pb(px(2.)).child(section_label("Mailboxes", p)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(div().id("folder-list").size_full().child(div().w_full().flex().flex_col().gap(px(1.)).children(rows)).overflow_y_scrollbar()),
            )
            .children(shared)
            .children(note)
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
                        this.open_palette();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .id("settings")
                            .flex_1()
                            .min_w_0()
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
                            .child(label_trunc("Settings", 12., 400., p.muted).flex_1())
                            .child(label("Ctrl+T", 9.5, 400., p.muted))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_settings("appearance", cx);
                                cx.notify();
                            })),
                    )
                    .child(icon_button("logout", p, "logout", "Log out", 30.).on_click(cx.listener(|this, _, _, cx| {
                        this.close_popovers();
                        this.s.logout();
                        cx.notify();
                    }))),
            );
        div().w(px(width)).h_full().flex_none().overflow_hidden().child(col)
    }

    fn account_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let hover = p.hover;
        let open = self.s.account_open;
        let trail = if self.s.connecting {
            icon("refresh", 14., p.accent)
                .with_animation(
                    "account-spin",
                    Animation::new(Duration::from_millis(900)).repeat(),
                    |el, t| el.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU))),
                )
                .into_any_element()
        } else {
            super::sidebar::chevron(13., p.muted, open, format!("account-chev-{}-{open}", self.account_seq)).into_any_element()
        };
        div()
            .id("account-menu")
            .relative()
            .w_full()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .py(px(8.))
            .px(px(9.))
            .rounded(px(10.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .cursor_pointer()
            .hover(move |s| s.bg(hx(hover)))
            .child(measure(&self.rects, "account-button"))
            .child(avatar(&self.s.display_name(), 30., p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(tracked("ACCOUNT", 9., 600., p.muted, 1.1))
                    .child(label_trunc(self.s.acct.email.clone(), 12.5, 500., p.text)),
            )
            .child(trail)
            .on_click(cx.listener(|this, _, _, cx| {
                if this.s.connecting {
                    return;
                }
                this.menu = None;
                this.s.filter_panel_open = false;
                this.s.account_open = !this.s.account_open;
                this.account_seq += 1;
                cx.notify();
            }))
    }

    /// The account switcher's menu: accounts, Add account, Manage accounts.
    pub(super) fn account_popover(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.s.account_open {
            return None;
        }
        let p = &self.pal;
        let anchor = self.rects.borrow().get("account-button").copied()?;
        let hover = p.hover;
        let active = self.s.config.active_index();
        let connecting = self.s.connecting;
        let mut rows = div().flex().flex_col().gap(px(2.));
        for (i, acc) in self.s.config.accounts.iter().enumerate() {
            let on = Some(i) == active;
            let trail = if connecting && on {
                Some(
                    icon("refresh", 14., p.accent)
                        .with_animation(
                            ElementId::NamedInteger("acct-spin".into(), i as u64),
                            Animation::new(Duration::from_millis(900)).repeat(),
                            |el, t| el.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU))),
                        )
                        .into_any_element(),
                )
            } else if on {
                Some(icon("check", 13., p.accent).into_any_element())
            } else {
                None
            };
            rows = rows.child(
                div()
                    .id(ElementId::NamedInteger("acct".into(), i as u64))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .py(px(7.))
                    .px(px(9.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(!connecting, |d| d.hover(move |s| s.bg(hx(hover))))
                    .child(avatar(&acc.name, 24., p))
                    .child(label_trunc(acc.email.clone(), 12.5, 400., p.text).flex_1())
                    .children(trail)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.s.connecting {
                            return;
                        }
                        if Some(i) != this.s.config.active_index() || !this.s.connected {
                            // Keep the switcher open so the spinner shows.
                            this.s.account_open = true;
                            this.s.switch_account(i);
                        } else {
                            this.s.account_open = false;
                        }
                        cx.notify();
                    })),
            );
        }
        let body = rows
            .child(
                div()
                    .id("add-account")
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
                    .child(icon("plus", 14., p.accent))
                    .child(label("Add account", 12.5, 400., p.accent))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.s.account_open = false;
                        this.s.start_add_account();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("manage-accounts")
                    .w_full()
                    .h(px(34.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.))
                    .px(px(9.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hx(hover)))
                    .child(icon("user", 13., p.muted))
                    .child(label("Manage accounts", 11., 400., p.muted).flex_1())
                    .child(icon("chevron-right", 11., p.muted))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.s.account_open = false;
                        this.open_settings("accounts", cx);
                        cx.notify();
                    })),
            );
        let panel = div()
            .id("account-popover")
            .absolute()
            .left(anchor.origin.x)
            // PopoverBase opens flush under its anchor.
            .top(anchor.bottom())
            .w(anchor.size.width)
            .p(px(4.))
            .bg(hx(p.field))
            .rounded(px(10.))
            .border_1()
            .border_color(hx(p.border))
            .shadow(vec![BoxShadow {
                color: hx(Color::rgb(0, 0, 0).alpha(0.28)),
                offset: point(px(0.), px(12.)),
                blur_radius: px(30.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .child(body)
            .with_animation(
                ElementId::NamedInteger("account-pop".into(), self.account_seq as u64),
                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                |el, t| el.opacity(t).mt(px(-6. * (1. - t))),
            );
        let backdrop = div().id("account-backdrop").absolute().size_full().occlude().on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.s.account_open = false;
                cx.notify();
            }),
        );
        Some(layer(window, 1, div().size_full().child(backdrop).child(panel)))
    }

    /// One mailbox row; `pos` is its place for drag-to-reorder (None for the
    /// shared mailbox, which cannot move).
    fn folder_row(&self, f: &Folder, pos: Option<usize>, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let chosen = f.name == self.s.sidebar_sel;
        let hover = p.hover;
        let drop = self.folder_drop.as_ref().filter(|(n, _)| *n == f.name).map(|(_, after)| *after);
        let name = f.name.clone();
        let row = div()
            .id(eid("folder", &f.name))
            .relative()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .py(px(7.))
            .px(px(9.))
            .rounded(px(8.))
            .cursor_pointer()
            .when(chosen, |d| d.bg(hx(p.field)))
            .when(!chosen, |d| d.hover(move |s| s.bg(hx(hover))))
            .child(icon(folder_icon(&f.kind), 15., if chosen { p.text } else { p.muted }))
            .child(label_trunc(f.label.clone(), 13., if chosen { 600. } else { 500. }, p.text).flex_1())
            .when(f.unread > 0, |d| d.child(label(f.unread.to_string(), 11., 600., p.accent)))
            .when_some(drop, |d, after| {
                let line = div().absolute().left(px(4.)).right(px(4.)).h(px(2.)).rounded(px(1.)).bg(hx(p.accent));
                d.child(if after { line.bottom(px(-1.)) } else { line.top(px(-1.)) })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.close_popovers();
                this.s.select_folder(&name);
                cx.notify();
            }));
        let Some(pos) = pos else { return row.into_any_element() };
        let (n1, n2, n3) = (f.name.clone(), f.name.clone(), f.name.clone());
        let (gp, glabel, gkind) = (p.clone(), f.label.clone(), f.kind.clone());
        row.on_drag(FolderDrag(n1), move |_, _, _, cx| {
            let (gp, glabel, gkind) = (gp.clone(), glabel.clone(), gkind.clone());
            cx.new(|_| {
                Ghost(Rc::new(move || {
                    div()
                        .w(px(220.))
                        .h(px(32.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .px(px(9.))
                        .gap(px(10.))
                        .rounded(px(8.))
                        .bg(hx(gp.field))
                        .border_1()
                        .border_color(hx(gp.border))
                        .opacity(0.92)
                        .child(icon(folder_icon(&gkind), 15., gp.muted))
                        .child(label_trunc(glabel.clone(), 13., 500., gp.text))
                        .into_any_element()
                }))
            })
        })
        .on_drag_move::<FolderDrag>(cx.listener(move |this, ev: &DragMoveEvent<FolderDrag>, _, cx| {
            let inside = ev.bounds.contains(&ev.event.position);
            let other = ev.drag(cx).0 != n2;
            let next = if inside && other {
                let after = ev.event.position.y >= ev.bounds.origin.y + ev.bounds.size.height / 2.;
                Some((n2.clone(), after))
            } else if this.folder_drop.as_ref().is_some_and(|(n, _)| *n == n2) {
                None
            } else {
                return;
            };
            if this.folder_drop != next {
                this.folder_drop = next;
                cx.notify();
            }
        }))
        .on_drop::<FolderDrag>(cx.listener(move |this, d: &FolderDrag, _, cx| {
            let after = this.folder_drop.take().filter(|(n, _)| *n == n3).is_some_and(|(_, a)| a);
            if d.0 != n3 {
                this.s.reorder_folder(&d.0, if after { pos + 1 } else { pos });
            }
            cx.notify();
        }))
        .into_any_element()
    }
}
