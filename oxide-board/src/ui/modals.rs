//! The dialogs (ui_modals.go): name and rename dialogs, the lane limit, the
//! card editor, the confirm dialog and the command palette.

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Input, InputState, Textarea};
use gpui_component::scroll::ScrollableElement;

use super::MainView;
use super::color_picker::SetColor;
use super::kit::*;
use super::menu::{MenuItem, action, field_menu};
use crate::core::{self, Board, LABEL_COLORS, Link};
use crate::state::{Modal, Page, State, plural, short_date};
use crate::theme::{Palette, contrast_text, label_color, label_name, theme_presets};

type Run = Rc<dyn Fn(&mut MainView, &mut Window, &mut Context<MainView>)>;

/// One command palette row. Theme rows carry the theme id they preview.
#[derive(Clone)]
pub struct Command {
    label: String,
    hint: String,
    icon: &'static str,
    theme: String,
    run: Option<Run>,
}

fn cmd(label: &str, hint: &str, icon: &'static str, run: impl Fn(&mut MainView, &mut Window, &mut Context<MainView>) + 'static) -> Command {
    Command { label: label.into(), hint: hint.into(), icon, theme: String::new(), run: Some(Rc::new(run)) }
}

fn field(name: impl Into<SharedString>, p: &Palette, body: impl IntoElement) -> Div {
    div().w_full().flex().flex_col().gap(px(5.)).child(label(name, 10.5, 600., p.muted)).child(body)
}

pub fn checkbox(checked: bool, p: &Palette) -> Div {
    let fg = contrast_text(p.accent);
    div()
        .size(px(16.))
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |d| d.bg(hx(p.accent)).border_color(hx(p.accent)).child(icon("check", 11., fg)))
        .when(!checked, |d| d.bg(hx(p.field)).border_color(hx(p.muted.alpha(0.6))))
}

impl MainView {
    /// The commands the palette lists, in order.
    fn commands(&self) -> Vec<Command> {
        if self.theme_mode {
            let mut list = vec![Command {
                label: "Back".into(),
                hint: "Return to commands".into(),
                icon: "arrow-left",
                theme: String::new(),
                run: Some(Rc::new(|this: &mut MainView, _: &mut Window, _: &mut Context<MainView>| {
                    if !this.preview_last.is_empty() {
                        this.s.data.settings.theme = this.preview_base.clone();
                        this.preview_last.clear();
                    }
                    this.theme_mode = false;
                    this.s.search.clear();
                })),
            }];
            let theme = |label: String, hint: &str, id: String| Command { label, hint: hint.into(), icon: "palette", theme: id, run: None };
            list.push(theme("System".into(), "Follow desktop light/dark", "system".into()));
            for tp in theme_presets() {
                list.push(theme(tp.name.clone(), "Built-in theme", tp.id.clone()));
            }
            for ct in &self.s.data.custom_themes {
                let name = if ct.name.is_empty() { "Custom theme".to_string() } else { ct.name.clone() };
                list.push(theme(name, "Custom theme", ct.id.clone()));
            }
            return list;
        }
        let dark = self.pal.dark;
        let mut list = vec![
            cmd("New card", "Add a card to the first lane", "plus", |this, _, _| this.s.new_card()),
            cmd("New board", "Start a board in this workspace", "kanban", |this, _, _| this.s.open_new_board()),
            cmd("New lane", "Add a lane to this board", "lane", |this, _, _| {
                this.s.page = Page::Board;
                this.s.adding_lane = true;
                this.s.lane_draft.clear();
            }),
            cmd("New workspace", "A separate set of boards", "workspace", |this, _, _| this.s.open_new_workspace()),
            cmd("Filter cards", "Search this board", "search", |this, _, _| {
                this.s.page = Page::Board;
                this.focus_filter = true;
            }),
            cmd("Workspaces", "Switch or manage workspaces", "workspace", |this, _, _| this.set_page(Page::Workspaces)),
            cmd("Settings", "Appearance, data and GitHub", "settings", |this, window, cx| this.open_settings(window, cx)),
            cmd("Switch theme", "Choose from available themes", "palette", |this, _, _| {
                this.theme_mode = true;
                this.s.search.clear();
                this.preview_base = this.s.data.settings.theme.clone();
                this.preview_last.clear();
            }),
            cmd("Toggle light / dark", "Switch between dark and light", "palette", move |this, _, _| {
                this.s.set_theme(if dark { "daylight" } else { "nocturne" })
            }),
        ];
        list.push(if self.s.github.link.is_some() {
            cmd("Sync with GitHub", "Save and fetch your boards now", "github", |this, _, cx| this.sync_now(cx))
        } else {
            cmd("Connect GitHub", "Save your boards to a repository", "github", |this, window, cx| this.open_github(window, cx))
        });
        if let Some(w) = self.s.ws() {
            for b in &w.boards {
                let id = b.id.clone();
                list.push(cmd(
                    &format!("Open {}", b.name),
                    &format!("Board · {}", plural(b.card_count(), "card", "cards")),
                    "kanban",
                    move |this, _, _| this.s.open_board(&id),
                ));
            }
        }
        for ws in &self.s.data.workspaces {
            if ws.id == self.s.data.active_workspace {
                continue;
            }
            let id = ws.id.clone();
            list.push(cmd(
                &format!("Switch to {}", ws.name),
                &format!("Workspace · {}", plural(ws.boards.len(), "board", "boards")),
                "workspace",
                move |this, _, _| this.s.switch_workspace(&id),
            ));
        }
        list
    }

    fn shown_commands(&self) -> Vec<Command> {
        let q = self.s.search.trim().to_lowercase();
        let theme_mode = self.theme_mode;
        self.commands()
            .into_iter()
            .filter(|c| {
                if q.is_empty() {
                    return true;
                }
                let hay = if theme_mode { c.label.to_lowercase() } else { format!("{} {}", c.label, c.hint).to_lowercase() };
                hay.contains(&q)
            })
            .collect()
    }

    fn run_command(&mut self, c: &Command, window: &mut Window, cx: &mut Context<Self>) {
        if !c.theme.is_empty() {
            self.s.set_theme(&c.theme);
            self.preview_last.clear();
            self.preview_base.clear();
            self.theme_mode = false;
            self.s.modal = Modal::None;
            self.s.search.clear();
            return;
        }
        let was_theme_mode = self.theme_mode;
        if let Some(run) = &c.run {
            run(self, window, cx);
        }
        // A command may open its own dialog or the theme list; leave those up.
        if !was_theme_mode && !self.theme_mode {
            if self.s.modal == Modal::Palette {
                self.s.modal = Modal::None;
            }
            self.s.search.clear();
        }
    }

    /// Enter in the palette's search runs the first match.
    pub fn run_first_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.shown_commands().into_iter().next() {
            self.run_command(&c, window, cx);
            cx.notify();
        }
    }

    fn dialog_buttons(&self, ok: &str, ok_icon: &str, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        div()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(8.))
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
        let p = &self.pal;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(field(
                input_label.to_string(),
                p,
                input_frame(p, 34.).child(Input::new(&self.inp.name).context_menu(field_menu(cx.weak_entity(), self.inp.name.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(12.))),
            ))
            .child(self.dialog_buttons(ok, ok_icon, cx))
    }

    fn card_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = &self.pal;
        let b = self.s.board()?;
        let (card, col) = b.find(&self.s.modal_target)?;
        let today = (self.s.today)();
        let (done, total) = card.checklist_progress();
        let card_id = card.id.clone();

        let lane_names: Vec<(String, String)> = b.columns.iter().map(|c| (c.id.clone(), c.name.clone())).collect();
        let current_lane = col.id.clone();
        let hover = p.hover;
        let select = div()
            .id("lane-select")
            .relative()
            .w_full()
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
            .child(measure(&self.rects, "lane-select"))
            .child(label_trunc(col.name.clone(), 12., 400., p.text).flex_1())
            .child(icon("chevron-down", 12., p.muted))
            .on_click(cx.listener({
                let card_id = card_id.clone();
                move |this, _, _, cx| {
                    let items: Vec<MenuItem> = lane_names
                        .iter()
                        .map(|(id, name)| {
                            let (cid, lid) = (card_id.clone(), id.clone());
                            MenuItem { checked: *id == current_lane, ..action(name, "lane", move |this, _, _| this.s.move_card(&cid, &lid, "")) }
                        })
                        .collect();
                    let at = this.rects.borrow().get("lane-select").copied();
                    if let Some(r) = at {
                        this.open_menu(items, point(r.origin.x, r.origin.y + r.size.height + px(4.)));
                    }
                    cx.notify();
                }
            }));

        let due_text = self.s.input2.trim().to_string();
        let warn = (!due_text.is_empty() && due_text != card.due)
            .then(|| label(format!("Write the due date as YYYY-MM-DD, for example {}.", core::fmt_date(today)), 10., 400., p.warn));

        let swatches = self.label_picker(&card.label, {
            let id = card_id.clone();
            move |s, key| s.set_card_label(&id, key)
        }, cx);

        let mut checks = div().w_full().flex().flex_col().gap(px(5.));
        for ch in &card.checklist {
            let (tid, cid) = (card_id.clone(), ch.id.clone());
            let (rid, rcid) = (card_id.clone(), ch.id.clone());
            checks = checks.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(eid("check", &ch.id))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .py(px(3.))
                            .cursor_pointer()
                            .child(checkbox(ch.done, p))
                            .child(para(ch.text.clone(), 12., if ch.done { p.muted } else { p.text }).flex_1().min_w_0())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.s.toggle_check(&tid, &cid);
                                cx.notify();
                            })),
                    )
                    .child(icon_button(eid("check-remove", &ch.id), p, "x", "Remove item", 24.).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.s.delete_check(&rid, &rcid);
                            cx.notify();
                        },
                    ))),
            );
        }
        checks = checks.child(self.check_adder(cx));
        let check_title = if total > 0 { format!("Checklist · {done}/{total}") } else { "Checklist".into() };

        let (del_id, del_title) = (card_id.clone(), card.title.clone());
        let footer = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(danger_button("card-delete", p, "Delete", "trash").on_click(cx.listener(move |this, _, _, cx| {
                let id = del_id.clone();
                this.s.open_confirm("Delete card?", &format!("\u{201c}{del_title}\u{201d} will be removed."), move |s| s.delete_card(&id));
                cx.notify();
            })))
            .when(!card.created_at.is_empty(), |d| d.child(label(format!("Created {}", short_date(&card.created_at, today)), 10., 400., p.muted)))
            .child(div().flex_1())
            .child(accent_button("card-done", p, "Done", "check").on_click(cx.listener(|this, _, window, cx| {
                this.finish_details(window, cx);
                cx.notify();
            })));

        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(field(
                    "Title",
                    p,
                    input_frame(p, 34.).child(Input::new(&self.inp.card_title).context_menu(field_menu(cx.weak_entity(), self.inp.card_title.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(12.5))),
                ))
                .child(field(
                    "Description",
                    p,
                    div()
                        .w_full()
                        .rounded(px(8.))
                        .bg(hx(p.field))
                        .border_1()
                        .border_color(hx(p.border))
                        .child(Textarea::new(&self.inp.card_desc).context_menu(field_menu(cx.weak_entity(), self.inp.card_desc.clone())).appearance(false).w_full().p(px(0.)).text_size(px(12.))),
                ))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .gap(px(12.))
                        .child(field("Lane", p, select).flex_1().flex_basis(px(0.)))
                        .child(
                            field(
                                "Due date",
                                p,
                                input_frame(p, 32.).child(Input::new(&self.inp.due).context_menu(field_menu(cx.weak_entity(), self.inp.due.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(12.))),
                            )
                            .flex_1()
                            .flex_basis(px(0.)),
                        ),
                )
                .children(warn)
                .child(field("Label", p, swatches))
                .child(field("Tags", p, self.tag_editor(&card.tags, cx)))
                .child(field(check_title, p, checks))
                .child(field("Relations", p, self.relation_editor(b, &card.id, cx)))
                .child(footer),
        )
    }

    /// The label swatches: none, the built-in colors, the custom ones in use,
    /// and a button for another color.
    fn label_picker(&self, selected: &str, pick: impl Fn(&mut State, &str) + 'static, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let hover = p.hover;
        let own: SetColor = Rc::new(pick);
        let (custom, start) = (own.clone(), selected.to_string());
        let keys = std::iter::once(String::new()).chain(LABEL_COLORS.iter().map(|k| k.to_string())).chain(self.s.custom_colors());
        let swatches = keys.map(|key| {
            let on = selected == key;
            let pick = own.clone();
            div()
                .id(eid("label", if key.is_empty() { "none" } else { &key }))
                .size(px(28.))
                .flex_none()
                .rounded(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(on, |d| d.border_2().border_color(hx(p.text)))
                .when(!on, |d| d.border_1().border_color(hx(p.border)).hover(move |s| s.bg(hx(hover))))
                .tooltip(tooltip(p, label_name(&key)))
                .child(if key.is_empty() {
                    icon("x", 12., p.muted).into_any_element()
                } else {
                    div().size(px(16.)).rounded(px(5.)).bg(hx(label_color(&key))).into_any_element()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    pick(&mut this.s, &key);
                    cx.notify();
                }))
        });
        div().w_full().flex().flex_row().flex_wrap().items_center().gap(px(6.)).children(swatches).child(
            icon_button("label-custom", p, "palette", "Custom color", 28.)
                .border_1()
                .border_color(hx(p.border))
                .on_click(cx.listener(move |this, _, window, cx| this.open_color_picker(&start, custom.clone(), window, cx))),
        )
    }

    /// The tags of the open dialog's card or rules, and a field to add more.
    fn tag_editor(&self, tags: &[String], cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let chips = tags.iter().map(|t| {
            let tag = t.clone();
            tag_chip(t, p, p.field).h(px(26.)).pr(px(2.)).gap(px(2.)).child(
                icon_button(eid("tag-remove", t), p, "x", "Remove tag", 22.).on_click(cx.listener(move |this, _, _, cx| {
                    this.s.remove_tag(&tag);
                    cx.notify();
                })),
            )
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(!tags.is_empty(), |d| d.child(div().w_full().flex().flex_row().flex_wrap().gap(px(5.)).children(chips)))
            .child(self.adder("tag-add", &self.inp.tag, Self::submit_tag, cx))
    }

    /// The cards linked to this one, and a field to link another.
    fn relation_editor(&self, b: &Board, card_id: &str, cx: &mut Context<Self>) -> Div {
        const SHOWN: usize = 6;
        let p = &self.pal;
        let hover = p.hover;
        let mut list = div().w_full().flex().flex_col().gap(px(2.));
        for (link, other, lane) in b.links(card_id) {
            let (open, remove) = (other.id.clone(), other.id.clone());
            let finished = b.finishes(&lane.id);
            let waiting = link == Link::BlockedBy && !finished;
            list = list.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(eid("link-open", &other.id))
                            .flex_1()
                            .min_w_0()
                            .h(px(30.))
                            .px(px(6.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(7.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hx(hover)))
                            .tooltip(tooltip(p, "Open card"))
                            .child(label(link.name(), 10.5, 600., if waiting { p.bad } else { p.muted }).w(px(84.)).flex_none())
                            .child(label_trunc(other.title.clone(), 12., 500., if finished { p.muted } else { p.text }).flex_1())
                            .child(label_trunc(lane.name.clone(), 10., 400., p.muted).max_w(px(130.)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_modal();
                                this.s.open_card(&open);
                                cx.notify();
                            })),
                    )
                    .child(icon_button(eid("link-remove", &other.id), p, "x", "Remove relation", 24.).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.s.remove_link(&remove);
                            cx.notify();
                        },
                    ))),
            );
        }

        let current = self.s.link_kind;
        let kind = div()
            .id("link-kind")
            .relative()
            .w(px(124.))
            .flex_none()
            .h(px(30.))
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
            .child(measure(&self.rects, "link-kind"))
            .child(label_trunc(current.name(), 11.5, 400., p.text).flex_1())
            .child(icon("chevron-down", 12., p.muted))
            .on_click(cx.listener(move |this, _, _, cx| {
                let items = Link::ALL
                    .into_iter()
                    .map(|l| MenuItem { checked: l == current, ..action(l.name(), "link", move |this, _, _| this.s.link_kind = l) })
                    .collect();
                let at = this.rects.borrow().get("link-kind").copied();
                if let Some(r) = at {
                    this.open_menu(items, point(r.origin.x, r.origin.y + r.size.height + px(4.)));
                }
                cx.notify();
            }));
        let adder = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(kind)
            .child(input_frame(p, 30.).flex_1().child(
                Input::new(&self.inp.link).context_menu(field_menu(cx.weak_entity(), self.inp.link.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(11.5)),
            ));

        let matches = self.s.link_matches();
        let more = matches.len().saturating_sub(SHOWN);
        let mut found = div().w_full().flex().flex_col();
        if matches.is_empty() && !self.s.link_draft.trim().is_empty() {
            found = found.child(label("No other cards match.", 10.5, 400., p.muted).p(px(6.)));
        }
        for (c, lane) in matches.into_iter().take(SHOWN) {
            let id = c.id.clone();
            found = found.child(
                div()
                    .id(eid("link-match", &c.id))
                    .w_full()
                    .h(px(30.))
                    .px(px(6.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hx(hover)))
                    .child(icon("plus", 12., p.muted))
                    .child(label_trunc(c.title.clone(), 12., 500., p.text).flex_1())
                    .child(label_trunc(lane.name.clone(), 10., 400., p.muted).max_w(px(130.)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.link_card(&id, window, cx);
                        cx.notify();
                    })),
            );
        }
        if more > 0 {
            found = found.child(label(format!("{more} more. Keep typing to narrow it down."), 10.5, 400., p.muted).p(px(6.)));
        }
        div().w_full().flex().flex_col().gap(px(5.)).child(list).child(adder).child(found)
    }

    fn check_adder(&self, cx: &mut Context<Self>) -> Div {
        self.adder("check-add", &self.inp.check, Self::submit_check, cx)
    }

    /// A field with an Add button that keeps the field focused.
    fn adder(
        &self,
        id: &'static str,
        input: &Entity<InputState>,
        submit: fn(&mut Self, &mut Window, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Div {
        let p = &self.pal;
        let focus = input.clone();
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(
                input_frame(p, 30.)
                    .flex_1()
                    .child(Input::new(input).context_menu(field_menu(cx.weak_entity(), input.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(11.5))),
            )
            .child(plain_button(id, p, "Add", "plus").h(px(30.)).on_click(cx.listener(move |this, _, window, cx| {
                submit(this, window, cx);
                focus.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
            })))
    }

    fn rules_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = &self.pal;
        let rules = self.s.rules()?;
        let warn = self
            .s
            .due_days_draft()
            .is_err()
            .then(|| label(format!("Enter a whole number of days up to {}, or leave it empty.", core::MAX_DUE_DAYS), 10., 400., p.warn));
        let due = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .child(input_frame(p, 32.).w(px(76.)).flex_none().child(
                Input::new(&self.inp.due).context_menu(field_menu(cx.weak_entity(), self.inp.due.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(12.)),
            ))
            .child(label("days after the card is created", 11.5, 400., p.muted));
        let mut checks = div().w_full().flex().flex_col().gap(px(5.));
        for (i, text) in rules.checklist.iter().enumerate() {
            checks = checks.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(checkbox(false, p))
                    .child(para(text.clone(), 12., p.text).flex_1().min_w_0())
                    .child(icon_button(ElementId::NamedInteger("rule-check-remove".into(), i as u64), p, "x", "Remove item", 24.).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.s.edit_rules(|r| {
                                if i < r.checklist.len() {
                                    r.checklist.remove(i);
                                }
                            });
                            cx.notify();
                        }),
                    )),
            );
        }
        let footer = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .when(!rules.is_empty(), |d| {
                d.child(plain_button("rules-clear", p, "Clear rules", "trash").on_click(cx.listener(|this, _, window, cx| {
                    this.s.edit_rules(|r| *r = Default::default());
                    this.s.input2.clear();
                    this.inp.due.update(cx, |st, cx| st.set_value("", window, cx));
                    cx.notify();
                })))
            })
            .child(div().flex_1())
            .child(accent_button("rules-done", p, "Done", "check").on_click(cx.listener(|this, _, window, cx| {
                this.finish_details(window, cx);
                cx.notify();
            })));
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(para("Every card created in this lane starts with these. Cards already here, or moved here later, stay as they are.", 11., p.muted))
                .child(field("Label", p, self.label_picker(&rules.label, |s, key| s.edit_rules(|r| r.label = key.into()), cx)))
                .child(field("Tags", p, self.tag_editor(&rules.tags, cx)))
                .child(field("Due date", p, due))
                .children(warn)
                .child(field("Checklist", p, checks.child(self.check_adder(cx))))
                .child(footer),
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
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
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
        let shown = self.shown_commands();
        let mut list = div().w_full().flex().flex_col().gap(px(2.));
        if shown.is_empty() {
            list = list.child(label("No commands match.", 11., 400., p.muted).p(px(10.)));
        }
        for (i, c) in shown.into_iter().enumerate() {
            let theme = c.theme.clone();
            let run = c.clone();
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
                    .child(icon(c.icon, 15., p.muted))
                    .child(label_trunc(c.label.clone(), 11.5, 560., p.text).flex_1())
                    .child(label_trunc(c.hint.clone(), 9.5, 400., p.muted).max_w(px(240.)))
                    .when(!theme.is_empty(), |d| {
                        d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered && this.preview_last != theme {
                                this.preview_last = theme.clone();
                                this.s.data.settings.theme = theme.clone();
                                cx.notify();
                            }
                        }))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_command(&run, window, cx);
                        cx.notify();
                    })),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(input_frame(p, 36.).child(Input::new(&self.inp.search).context_menu(field_menu(cx.weak_entity(), self.inp.search.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(12.5))))
            .child(div().id("palette-scroll").w_full().max_h(px(400.)).child(list).overflow_y_scrollbar())
    }

    pub fn modal_layer(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = &self.pal;
        let (title, width, body): (String, f32, Div) = match self.s.modal {
            Modal::None => return None,
            Modal::NewBoard => ("New board".into(), 420., self.name_dialog("Name", "Create board", "plus", cx)),
            Modal::NewWorkspace => ("New workspace".into(), 420., self.name_dialog("Name", "Create workspace", "plus", cx)),
            Modal::RenameBoard => ("Rename board".into(), 420., self.name_dialog("Board name", "Save", "check", cx)),
            Modal::RenameLane => ("Rename lane".into(), 420., self.name_dialog("Lane name", "Save", "check", cx)),
            Modal::RenameWorkspace => ("Rename workspace".into(), 420., self.name_dialog("Workspace name", "Save", "check", cx)),
            Modal::LaneLimit => {
                let name = self.s.board().and_then(|b| b.column(&self.s.modal_target)).map(|c| c.name.clone())?;
                let body = div().w_full().flex().flex_col().gap(px(14.)).child(para(
                    "A limit keeps a lane from filling up. The count turns amber at the limit and red past it. Leave it empty for no limit.",
                    11.,
                    p.muted,
                ));
                (format!("Card limit for {name}"), 420., body.child(self.name_dialog("Most cards", "Save", "check", cx)))
            }
            Modal::LaneRules => {
                let name = self.s.board().and_then(|b| b.column(&self.s.modal_target)).map(|c| c.name.clone())?;
                (format!("Card rules for {name}"), 520., self.rules_dialog(cx)?)
            }
            Modal::Card => ("Card".into(), 560., self.card_dialog(cx)?),
            Modal::Confirm => {
                let t = if self.s.modal_title.is_empty() { "Are you sure?".to_string() } else { self.s.modal_title.clone() };
                (t, 430., self.confirm_dialog(cx))
            }
            Modal::Palette => (if self.theme_mode { "Choose theme" } else { "Commands" }.into(), 560., self.palette_dialog(cx)),
        };

        let error = (!self.s.modal_error.is_empty()).then(|| {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .py(px(10.))
                .px(px(12.))
                .gap(px(8.))
                .rounded(px(9.))
                .bg(hx(p.bad.alpha(0.10)))
                .border_1()
                .border_color(hx(p.bad.alpha(0.18)))
                .child(icon("alert", 14., p.bad))
                .child(para(self.s.modal_error.clone(), 10.8, p.text).flex_1())
        });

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

        let seq = self.modal_seq as u64;
        let overlay = p.overlay;
        let root = div()
            .id("dialog-backdrop")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hx(overlay))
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
        Some(layer(window, 2, root))
    }
}
