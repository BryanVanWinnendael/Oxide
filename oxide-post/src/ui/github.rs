//! GitHub sync on screen: the settings page, the sidebar's status row and
//! the timer that starts automatic syncs.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;

use super::kit::*;
use super::menu::field_menu;
use super::{MainView, settings::SettingsView};
use crate::connection::{self, Session, Settle, Status, Step};
use crate::core::github::{self, DEFAULT_REPO, DeviceCode, Error, NEW_TOKEN_URL, Poll};
use crate::theme::{Color, Palette};

const TICK: Duration = Duration::from_secs(2);
/// Rows the repository list shows at once; the filter finds the others.
const ROWS: usize = 100;

/// The connect page's fields. They belong to the settings window.
#[derive(Clone)]
pub struct Fields {
    token: Entity<InputState>,
    filter: Entity<InputState>,
    name: Entity<InputState>,
}

impl Fields {
    pub fn new(main: &Entity<MainView>, window: &mut Window, cx: &mut Context<SettingsView>) -> (Fields, Vec<Subscription>) {
        let fields = Fields {
            token: cx.new(|cx| InputState::new(window, cx).placeholder("Paste your token").masked(true)),
            filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter repositories")),
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Repository name").default_value(DEFAULT_REPO)),
        };
        type Enter = fn(&mut MainView, &mut Window, &mut Context<MainView>);
        let on: [(&Entity<InputState>, Option<Enter>); 3] = [
            (&fields.token, Some(MainView::use_token)),
            (&fields.filter, None),
            (&fields.name, Some(|m, _, cx| m.create_repo(cx))),
        ];
        let subs = on
            .map(|(f, enter)| {
                let main = main.clone();
                cx.subscribe_in(f, window, move |_, _, ev: &InputEvent, window, cx| {
                    main.update(cx, |m, cx| {
                        if let (InputEvent::PressEnter { .. }, Some(enter)) = (ev, enter) {
                            enter(m, window, cx);
                        }
                        cx.notify();
                    });
                })
            })
            .into();
        (fields, subs)
    }
}

impl MainView {
    /// Starts automatic syncs for as long as the main window is open.
    pub(super) fn start_sync_timer(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |this, cx| {
                    let before = this.s.sync_status();
                    if this.s.sync_due(Instant::now()) {
                        this.sync_now(cx);
                    }
                    if this.s.sync_status() != before {
                        cx.notify();
                    }
                });
                if next.is_err() {
                    return;
                }
                cx.background_executor().timer(TICK).await;
            }
        })
        .detach();
    }

    pub fn sync_now(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.s.begin_sync() else { return };
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let result = job.run();
            (job, result)
        });
        cx.spawn(async move |this, cx| {
            let (job, result) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.s.finish_sync(&job, result, Instant::now());
                cx.notify();
            });
        })
        .detach();
    }

    /// Signs in through the browser: shows a code, then waits for the user to
    /// enter it on GitHub.
    fn sign_in(&mut self, cx: &mut Context<Self>) {
        let attempt = self.s.begin_connect();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let bg = cx.background_executor().clone();
            let code = match bg.spawn(async { github::start_sign_in() }).await {
                Ok(c) => c,
                Err(e) => return Self::connect_failed(&this, attempt, e, cx),
            };
            let shown = code.clone();
            let _ = this.update(cx, |this, cx| {
                this.s.show_code(attempt, shown);
                cx.notify();
            });
            let mut wait = code.interval;
            let token = loop {
                bg.timer(wait).await;
                if !this.update(cx, |this, _| this.s.is_connecting(attempt)).unwrap_or(false) {
                    return;
                }
                let code = code.clone();
                match bg.spawn(async move { github::poll_sign_in(&code) }).await {
                    Ok(Poll::Token(t)) => break t,
                    Ok(Poll::Wait(d)) => wait = d,
                    Err(e) => return Self::connect_failed(&this, attempt, e, cx),
                }
            };
            Self::load_session(this, attempt, token, cx).await;
        })
        .detach();
    }

    fn connect_failed(this: &WeakEntity<Self>, attempt: u64, e: Error, cx: &mut AsyncApp) {
        let _ = this.update(cx, |this, cx| {
            this.s.fail_connect(attempt, e);
            cx.notify();
        });
    }

    async fn load_session(this: WeakEntity<Self>, attempt: u64, token: String, cx: &mut AsyncApp) {
        let result = cx.background_executor().spawn(async move { connection::open_session(token) }).await;
        let _ = this.update(cx, |this, cx| {
            if this.s.finish_sign_in(attempt, result) {
                this.sync_now(cx);
            }
            cx.notify();
        });
    }

    fn use_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.github_fields.clone() else { return };
        let token = f.token.read(cx).value().trim().to_string();
        if token.is_empty() {
            self.s.github.connect_error = "Paste a GitHub token first.".into();
            cx.notify();
            return;
        }
        f.token.update(cx, |st, cx| st.set_value("", window, cx));
        self.load_repos(token, cx);
    }

    fn load_repos(&mut self, token: String, cx: &mut Context<Self>) {
        let attempt = self.s.begin_connect();
        cx.notify();
        cx.spawn(async move |this, cx| Self::load_session(this, attempt, token, cx).await).detach();
    }

    /// Lists the repositories again to choose another one.
    fn change_repo(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = self.s.github.link.as_ref().and_then(|l| l.token()) {
            self.load_repos(token, cx);
        }
    }

    fn create_repo(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.github_fields else { return };
        let name = f.name.read(cx).value().trim().to_string();
        if !github::valid_repo_name(&name) {
            self.s.github.connect_error = "Use letters, digits, dots, dashes and underscores for the repository name.".into();
            cx.notify();
            return;
        }
        let Some((attempt, session)) = self.s.begin_create() else { return };
        cx.notify();
        let task = cx.background_executor().spawn(async move { connection::create_repo(&session, &name) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.s.finish_create(attempt, result) {
                    this.sync_now(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens Settings on the GitHub page.
    pub fn open_github(&mut self, cx: &mut Context<Self>) {
        self.open_settings("github", cx);
    }

    /// Icon, color and words for the current status.
    fn sync_words(&self, p: &Palette) -> (&'static str, Color, &'static str) {
        match self.s.sync_status() {
            Status::Off => ("github", p.muted, "Not connected"),
            Status::Working => ("refresh", p.muted, "Syncing\u{2026}"),
            Status::Saved => ("check", p.good, "Saved to GitHub"),
            Status::Pending => ("clock", p.muted, "Changes not on GitHub yet"),
            Status::Conflict => ("alert", p.warn, "Choose which workspaces to keep"),
            Status::Failed(_) => ("alert", p.bad, "Could not sync"),
        }
    }

    /// The sidebar row, shown once GitHub is connected.
    pub(super) fn sync_row(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.s.sync_status() == Status::Off {
            return None;
        }
        let p = &self.pal;
        let (ic, color, words) = self.sync_words(p);
        let hover = p.hover;
        Some(
            div()
                .id("sync-status")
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
                .child(icon(ic, 14., color))
                .child(label_trunc(words, 12., 400., p.muted).flex_1())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_github(cx);
                    cx.notify();
                })),
        )
    }

    pub(super) fn settings_github(&self, cx: &mut Context<Self>) -> Div {
        let error = self.s.github.connect_error.clone();
        let linked = self.s.github.link.is_some() && !self.s.needs_token();
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(match &self.s.github.step {
                Step::Start if linked => self.github_status(cx),
                Step::Start => self.github_start(cx),
                Step::Busy => self
                    .settings_section("Waiting for GitHub\u{2026}", "This takes a moment.")
                    .child(div().mt(px(12.)).flex().child(self.cancel_button(cx))),
                Step::Code(code) => self.github_code(code, cx),
                Step::Pick(session) => self.github_pick(session, cx),
            })
            .when(!error.is_empty(), |d| d.child(self.github_error(error)))
    }

    fn cancel_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        ghost_button("github-cancel", &self.pal, "Cancel", "").h(px(34.)).on_click(cx.listener(|this, _, _, cx| {
            this.s.cancel_connect();
            cx.notify();
        }))
    }

    fn github_field(&self, st: &Entity<InputState>, cx: &mut Context<Self>) -> Div {
        input_frame(&self.pal, 34.).child(
            Input::new(st)
                .context_menu(field_menu(cx.weak_entity(), st.clone()))
                .appearance(false)
                .w_full()
                .h_full()
                .px(px(0.))
                .text_size(px(12.)),
        )
    }

    fn github_start(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let again = self.s.needs_token();
        let (title, text) = if again {
            ("Sign in again", "GitHub no longer accepts the saved sign-in. It may have expired or been revoked. Your workspaces are safe on this device.")
        } else {
            ("Save your workspaces to GitHub", "Keep your requests, collections and environments in a repository you choose. Each save is a commit, and other devices with Oxide Post can use the same workspaces. Tokens, passwords and secret variables are left out.")
        };
        let row = || div().flex().flex_row().gap(px(9.));
        let page = div().flex().flex_col().gap(px(16.)).child(self.settings_section(title, text));
        if github::can_sign_in() && !self.s.github.token_form {
            return page.child(
                row()
                    .child(
                        accent_button("github-sign-in", p, "Sign in with GitHub", "github")
                            .on_click(cx.listener(|this, _, _, cx| this.sign_in(cx))),
                    )
                    .child(ghost_button("github-use-token", p, "Use a token instead", "").h(px(34.)).on_click(cx.listener(|this, _, _, cx| {
                        this.s.github.token_form = true;
                        this.s.github.connect_error.clear();
                        cx.notify();
                    })))
                    .when(again, |d| d.child(self.disconnect_button(cx))),
            );
        }
        page.children(self.github_fields.as_ref().map(|f| {
            div()
                .w_full()
                .max_w(px(460.))
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(label("Token", 10.5, 600., p.text))
                .child(self.github_field(&f.token, cx))
                .child(para(
                    "Create one on GitHub with the \u{201c}repo\u{201d} scope, then paste it here. Windows encrypts it for your account on this device.",
                    10.5,
                    p.muted,
                ))
        }))
        .child(
            row()
                .child(
                    accent_button("github-connect", p, "Continue", "arrow-right")
                        .on_click(cx.listener(|this, _, window, cx| this.use_token(window, cx))),
                )
                .child(
                    plain_button("github-token", p, "Create a token", "external")
                        .on_click(cx.listener(|_, _, _, cx| cx.open_url(NEW_TOKEN_URL))),
                )
                .when(github::can_sign_in(), |d| {
                    d.child(ghost_button("github-no-token", p, "Back", "").h(px(34.)).on_click(cx.listener(|this, _, _, cx| {
                        this.s.github.token_form = false;
                        this.s.github.connect_error.clear();
                        cx.notify();
                    })))
                })
                .when(again, |d| d.child(self.disconnect_button(cx))),
        )
    }

    fn github_code(&self, code: &DeviceCode, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let (user_code, page) = (code.user_code.clone(), code.page.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.settings_section(
                "Enter this code on GitHub",
                "GitHub asks for the code in your browser, then whether Oxide Post may use your repositories. This page continues by itself.",
            ))
            .child(
                div().flex().child(
                    label(code.user_code.clone(), 24., 650., p.text)
                        .font_family("Consolas")
                        .py(px(10.))
                        .px(px(18.))
                        .rounded(px(10.))
                        .bg(hx(p.field))
                        .border_1()
                        .border_color(hx(p.border)),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(9.))
                    .child(accent_button("github-code", p, "Copy code and open GitHub", "external").on_click(cx.listener(
                        move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(user_code.clone()));
                            cx.open_url(&page);
                        },
                    )))
                    .child(self.cancel_button(cx)),
            )
    }

    fn github_pick(&self, session: &Session, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let Some(f) = &self.github_fields else { return div() };
        let q = f.filter.read(cx).value().trim().to_lowercase();
        let found: Vec<_> = session.repos.iter().filter(|r| r.full_name.to_lowercase().contains(&q)).collect();
        let more = found.len().saturating_sub(ROWS);
        let hover = p.hover;
        let rows = found.iter().take(ROWS).map(|r| {
            let name = r.full_name.clone();
            let chosen = session.public.as_ref() == Some(&r.full_name);
            button_base(eid("github-repo", &r.full_name))
                .w_full()
                .h(px(34.))
                .px(px(10.))
                .gap(px(9.))
                .justify_start()
                .rounded(px(7.))
                .when(chosen, |d| d.bg(hx(p.accent.alpha(0.12))))
                .hover(move |s| s.bg(hx(hover)))
                .child(icon(if r.private { "lock" } else { "globe" }, 13., p.muted))
                .child(label_trunc(r.full_name.clone(), 12., 500., p.text).flex_1())
                .child(label(if r.private { "Private" } else { "Public" }, 10.5, 400., p.muted))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.s.pick_repo(&name) {
                        this.sync_now(cx);
                    }
                    cx.notify();
                }))
        });
        let empty = if session.repos.is_empty() {
            Some("There are no repositories you can write to yet. Create one below.")
        } else {
            found.is_empty().then_some("No repository matches the filter.")
        };
        let list = div()
            .w_full()
            .p(px(5.))
            .rounded(px(10.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .child(match empty {
                Some(text) => para(text, 11., p.muted).p(px(10.)).into_any_element(),
                None => div()
                    .id("github-repos")
                    .max_h(px(240.))
                    .child(div().flex().flex_col().gap(px(1.)).children(rows).when(more > 0, |d| {
                        d.child(label(format!("{more} more. Type to filter."), 10.5, 400., p.muted).p(px(10.)))
                    }))
                    .overflow_y_scrollbar()
                    .into_any_element(),
            });
        let consent = session.public.clone().map(|name| {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(9.))
                .child(icon("alert", 14., p.warn))
                .child(para(format!("{name} is public. Anyone on the internet could read your workspaces."), 11., p.text).flex_1().min_w_0())
                .child(plain_button("github-public", p, "Use it anyway", "").on_click(cx.listener(move |this, _, _, cx| {
                    if this.s.pick_repo(&name) {
                        this.sync_now(cx);
                    }
                    cx.notify();
                })))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.settings_section(
                "Choose a repository",
                &format!("Signed in as {}. Your workspaces are saved in it as one file, oxidepost.json; its other files are left alone, so Oxide Board can use the same repository.", session.login),
            ))
            .child(self.github_field(&f.filter, cx))
            .child(list)
            .children(consent)
            .child(self.settings_section("Or create a new one", "It is private: only you and people you invite can see it."))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(9.))
                    .child(div().w(px(260.)).child(self.github_field(&f.name, cx)))
                    .child(
                        accent_button("github-create", p, if session.creating { "Creating\u{2026}" } else { "Create" }, "plus")
                            .when(session.creating, |d| d.opacity(0.6))
                            .on_click(cx.listener(|this, _, _, cx| this.create_repo(cx))),
                    )
                    .child(self.cancel_button(cx)),
            )
    }

    fn github_error(&self, text: String) -> Div {
        let p = &self.pal;
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(icon("alert", 14., p.bad))
            .child(para(text, 11., p.text).flex_1().min_w_0())
    }

    fn disconnect_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        ghost_button("github-disconnect", &self.pal, "Disconnect", "").h(px(34.)).on_click(cx.listener(|this, _, _, cx| {
            this.s.disconnect();
            cx.notify();
        }))
    }

    fn github_status(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let Some(link) = &self.s.github.link else { return div() };
        let status = self.s.sync_status();
        let (ic, color, words) = self.sync_words(p);
        let url = link.url();
        let auto = link.auto;
        let head = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .p(px(12.))
            .gap(px(12.))
            .rounded(px(12.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .child(icon("github", 20., p.text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(label_trunc(link.repo.clone(), 12., 650., p.text))
                    .child(label_trunc(format!("Connected as {}", link.login), 10.5, 400., p.muted)),
            )
            .child(div().flex_none().flex().flex_row().items_center().gap(px(6.)).child(icon(ic, 13., color)).child(label(
                words,
                11.,
                550.,
                p.text,
            )));
        let toggle = button_base("github-auto")
            .justify_start()
            .gap(px(10.))
            .child(checkbox("github-auto-box", p, auto, ""))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(label("Sync automatically", 11.5, 600., p.text))
                    .child(label("A few seconds after a change, and every five minutes for changes from other devices.", 10.5, 400., p.muted)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.s.set_auto_sync(!auto);
                cx.notify();
            }));
        let working = status == Status::Working;
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(head)
            .when(status == Status::Conflict, |d| d.child(self.github_conflict(cx)))
            .when_some(if let Status::Failed(e) = &status { Some(e.clone()) } else { None }, |d, e| d.child(self.github_error(e)))
            .when(status != Status::Conflict, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(9.))
                        .child(
                            accent_button("github-sync", p, "Sync now", "refresh")
                                .when(working, |d| d.opacity(0.6))
                                .on_click(cx.listener(|this, _, _, cx| this.sync_now(cx))),
                        )
                        .child(
                            plain_button("github-open", p, "Open on GitHub", "external")
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                        )
                        .child(
                            plain_button("github-change", p, "Change repository", "folder")
                                .on_click(cx.listener(|this, _, _, cx| this.change_repo(cx))),
                        )
                        .child(self.disconnect_button(cx)),
                )
            })
            .child(toggle)
            .child(self.note_row(
                "info",
                "Workspaces and custom themes are saved. Tokens, passwords, secret variables, certificates and history stay on this device, so enter those again on another one. URLs, bodies and descriptions are saved as you wrote them. Disconnecting removes the sign-in from this device and leaves the repository and your workspaces as they are."
                    .into(),
                9.,
                11.,
            ))
    }

    fn github_conflict(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let settle = |choice: Settle| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.s.settle(choice);
                this.sync_now(cx);
                cx.notify();
            })
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.settings_section(
                "The workspaces on GitHub are different",
                "This device and GitHub each have changes the other does not. Nothing is replaced until you choose. Keeping both adds this device's version of each changed workspace beside the one from GitHub.",
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(9.))
                    .child(accent_button("settle-both", p, "Keep both", "copy").on_click(settle(Settle::Both)))
                    .child(plain_button("settle-device", p, "Use this device's", "upload").on_click(settle(Settle::ThisDevice)))
                    .child(plain_button("settle-github", p, "Use GitHub's", "download").on_click(settle(Settle::GitHub)))
                    .child(self.disconnect_button(cx)),
            )
    }
}
