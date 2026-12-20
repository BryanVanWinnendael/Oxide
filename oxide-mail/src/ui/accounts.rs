//! The setup form and the account manager (app.go setupView 441-558,
//! applyPreset 559-571; accounts.go settingsAccounts 50-168).
//!
//! The state does the work (`form`, `setup_err`, `busy`, apply_preset,
//! connect, switch_account, start_add_account, logout_account,
//! delete_account); this file draws it and keeps the form's inputs and
//! `s.form` in step.

use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Input, InputEvent, InputState};

use super::MainView;
use super::kit::*;
use super::menu::field_menu;
use crate::core::Account;
use crate::mail::PROVIDERS;
use crate::state::{account_name, account_server};
use crate::theme::{self, Color, Palette, contrast_text};

/// Which `Account` string a setup input edits.
#[derive(Clone, Copy)]
enum FormField {
    Name,
    Email,
    Password,
    ImapHost,
    ImapPort,
    SmtpHost,
    SmtpPort,
}

impl FormField {
    fn get(self, a: &mut Account) -> &mut String {
        match self {
            FormField::Name => &mut a.name,
            FormField::Email => &mut a.email,
            FormField::Password => &mut a.password,
            FormField::ImapHost => &mut a.imap_host,
            FormField::ImapPort => &mut a.imap_port,
            FormField::SmtpHost => &mut a.smtp_host,
            FormField::SmtpPort => &mut a.smtp_port,
        }
    }
}

/// The setup form's inputs, each mirroring a field of `s.form`.
pub struct SetupUi {
    fields: Vec<(FormField, Entity<InputState>)>,
    _subs: Vec<Subscription>,
}

impl SetupUi {
    pub fn new(window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let specs = [
            (FormField::Name, "Alex Doe", false),
            (FormField::Email, "you@example.com", false),
            (FormField::Password, "App password", true),
            (FormField::ImapHost, "imap.example.com", false),
            (FormField::ImapPort, "993", false),
            (FormField::SmtpHost, "smtp.example.com", false),
            (FormField::SmtpPort, "587", false),
        ];
        let mut fields = vec![];
        let mut subs = vec![];
        for (f, ph, masked) in specs {
            let st = cx.new(|cx| InputState::new(window, cx).placeholder(ph).masked(masked));
            subs.push(cx.subscribe_in(&st, window, move |this, st, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    *f.get(&mut this.s.form) = st.read(cx).value().to_string();
                    cx.notify();
                }
            }));
            fields.push((f, st));
        }
        SetupUi { fields, _subs: subs }
    }

    fn input(&self, f: FormField) -> Entity<InputState> {
        let i = self.fields.iter().position(|(k, _)| std::mem::discriminant(k) == std::mem::discriminant(&f)).unwrap_or(0);
        self.fields[i].1.clone()
    }
}


/// sectionLabel: small uppercase muted caption.
fn caption(text: &str, p: &Palette) -> Div {
    tracked(&text.to_uppercase(), 10., 600., p.muted, 1.2)
}

/// MyGo's iconButton of the setup header: padding 6, radius 7, a 15px icon.
fn header_button(id: &'static str, p: &Palette, name: &str, tip: &str) -> Stateful<Div> {
    let hover = p.hover;
    button_base(id)
        .p(px(6.))
        .rounded(px(7.))
        .hover(move |s| s.bg(hx(hover)))
        .tooltip(tooltip(p, tip.to_string()))
        .child(icon(name, 15., p.muted))
}

impl MainView {
    /// Mirrors `s.form` into the inputs when the state replaces it (a
    /// preset, connect trimming the values, logout filling the address).
    pub(super) fn sync_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (f, st) in &self.setup.fields {
            let want = f.get(&mut self.s.form).clone();
            if st.read(cx).value().as_ref() != want.as_str() {
                let st = st.clone();
                cx.defer_in(window, move |_, window, cx| st.update(cx, |st, cx| st.set_value(want, window, cx)));
            }
        }
    }

    fn form_input(&self, f: FormField, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let st = self.setup.input(f);
        input_frame(p, 34.)
            .relative()
            .child(
                Input::new(&st)
                    .context_menu(field_menu(cx.weak_entity(), st.clone()))
                    .appearance(false)
                    .w_full()
                    .h_full()
                    .px(px(0.))
                    .text_size(px(13.)),
            )
            .child(focus_ring(st.read(cx).focus_handle(cx), p.accent, 8.))
    }

    /// formField: a muted label over its input.
    fn form_field(&self, name: &str, f: FormField, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(label(name.to_string(), 12., 500., self.pal.muted))
            .child(self.form_input(f, cx))
    }

    /// setupView: the sign-in card shown while no account is signed in.
    pub(super) fn render_setup(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let white = Color::hex("#ffffff");

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(13.))
            .child(
                div()
                    .size(px(44.))
                    .flex_none()
                    .rounded(px(12.))
                    .bg(hx(p.accent))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("mail", 21., white)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(label("Oxide Mail", 20., 700., p.text))
                    .child(label("Connect your mailbox to get started", 12.5, 400., p.muted)),
            )
            .child(div().flex_1())
            .child(header_button("setup-settings", &p, "settings", "Settings").on_click(cx.listener(|this, _, _, cx| {
                this.open_settings("", cx);
                cx.notify();
            })))
            .child(
                header_button("setup-theme", &p, if p.dark { "moon" } else { "sun" }, "Toggle light and dark").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.s.toggle_light_dark();
                        cx.notify();
                    },
                )),
            );

        let account_form = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(caption("Your account", &p))
            .child(self.form_field("Name", FormField::Name, cx))
            .child(self.form_field("Email address", FormField::Email, cx))
            .child(self.form_field("Password", FormField::Password, cx))
            .child(para("Gmail, iCloud and Yahoo need an app password from your account's security settings.", 11., p.muted));

        let server_row = |this: &Self, host: FormField, port: FormField, cx: &mut Context<Self>| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(10.))
                .child(this.form_field("Server", host, cx).flex_1().min_w_0())
                .child(this.form_field("Port", port, cx).w(px(84.)).flex_none())
        };
        let server_form = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(caption("Incoming mail (IMAP)", &p))
            .child(server_row(self, FormField::ImapHost, FormField::ImapPort, cx))
            .child(caption("Outgoing mail (SMTP)", &p))
            .child(server_row(self, FormField::SmtpHost, FormField::SmtpPort, cx));

        let mut presets = div().flex().flex_row().flex_wrap().items_center().gap(px(8.)).child(caption("Quick setup", &p));
        for pr in PROVIDERS {
            let hover = p.hover;
            presets = presets.child(
                button_base(eid("preset", pr.name))
                    .py(px(5.))
                    .px(px(12.))
                    .rounded(px(999.))
                    .bg(hx(p.field))
                    .border_1()
                    .border_color(hx(p.border))
                    .hover(move |s| s.bg(hx(hover)))
                    .child(label(pr.name, 12., 400., p.text))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.s.apply_preset(pr);
                        cx.notify();
                    })),
            );
        }

        let error = (!self.s.setup_err.is_empty()).then(|| {
            div().w_full().py(px(10.)).px(px(14.)).rounded(px(9.)).bg(hx(p.bad.alpha(0.1))).child(para(self.s.setup_err.clone(), 12., p.bad))
        });

        let busy = self.s.busy;
        let hover = p.hover;
        let quit = button_base("setup-quit")
            .py(px(7.))
            .px(px(14.))
            .rounded(px(8.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .hover(move |s| s.bg(hx(hover)))
            .child(label("Quit", 13., 400., p.text))
            .on_click(cx.listener(|this, _, _, cx| {
                this.s.save();
                cx.quit();
            }));
        let (ahover, apressed) = (accent_hover(&p), accent_pressed(&p));
        let fg = contrast_text(p.accent);
        let connect = button_base("setup-connect")
            .py(px(8.))
            .px(px(22.))
            .rounded(px(8.))
            .bg(hx(p.accent))
            .child(label("Connect", 13., 400., fg))
            .when(busy, |d| d.opacity(0.5).cursor_default())
            .when(!busy, |d| {
                d.hover(move |s| s.bg(hx(ahover))).active(move |s| s.bg(hx(apressed))).on_click(cx.listener(|this, _, _, cx| {
                    if !this.s.busy {
                        this.s.connect();
                    }
                    cx.notify();
                }))
            });
        let footer = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .child(if busy {
                label("Connecting to your mail server…", 12., 400., p.muted)
            } else {
                label("Settings are saved locally. Your password is not.", 11., 400., p.muted)
            })
            .child(div().flex_1())
            .child(quit)
            .child(connect);

        let card = div()
            .w(px(900.))
            .max_w(relative(0.96))
            .flex_none()
            .p(px(26.))
            .flex()
            .flex_col()
            .gap(px(18.))
            .bg(hx(theme::pane_color(&p)))
            .border_1()
            .border_color(hx(p.border))
            .rounded(px(16.))
            .shadow(vec![BoxShadow {
                color: hx(Color::rgb(0, 0, 0).alpha(0.35)),
                offset: point(px(0.), px(20.)),
                blur_radius: px(50.),
                spread_radius: px(-24.),
                inset: false,
            }])
            .child(header)
            .child(hdivider(&p))
            .child(div().flex().flex_row().items_start().gap(px(32.)).child(account_form).child(server_form))
            .child(presets)
            .children(error)
            .child(footer);

        div()
            .id("setup-scroll")
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_y_scroll()
            .child(div().min_h_full().w_full().p(px(24.)).flex().flex_col().items_center().justify_center().child(card))
            .into_any_element()
    }

    /// Closes the settings window, as the manager's Open and Add do.
    fn close_settings_window(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.material_open = false;
        self.settings_resizing = false;
        if let Some(h) = self.settings.take() {
            cx.defer(move |cx| {
                let _ = h.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    /// settingsAccounts: a card per saved account, then Add account.
    pub(super) fn render_settings_accounts(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let active_i = self.s.config.active_index();
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(para("Each account keeps its own signature, theme, mailboxes and cached mail.", 10.8, p.muted));

        for (i, acc) in self.s.config.accounts.iter().enumerate() {
            let active = Some(i) == active_i;
            let name = account_name(acc);
            let email = acc.email.clone();
            let letter = name.trim().chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
            let title = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .min_w_0()
                .child(label_trunc(name.clone(), 13., 650., p.text))
                .when(active, |d| {
                    d.child(
                        label("active", 9., 650., contrast_text(p.good)).flex_none().py(px(2.)).px(px(7.)).rounded(px(99.)).bg(hx(p.good)),
                    )
                });
            let mut row = div()
                .w_full()
                .h(px(74.))
                .px(px(16.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .size(px(38.))
                        .flex_none()
                        .rounded(px(10.))
                        .bg(hx(p.accent.alpha(0.14)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(label(letter, 15., 750., p.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(title)
                        .child(label_trunc(format!("{} \u{b7} {}", acc.email, account_server(acc)), 9.8, 400., p.muted)),
                );
            if !active {
                row = row.child(plain_button(eid("account-open", &email), &p, "Open", "").on_click(cx.listener(move |this, _, _, cx| {
                    this.close_settings_window(cx);
                    this.s.switch_account(i);
                    cx.notify();
                })));
            }
            let (e1, n1) = (email.clone(), name.clone());
            row = row.child(icon_button(eid("account-logout", &email), &p, "logout", "Log out", 30.).on_click(cx.listener(
                move |this, _, _, cx| {
                    let email = e1.clone();
                    this.s.open_confirm_action(
                        &format!("Log out of {n1}?"),
                        &format!("\u{201c}{email}\u{201d} will be signed out and its cached mail removed. The account stays in this list."),
                        "Log out",
                        "logout",
                        move |s| s.logout_account(&email),
                    );
                    cx.notify();
                },
            )));
            let (e2, n2) = (email.clone(), name.clone());
            row = row.child(icon_button(eid("account-delete", &email), &p, "trash", "Delete account", 30.).on_click(cx.listener(
                move |this, _, _, cx| {
                    let email = e2.clone();
                    this.s.open_confirm_action(
                        "Delete account?",
                        &format!("\u{201c}{n2}\u{201d} and its saved mail will be removed from this device."),
                        "Delete",
                        "trash",
                        move |s| s.delete_account(&email),
                    );
                    cx.notify();
                },
            )));
            list = list.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .bg(hx(p.panel))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(hx(if active { p.accent.alpha(0.28) } else { p.border }))
                    .child(row)
                    .with_animation(
                        eid("account-in", &email),
                        Animation::new(Duration::from_millis(160)).with_easing(ease_out),
                        |el, t| el.opacity(t),
                    ),
            );
        }

        let hover = p.hover;
        list = list.child(
            button_base("account-new")
                .w_full()
                .h(px(66.))
                .px(px(16.))
                .gap(px(12.))
                .rounded(px(14.))
                .bg(hx(p.panel))
                .border_1()
                .border_color(hx(p.border))
                .hover(move |s| s.bg(hx(hover)))
                .child(
                    div()
                        .size(px(30.))
                        .flex_none()
                        .rounded(px(9.))
                        .bg(hx(p.accent.alpha(0.14)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("plus", 14., p.accent)),
                )
                .child(label("Add account", 12.5, 600., p.text))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_settings_window(cx);
                    this.s.start_add_account();
                    cx.notify();
                })),
        );
        list.into_any_element()
    }
}
