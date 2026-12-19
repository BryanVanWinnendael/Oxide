//! The dialogs (ui_modals.go) and the command palette.
//!
//! `State::modal` says which dialog is open; `modal_layer` is drawn by
//! whichever window is on top (`MainView::top_window`), so it runs inside
//! the main window or the settings window. The dialogs share three inputs
//! bound to `input1..3` and the palette's search bound to `search`.

use std::path::Path;
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;

use super::MainView;
use super::kit::*;
use super::menu::{MenuItem, action};
use super::pages::{MONO, field_input};
use crate::core::AUTH_OPTIONS;
use crate::state::{Command, Modal, pretty_date, quote};
use crate::theme::Palette;

/// The dialogs' own view state, owned by `MainView::md`.
pub struct ModalsUi {
    in1: Entity<InputState>,
    in2: Entity<InputState>,
    in3: Entity<InputState>,
    search: Entity<InputState>,
    seen: Modal,
    seen_target: String,
    seen_theme_mode: bool,
    seen_auth: String,
    /// Bumped whenever a dialog opens, so its entrance plays.
    seq: usize,
    pub _subs: Vec<Subscription>,
}

impl ModalsUi {
    pub fn new(window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let mut new = |ph: &str| {
            let ph = ph.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(ph))
        };
        let (in1, in2, in3, search) = (new("Give it a name"), new(""), new(""), new("Type a command\u{2026}"));
        let mut subs = vec![];
        let mut bind = |e: &Entity<InputState>, set: fn(&mut MainView, String)| {
            subs.push(cx.subscribe_in(e, window, move |this, st, ev: &InputEvent, window, cx| {
                match ev {
                    InputEvent::Change => {
                        let v = st.read(cx).value().to_string();
                        set(this, v);
                    }
                    InputEvent::PressEnter { .. } => this.submit_dialog(window, cx),
                    _ => return,
                }
                cx.notify();
            }));
        };
        bind(&in1, |t, v| t.s.input1 = v);
        bind(&in2, |t, v| t.s.input2 = v);
        bind(&in3, |t, v| t.s.input3 = v);
        bind(&search, |t, v| t.s.search = v);
        ModalsUi {
            in1,
            in2,
            in3,
            search,
            seen: Modal::None,
            seen_target: String::new(),
            seen_theme_mode: false,
            seen_auth: String::new(),
            seq: 0,
            _subs: subs,
        }
    }
}

fn field(name: impl Into<SharedString>, p: &Palette, body: impl IntoElement) -> Div {
    div().w_full().flex().flex_col().gap(px(5.)).child(label(name, 10.5, 600., p.muted)).child(body)
}

fn button_row() -> Div {
    div().w_full().flex().flex_row().items_center().gap(px(8.))
}

/// A muted note box with an icon (the collection auth hint).
fn hint_box(p: &Palette, ic: &str, text: String) -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .py(px(10.))
        .px(px(11.))
        .gap(px(8.))
        .rounded(px(9.))
        .bg(hx(p.field))
        .border_1()
        .border_color(hx(p.border))
        .child(icon(ic, 14., p.muted))
        .child(para(text, 10.5, p.muted).flex_1())
}

fn put(st: &Entity<InputState>, v: &str, window: &mut Window, cx: &mut Context<MainView>) {
    if st.read(cx).value().as_ref() == v {
        return;
    }
    let (st, v) = (st.clone(), v.to_string());
    cx.defer_in(window, move |_, window, cx| st.update(cx, |st, cx| st.set_value(v, window, cx)));
}

impl MainView {
    /// Runs every frame of the main window before it is built: notice a
    /// dialog opening and fill and focus its inputs here. When another
    /// window is on top, `modal_layer` does it there instead, so the focus
    /// lands in the window that shows the dialog.
    pub fn sync_modals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.top_window() == 1 {
            self.md_sync(window, cx);
        }
    }

    fn md_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let modal = self.s.modal;
        let main_window = self.top_window() == 1;
        let changed = modal != self.md.seen || self.s.modal_target != self.md.seen_target || self.s.search_theme_mode != self.md.seen_theme_mode;
        if changed {
            if modal != self.md.seen && modal != Modal::None {
                self.md.seq += 1;
            }
            self.md.seen = modal;
            self.md.seen_target = self.s.modal_target.clone();
            self.md.seen_theme_mode = self.s.search_theme_mode;
            self.md.seen_auth = self.s.shown_collection_auth();
            let rename = match modal {
                Modal::RenameWorkspace => "Workspace name",
                Modal::RenameRequest => "Request name",
                Modal::RenameCollection if self.s.modal_heading() == "Rename folder" => "Folder name",
                Modal::RenameCollection => "Collection name",
                _ => "Give it a name",
            };
            let (ph1, ph2, ph3, mask1, mask3) = match modal {
                Modal::CollectionAuth => ("{{token}}", "name@example.com", "Password", false, true),
                Modal::CertImport => ("Password used to protect the file", "api.example.com", "Optional name", true, false),
                Modal::CertTest => ("Enter the PFX password", "", "", true, false),
                _ => (rename, "", "", false, false),
            };
            let first = self.md_first_field();
            let (in1, in2, in3) = (self.md.in1.clone(), self.md.in2.clone(), self.md.in3.clone());
            cx.defer_in(window, move |this, window, cx| {
                in1.update(cx, |st, cx| {
                    st.set_placeholder(ph1, window, cx);
                    st.set_masked(mask1, window, cx);
                });
                in2.update(cx, |st, cx| st.set_placeholder(ph2, window, cx));
                in3.update(cx, |st, cx| {
                    st.set_placeholder(ph3, window, cx);
                    st.set_masked(mask3, window, cx);
                });
                match first {
                    Some(st) => st.update(cx, |st, cx| st.focus(window, cx)),
                    None if main_window => this.focus_root(window, cx),
                    None => {}
                }
                cx.notify();
            });
        } else if modal == Modal::CollectionAuth && self.s.shown_collection_auth() != self.md.seen_auth {
            // The type changed: its first field takes the focus.
            self.md.seen_auth = self.s.shown_collection_auth();
            if let Some(st) = self.md_first_field() {
                cx.defer_in(window, move |_, window, cx| st.update(cx, |st, cx| st.focus(window, cx)));
            }
        }
        if modal == Modal::None {
            return;
        }
        let (a, b, c, q) = (self.s.input1.clone(), self.s.input2.clone(), self.s.input3.clone(), self.s.search.clone());
        let (in1, in2, in3, search) = (self.md.in1.clone(), self.md.in2.clone(), self.md.in3.clone(), self.md.search.clone());
        put(&in1, &a, window, cx);
        put(&in2, &b, window, cx);
        put(&in3, &c, window, cx);
        put(&search, &q, window, cx);
    }

    /// The input the open dialog focuses first.
    fn md_first_field(&self) -> Option<Entity<InputState>> {
        match self.s.modal {
            Modal::None | Modal::Confirm => None,
            Modal::Palette => Some(self.md.search.clone()),
            Modal::CollectionAuth => match self.s.shown_collection_auth().as_str() {
                "bearer" => Some(self.md.in1.clone()),
                "basic" => Some(self.md.in2.clone()),
                _ => None,
            },
            _ => Some(self.md.in1.clone()),
        }
    }

    /// Enter in a dialog field: submits it, or runs the palette's first row.
    fn submit_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        match self.s.modal {
            Modal::None | Modal::Confirm => {}
            Modal::Palette => {
                if let Some(it) = self.s.palette_items().into_iter().next() {
                    self.run_command(it.cmd, cx);
                }
            }
            _ => self.s.submit_modal(),
        }
    }

    fn input(&self, st: &Entity<InputState>, cx: &mut Context<Self>) -> Div {
        field_input(&self.pal, st, 34., 12., cx.weak_entity(), cx)
    }

    fn dialog_buttons(&self, ok: &str, ok_icon: &str, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        button_row()
            .child(div().flex_1())
            .child(plain_button("dialog-cancel", p, "Cancel", "").on_click(cx.listener(|this, _, _, cx| {
                this.close_modal();
                cx.notify();
            })))
            .child(accent_button("dialog-ok", p, ok, ok_icon).on_click(cx.listener(|this, _, _, cx| {
                this.s.submit_modal();
                cx.notify();
            })))
    }

    fn name_dialog(&self, input_label: &str, ok: &str, ok_icon: &str, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(field(input_label.to_string(), &self.pal, self.input(&self.md.in1, cx)))
            .child(self.dialog_buttons(ok, ok_icon, cx))
    }

    fn collection_auth_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = &self.pal;
        let w = self.s.ws()?;
        let col = w.collection(&self.s.modal_target)?;
        let top = col.parent_id.is_empty();
        let kind = if top { "collection" } else { "folder" };
        let current = self.s.shown_collection_auth();
        let shown_label = AUTH_OPTIONS[crate::core::auth_option_index(&current)].1;

        let options: Vec<(&'static str, &'static str)> = AUTH_OPTIONS.iter().copied().filter(|(k, _)| !(top && *k == "inherit")).collect();
        let hover = p.hover;
        let select = div()
            .id("auth-select")
            .relative()
            .flex_1()
            .h(px(32.))
            .flex()
            .flex_row()
            .items_center()
            .px(px(10.))
            .gap(px(6.))
            .rounded(px(8.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .cursor_pointer()
            .hover(move |s| s.bg(hx(hover)))
            .child(measure(&self.rects, "auth-select"))
            .child(label_trunc(shown_label, 12., 400., p.text).flex_1())
            .child(icon("chevron-down", 12., p.muted))
            .on_click(cx.listener({
                let current = current.clone();
                move |this, ev: &ClickEvent, _, cx| {
                    let items: Vec<MenuItem> = options
                        .iter()
                        .map(|&(key, name)| MenuItem {
                            checked: key == current,
                            ..action(name, "", move |this, _, _| this.s.modal_auth = key.to_string())
                        })
                        .collect();
                    this.open_menu_below(items, "auth-select", ev.position());
                    cx.notify();
                }
            }));

        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(para(format!("Requests in this {kind} use this authorization unless they set their own. Subfolders pass it on."), 11., p.muted))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(label("Type", 10.5, 600., p.muted).w(px(54.)).flex_none())
                    .child(select),
            );
        body = match current.as_str() {
            "bearer" => body.child(field("Token", p, self.input(&self.md.in1, cx))),
            "basic" => body.child(field("Username", p, self.input(&self.md.in2, cx))).child(field("Password", p, self.input(&self.md.in3, cx))),
            "inherit" => {
                let parent = w.collection(&col.parent_id).map(|c| quote(&c.name)).unwrap_or_else(|| "the parent folder".into());
                body.child(hint_box(
                    p,
                    "shield",
                    format!("Requests follow the authorization of {parent}. If that folder inherits too, the nearest folder with a type wins."),
                ))
            }
            _ => body.child(hint_box(p, "shield", format!("Requests in this {kind} send no authorization header."))),
        };
        Some(body.child(self.dialog_buttons("Save", "check", cx)))
    }

    fn cert_import_dialog(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let path = self.s.pending_cert_path.clone();
        let file = Path::new(&path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ok = self.s.pending_cert_info.as_ref().filter(|_| self.s.cert_test_ok).map(|info| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(3.))
                .py(px(10.))
                .px(px(12.))
                .rounded(px(9.))
                .bg(hx(p.good.alpha(0.08)))
                .border_1()
                .border_color(hx(p.good.alpha(0.18)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .child(icon("check", 13., p.good))
                        .child(label("Password is correct", 11., 650., p.good)),
                )
                .child(para(info.subject.clone(), 9.5, p.muted).font_family(MONO))
                .child(para(format!("Expires {} \u{b7} {}", pretty_date(&info.not_after), info.issuer), 9.5, p.muted))
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .py(px(9.))
                    .px(px(11.))
                    .rounded(px(8.))
                    .bg(hx(p.field))
                    .child(icon("file", 14., p.muted))
                    .child(label_trunc(file, 10.5, 400., p.muted).font_family(MONO).flex_1()),
            )
            .child(field("PFX password", p, self.input(&self.md.in1, cx)))
            .child(field("Display name", p, self.input(&self.md.in3, cx)))
            .child(field("Request host (optional)", p, self.input(&self.md.in2, cx)))
            .child(para(
                "Requests to this host use the certificate automatically. Leave it blank to use it as the fallback when no host-specific certificate matches.",
                10.,
                p.muted,
            ))
            .children(ok)
            .child(
                button_row()
                    .child(plain_button("cert-test-password", p, "Test password", "key").on_click(cx.listener(|this, _, _, cx| {
                        this.s.test_pending_cert();
                        cx.notify();
                    })))
                    .child(div().flex_1())
                    .child(plain_button("dialog-cancel", p, "Cancel", "").on_click(cx.listener(|this, _, _, cx| {
                        this.close_modal();
                        cx.notify();
                    })))
                    .child(accent_button("cert-import", p, "Import", "download").on_click(cx.listener(|this, _, _, cx| {
                        this.s.import_pending_cert();
                        cx.notify();
                    }))),
            )
    }

    fn cert_test_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = &self.pal;
        let cert = self.s.data.certificates.iter().find(|c| c.id == self.s.modal_target)?;
        let ok = self.s.cert_test_ok;
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(9.))
                        .py(px(10.))
                        .px(px(12.))
                        .rounded(px(9.))
                        .bg(hx(p.field))
                        .child(icon("certificate", 15., p.accent))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(label_trunc(cert.name.clone(), 11.5, 620., p.text))
                                .child(label_trunc(cert.subject.clone(), 9.5, 400., p.muted).font_family(MONO)),
                        ),
                )
                .child(field("Password", p, self.input(&self.md.in1, cx)))
                .when(ok, |d| {
                    d.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(7.))
                            .py(px(9.))
                            .px(px(11.))
                            .rounded(px(8.))
                            .bg(hx(p.good.alpha(0.08)))
                            .child(icon("check", 13., p.good))
                            .child(label("The password opens this certificate.", 10.5, 400., p.good).flex_1()),
                    )
                })
                .child(
                    button_row()
                        .child(plain_button("cert-test", p, "Test", "key").on_click(cx.listener(|this, _, _, cx| {
                            this.s.test_cert();
                            cx.notify();
                        })))
                        .when(ok, |d| {
                            d.child(plain_button("cert-save-password", p, "Update saved password", "save").on_click(cx.listener(|this, _, _, cx| {
                                this.s.update_cert_password();
                                cx.notify();
                            })))
                        })
                        .child(div().flex_1())
                        .child(plain_button("dialog-close-button", p, "Close", "").on_click(cx.listener(|this, _, _, cx| {
                            this.close_modal();
                            cx.notify();
                        }))),
                ),
        )
    }

    fn confirm_dialog(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(para(self.s.modal_info.clone(), 11.2, p.muted))
            .child(
                button_row()
                    .child(div().flex_1())
                    .child(plain_button("confirm-cancel", p, "Cancel", "").on_click(cx.listener(|this, _, _, cx| {
                        this.close_modal();
                        cx.notify();
                    })))
                    .child(danger_button("confirm-ok", p, "Delete", "trash").on_click(cx.listener(|this, _, _, cx| {
                        this.s.run_confirm();
                        cx.notify();
                    }))),
            )
    }

    fn palette_dialog(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let field_bg = p.field;
        let shown = self.s.palette_items();
        let mut list = div().w_full().flex().flex_col().gap(px(2.));
        if shown.is_empty() {
            list = list.child(label("No commands match.", 11., 400., p.muted).p(px(10.)));
        }
        for (i, it) in shown.into_iter().enumerate() {
            let theme = match &it.cmd {
                Command::Theme(id) => Some(id.clone()),
                _ => None,
            };
            let cmd = it.cmd.clone();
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
                    .child(icon(it.icon, 15., p.muted))
                    .child(label_trunc(it.label, 11.5, 560., p.text).flex_1())
                    .child(label_trunc(it.hint, 9.5, 400., p.muted).max_w(px(240.)))
                    .when_some(theme, |d, id| {
                        d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered && this.s.theme_preview_last != id {
                                this.s.hover_theme(&id);
                                cx.notify();
                            }
                        }))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run_command(cmd.clone(), cx);
                    })),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(field_input(p, &self.md.search, 36., 12.5, cx.weak_entity(), cx))
            .child(div().id("palette-scroll").w_full().max_h(px(400.)).child(list).overflow_y_scrollbar())
    }

    /// The open dialog with its backdrop, or None.
    pub fn modal_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.md_sync(window, cx);
        let (width, body): (f32, Option<Div>) = match self.s.modal {
            Modal::None => return None,
            Modal::NewWorkspace => (420., Some(self.name_dialog("Workspace name", "Create workspace", "plus", cx))),
            Modal::Collection => (420., Some(self.name_dialog("Collection name", "Create collection", "plus", cx))),
            Modal::Folder => (420., Some(self.name_dialog("Folder name", "Create folder", "plus", cx))),
            Modal::Env => (420., Some(self.name_dialog("Environment name", "Create environment", "plus", cx))),
            Modal::RenameWorkspace => {
                let ok = self.s.data.workspaces.iter().any(|w| w.id == self.s.modal_target);
                (420., ok.then(|| self.name_dialog("Workspace name", "Save", "check", cx)))
            }
            Modal::RenameCollection => {
                let folder = self.s.ws().and_then(|w| w.collection(&self.s.modal_target)).map(|c| !c.parent_id.is_empty());
                let name = if folder == Some(true) { "Folder name" } else { "Collection name" };
                (420., folder.map(|_| self.name_dialog(name, "Save", "check", cx)))
            }
            Modal::RenameRequest => {
                let ok = self.s.request(&self.s.modal_target).is_some();
                (420., ok.then(|| self.name_dialog("Request name", "Save", "check", cx)))
            }
            Modal::CollectionAuth => (480., self.collection_auth_dialog(cx)),
            Modal::CertImport => (500., Some(self.cert_import_dialog(cx))),
            Modal::CertTest => (460., self.cert_test_dialog(cx)),
            Modal::Confirm => (430., Some(self.confirm_dialog(cx))),
            Modal::Palette => (560., Some(self.palette_dialog(cx))),
        };
        // Its subject is gone (deleted meanwhile): the dialog closes.
        let Some(body) = body else {
            self.s.close_modal();
            return None;
        };
        let p = &self.pal;
        let title = self.s.modal_heading();
        let error = (!self.s.modal_error.is_empty()).then(|| error_row(p, &self.s.modal_error));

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
                color: hx(p.shadow),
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
                    .child(icon_button("dialog-close", p, "x", "Close", 28.).on_click(cx.listener(|this, _, _, cx| {
                        this.close_modal();
                        cx.notify();
                    }))),
            )
            .children(error)
            .child(div().id("dialog-body").w_full().flex_shrink(1.).min_h_0().child(body).overflow_y_scrollbar());

        let seq = self.md.seq as u64;
        let root = div()
            .id("dialog-backdrop")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hx(p.overlay))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_modal();
                    cx.notify();
                }),
            )
            .child(panel.with_animation(
                ElementId::NamedInteger("dialog-in".into(), seq),
                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                |el, t| el.opacity(t).mt(px(-16. * (1. - t))),
            ))
            .with_animation(
                ElementId::NamedInteger("backdrop-in".into(), seq),
                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                |el, t| el.opacity(t),
            );
        Some(layer(window, 2, root).into_any_element())
    }
}
