//! The board page (ui_board.go): header, lanes, cards, composers and the
//! sidebar's board list, with drag and drop.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement;

use super::kit::*;
use super::menu::field_menu;
use super::{BoardDrag, CardDrag, Ghost, LaneDrag, MainView};
use crate::core::{Board, Card, Column, LABEL_COLORS, LinkCount, Rules, is_custom_color};
use crate::state::{Page, plural, short_date};
use crate::theme::{Palette, label_color, label_name};

pub const LANE_WIDTH: f32 = 288.0;
const CARD_GAP: f32 = 8.0;

/// A card's face, shared by the tile and its drag ghost.
pub fn card_face(card: &Card, links: LinkCount, p: &Palette, today: jiff::civil::Date) -> Div {
    let (done, total) = card.checklist_progress();
    let mut col = div().flex_1().min_w_0().flex().flex_col().gap(px(7.));
    if !card.label.is_empty() {
        col = col.child(div().w(px(34.)).h(px(5.)).rounded(px(3.)).bg(hx(label_color(&card.label))));
    }
    col = col.child(div().w_full().text_size(px(12.3)).font_weight(w(560.)).child(card.title.clone()));
    if !card.tags.is_empty() {
        col = col.child(div().w_full().flex().flex_row().flex_wrap().gap(px(4.)).children(card.tags.iter().map(|t| tag_chip(t, p, p.field))));
    }
    if !card.due.is_empty() || total > 0 || !card.description.is_empty() || links != LinkCount::default() {
        let chip = |ic: &str, text: String, tone, bg| {
            div()
                .h(px(20.))
                .px(px(6.))
                .gap(px(4.))
                .rounded(px(6.))
                .bg(hx(bg))
                .flex()
                .flex_row()
                .items_center()
                .child(icon(ic, 11., tone))
                .child(label(text, 10., 600., tone))
        };
        let mut row = div().w_full().flex().flex_row().flex_wrap().gap(px(6.)).items_center();
        if links.blockers > 0 {
            let text = if links.blockers == 1 { "Blocked".to_string() } else { format!("Blocked by {}", links.blockers) };
            row = row.child(chip("lock", text, p.bad, p.bad.alpha(0.12)));
        }
        if !card.due.is_empty() {
            let (tone, bg) = if card.overdue(today) { (p.bad, p.bad.alpha(0.12)) } else { (p.muted, p.field) };
            row = row.child(chip("calendar", short_date(&card.due, today), tone, bg));
        }
        if total > 0 {
            let (tone, bg) = if done == total { (p.good, p.good.alpha(0.12)) } else { (p.muted, p.field) };
            row = row.child(chip("checklist", format!("{done}/{total}"), tone, bg));
        }
        if links.others > 0 {
            row = row.child(chip("link", links.others.to_string(), p.muted, p.field));
        }
        if !card.description.is_empty() {
            row = row.child(div().id("has-desc").tooltip(tooltip(p, "Has a description")).child(icon("text", 12., p.muted)));
        }
        col = col.child(row);
    }
    div()
        .w_full()
        .flex()
        .flex_row()
        .pt(px(10.))
        .pr(px(12.))
        .pb(px(11.))
        .pl(px(12.))
        .rounded(px(10.))
        .bg(hx(p.panel))
        .border_1()
        .border_color(hx(p.border))
        .child(col)
}

/// What a lane's rules give a new card, in one line.
fn rules_summary(r: &Rules) -> String {
    let mut parts = vec![];
    if !r.label.is_empty() {
        parts.push(format!("{} label", label_name(&r.label).to_lowercase()));
    }
    match r.tags.len() {
        0 => {}
        1 | 2 => parts.push(r.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ")),
        n => parts.push(format!("{n} tags")),
    }
    match r.due_days {
        None => {}
        Some(0) => parts.push("due the same day".into()),
        Some(n) => parts.push(format!("due in {}", plural(n as usize, "day", "days"))),
    }
    if !r.checklist.is_empty() {
        parts.push(plural(r.checklist.len(), "checklist item", "checklist items"));
    }
    format!("New cards get: {}", parts.join(", "))
}

fn lane_count_pill(col: &Column, p: &Palette) -> (String, crate::theme::Color, crate::theme::Color) {
    let n = col.cards.len() as i32;
    if col.limit > 0 {
        let text = format!("{n}/{}", col.limit);
        if n > col.limit {
            return (text, p.bad, p.bad.alpha(0.12));
        }
        if n == col.limit {
            return (text, p.warn, p.warn.alpha(0.12));
        }
        return (text, p.muted, p.panel);
    }
    (n.to_string(), p.muted, p.panel)
}

impl MainView {
    pub fn board_page(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(b) = self.s.board() else {
            return self
                .empty_state("kanban", "No board yet", "Boards hold lanes of cards. Create one to start planning.", "New board", cx, |this| {
                    this.s.open_new_board()
                })
                .into_any_element();
        };
        let _ = window;
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.board_header(b, cx))
            .child(self.lanes(b, cx))
            .into_any_element()
    }

    fn board_header(&self, b: &Board, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let tint = label_color(&b.color);
        let ws = self.s.ws().map(|w| w.name.clone()).unwrap_or_default();
        let meta = format!("{ws} · {} · {}", plural(b.columns.len(), "lane", "lanes"), plural(b.card_count(), "card", "cards"));
        let bid = b.id.clone();
        div()
            .w_full()
            .h(px(58.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .pl(px(20.))
            .pr(px(18.))
            .gap(px(12.))
            .border_b_1()
            .border_color(hx(p.border))
            .child(
                div()
                    .size(px(32.))
                    .flex_none()
                    .rounded(px(9.))
                    .bg(hx(tint.alpha(0.16)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("kanban", 16., tint)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_shrink(1.)
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(label_trunc(b.name.clone(), 14.5, 700., p.text).id("board-title").on_click(cx.listener(
                        move |this, ev: &ClickEvent, _, cx| {
                            if ev.click_count() == 2 {
                                this.s.open_rename_board(&bid);
                                cx.notify();
                            }
                        },
                    )))
                    .child(label_trunc(meta, 10.5, 400., p.muted)),
            )
            .child(div().flex_1())
            .children(self.label_filter_chips(b, cx))
            .child(self.filter_field(cx))
    }

    fn label_filter_chips(&self, b: &Board, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = &self.pal;
        let labels = || b.columns.iter().flat_map(|c| &c.cards).map(|c| c.label.as_str());
        let mut used: Vec<&str> = LABEL_COLORS.iter().copied().filter(|k| labels().any(|l| l == *k)).collect();
        for key in labels().filter(|l| is_custom_color(l)) {
            if !used.contains(&key) {
                used.push(key);
            }
        }
        if used.is_empty() {
            return None;
        }
        let hover = p.hover;
        let chips = used.into_iter().map(|key| {
            let on = self.s.label_filter == key;
            let col = label_color(key);
            let tip = format!("Only {} cards", label_name(key));
            let key = key.to_string();
            div()
                .id(eid("label-filter", &key))
                .size(px(24.))
                .flex_none()
                .rounded(px(99.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .border_1()
                .border_color(gpui::transparent_black())
                .when(on, |d| d.bg(hx(col.alpha(0.18))).border_color(hx(col.alpha(0.55))))
                .when(!on, |d| d.hover(move |s| s.bg(hx(hover))))
                .tooltip(tooltip(p, tip))
                .child(div().size(px(10.)).rounded(px(99.)).bg(hx(col)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.s.label_filter = if this.s.label_filter == key { String::new() } else { key.clone() };
                    cx.notify();
                }))
        });
        Some(div().id("label-filters").flex().flex_row().gap(px(3.)).items_center().flex_none().max_w(px(324.)).overflow_x_scroll().children(chips))
    }

    fn filter_field(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        div()
            .w(px(230.))
            .h(px(32.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .pl(px(10.))
            .pr(px(4.))
            .gap(px(9.))
            .rounded(px(9.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .child(icon("search", 13., p.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.inp.filter).context_menu(field_menu(cx.weak_entity(), self.inp.filter.clone())).appearance(false).h(px(28.)).px(px(0.)).text_size(px(11.5))),
            )
            .when(!self.s.filter.is_empty(), |d| {
                d.child(icon_button("clear-filter", p, "x", "Clear filter", 22.).on_click(cx.listener(|this, _, _, cx| {
                    this.s.filter.clear();
                    cx.notify();
                })))
            })
    }

    fn lanes(&self, b: &Board, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut row = div()
            .h_full()
            .flex()
            .flex_row()
            .items_stretch()
            .pt(px(16.))
            .pr(px(18.))
            .pb(px(18.))
            .pl(px(18.))
            .gap(px(12.));
        let links = b.link_counts();
        for col in &b.columns {
            row = row.child(self.lane(b, col, &links, cx));
        }
        row = row.child(self.add_lane_tile(cx));
        let ids: Vec<String> = b.columns.iter().map(|c| c.id.clone()).collect();
        let rects = self.rects.clone();
        div()
            .id("lanes")
            .flex_1()
            .min_h_0()
            .w_full()
            .on_drag_move::<LaneDrag>(cx.listener(move |this, ev: &DragMoveEvent<LaneDrag>, _, cx| {
                if !ev.bounds.contains(&ev.event.position) {
                    return;
                }
                let dragged = ev.drag(cx).0.clone();
                let x = ev.event.position.x;
                let r = rects.borrow();
                let before = ids
                    .iter()
                    .filter(|id| **id != dragged)
                    .find(|id| r.get(&format!("lane:{id}")).is_some_and(|b| x < b.origin.x + b.size.width / 2.))
                    .cloned()
                    .unwrap_or_default();
                if this.lane_drop.as_ref() != Some(&before) {
                    this.lane_drop = Some(before);
                    cx.notify();
                }
            }))
            .on_drop::<LaneDrag>(cx.listener(|this, d: &LaneDrag, _, cx| {
                let before = this.lane_drop.take().unwrap_or_default();
                this.s.move_lane(&d.0, &before);
                cx.notify();
            }))
            .child(row)
            .overflow_x_scrollbar()
    }

    fn lane(&self, b: &Board, col: &Column, links: &HashMap<String, LinkCount>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let drag_over = self.card_drop.as_ref().is_some_and(|(lane, _)| *lane == col.id);
        let before = self.card_drop.as_ref().map(|(_, b)| b.clone()).unwrap_or_default();
        let lane_bar = self.lane_drop.as_deref() == Some(col.id.as_str());
        let mut list = div().w_full().flex().flex_col().pt(px(2.)).pr(px(8.)).pb(px(6.)).pl(px(8.)).gap(px(CARD_GAP));
        let mut visible = 0;
        for card in &col.cards {
            if !self.s.visible(card) {
                continue;
            }
            visible += 1;
            list = list.child(self.card_tile(col, card, links.get(&card.id).copied().unwrap_or_default(), drag_over && before == card.id, cx));
        }
        if drag_over && before.is_empty() {
            list = list.child(div().w_full().h(px(3.)).flex_none().rounded(px(2.)).bg(hx(p.accent)));
        }
        if visible == 0 && self.s.composer != col.id && !drag_over {
            let msg = if self.s.filtering() { "No matching cards" } else { "No cards" };
            list = list.child(label(msg, 11., 400., p.muted).py(px(10.)).px(px(6.)));
        }
        if self.s.composer == col.id {
            list = list.child(self.card_composer(cx));
        }

        let lane_id = col.id.clone();
        let card_ids: Vec<(String, bool)> = col.cards.iter().map(|c| (c.id.clone(), self.s.visible(c))).collect();
        let rects = self.rects.clone();
        let footer = (self.s.composer != col.id).then(|| {
            let id = col.id.clone();
            div().w_full().flex_none().pt(px(4.)).pr(px(8.)).pb(px(8.)).pl(px(8.)).child(
                ghost_button(eid("add-card", &col.id), p, "Add card", "plus").w_full().on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.s.close_popovers();
                        this.menu = None;
                        this.s.composer = id.clone();
                        this.s.card_draft.clear();
                        this.s.adding_lane = false;
                        cx.notify();
                    },
                )),
            )
        });
        let drop_lane = col.id.clone();
        div()
            .id(eid("lane", &col.id))
            .relative()
            .w(px(LANE_WIDTH))
            .flex_none()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(14.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(if drag_over { p.accent.alpha(0.45) } else { p.border }))
            .child(measure(&self.rects, format!("lane:{}", col.id)))
            .child(self.lane_header(b, col, cx))
            .child(
                div()
                    .id(eid("lane-scroll", &col.id))
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .overflow_y_scrollbar(),
            )
            .children(footer)
            .when(lane_bar, |d| {
                d.child(div().absolute().left(px(-9.)).top(px(6.)).bottom(px(6.)).w(px(3.)).rounded(px(2.)).bg(hx(p.accent)))
            })
            .on_drag_move::<CardDrag>(cx.listener(move |this, ev: &DragMoveEvent<CardDrag>, _, cx| {
                let inside = ev.bounds.contains(&ev.event.position);
                if !inside {
                    if this.card_drop.as_ref().is_some_and(|(l, _)| *l == lane_id) {
                        this.card_drop = None;
                        cx.notify();
                    }
                    return;
                }
                let dragged = ev.drag(cx).0.clone();
                let y = ev.event.position.y;
                let r = rects.borrow();
                let before = card_ids
                    .iter()
                    .filter(|(id, vis)| *vis && *id != dragged)
                    .find(|(id, _)| r.get(&format!("card:{id}")).is_some_and(|b| y < b.origin.y + b.size.height / 2.))
                    .map(|(id, _)| id.clone())
                    .unwrap_or_default();
                let next = Some((lane_id.clone(), before));
                if this.card_drop != next {
                    this.card_drop = next;
                    cx.notify();
                }
            }))
            .on_drop::<CardDrag>(cx.listener(move |this, d: &CardDrag, _, cx| {
                let before = match this.card_drop.take() {
                    Some((lane, before)) if lane == drop_lane => before,
                    _ => String::new(),
                };
                this.s.move_card(&d.0, &drop_lane, &before);
                cx.notify();
            }))
    }

    fn lane_header(&self, b: &Board, col: &Column, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let (count, tone, bg) = lane_count_pill(col, p);
        let mut pill = div()
            .id(eid("lane-count", &col.id))
            .flex_none()
            .py(px(2.))
            .px(px(7.))
            .rounded(px(99.))
            .bg(hx(bg))
            .child(label(count, 10., 650., tone));
        if col.limit > 0 {
            pill = pill.tooltip(tooltip(p, format!("Work in progress limit: {}", col.limit)));
        }
        let _ = b;
        let (id1, id2, id3, id4) = (col.id.clone(), col.id.clone(), col.id.clone(), col.id.clone());
        let ghost_name = col.name.clone();
        let hover = p.hover;
        let gp = p.clone();
        let dragging = self.dragging.clone();
        div()
            .id(eid("lane-head", &col.id))
            .w_full()
            .h(px(44.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .pl(px(14.))
            .pr(px(6.))
            .gap(px(7.))
            .child(
                label_trunc(col.name.clone(), 12.5, 680., p.text).flex_shrink(1.).id(eid("lane-name", &col.id)).on_click(cx.listener(
                    move |this, ev: &ClickEvent, _, cx| {
                        if ev.click_count() == 2 {
                            this.s.open_rename_lane(&id1);
                            cx.notify();
                        }
                    },
                )),
            )
            .child(pill)
            .when(!col.rules.is_empty(), |d| {
                let id = col.id.clone();
                d.child(
                    button_base(eid("lane-rules", &col.id))
                        .size(px(22.))
                        .rounded(px(7.))
                        .hover(move |s| s.bg(hx(hover)))
                        .tooltip(tooltip(p, rules_summary(&col.rules)))
                        .child(icon("zap", 12., p.accent))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.s.open_lane_rules(&id);
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1())
            .child(icon_button(eid("lane-add", &col.id), p, "plus", &format!("Add card to {}", col.name), 26.).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.s.close_popovers();
                    this.menu = None;
                    this.s.composer = id2.clone();
                    this.s.card_draft.clear();
                    this.s.adding_lane = false;
                    cx.notify();
                },
            )))
            .child(icon_button(eid("lane-more", &col.id), p, "more", "Lane actions", 26.).on_click(cx.listener(
                move |this, ev: &ClickEvent, _, cx| {
                    let items = this.lane_menu(&id3);
                    this.open_menu(items, ev.position());
                    cx.notify();
                },
            )))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let items = this.lane_menu(&id4);
                    this.open_menu(items, ev.position);
                    cx.notify();
                }),
            )
            .on_drag(LaneDrag(col.id.clone()), move |d: &LaneDrag, _, _, cx| {
                *dragging.borrow_mut() = d.0.clone();
                let (name, p) = (ghost_name.clone(), gp.clone());
                cx.new(|_| {
                    Ghost(Rc::new(move || {
                        div()
                            .w(px(LANE_WIDTH))
                            .h(px(44.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .pl(px(14.))
                            .rounded(px(14.))
                            .bg(hx(p.field))
                            .border_1()
                            .border_color(hx(p.accent.alpha(0.45)))
                            .opacity(0.92)
                            .child(label_trunc(name.clone(), 12.5, 680., p.text))
                            .into_any_element()
                    }))
                })
            })
    }

    fn card_tile(&self, col: &Column, card: &Card, links: LinkCount, drop_here: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let today = (self.s.today)();
        let dragging = *self.dragging.borrow() == card.id;
        let focus = self.s.focus_card == card.id;
        let hover_border = p.muted.alpha(0.40);
        let (open_id, menu_id, col_id) = (card.id.clone(), card.id.clone(), col.id.clone());
        let ghost_card = card.clone();
        let gp = p.clone();
        let drag_cell = self.dragging.clone();
        div()
            .id(eid("card", &card.id))
            .relative()
            .w_full()
            .flex_none()
            .cursor_pointer()
            .child(
                card_face(card, links, p, today)
                    .when(focus, |d| d.border_color(hx(p.accent.alpha(0.65))))
                    .when(!focus, |d| d.hover(move |s| s.border_color(hx(hover_border)))),
            )
            .child(measure(&self.rects, format!("card:{}", card.id)))
            .when(dragging, |d| d.opacity(0.35))
            .when(drop_here, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .right(px(2.))
                        .top(px(-CARD_GAP / 2. - 1.5))
                        .h(px(3.))
                        .rounded(px(2.))
                        .bg(hx(p.accent)),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.s.focus_card.clear();
                this.menu = None;
                this.s.open_card(&open_id);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let items = this.card_menu(&col_id, &menu_id);
                    this.open_menu(items, ev.position);
                    cx.notify();
                }),
            )
            .on_drag(CardDrag(card.id.clone()), move |d: &CardDrag, _, _, cx| {
                *drag_cell.borrow_mut() = d.0.clone();
                let (card, p) = (ghost_card.clone(), gp.clone());
                cx.new(|_| {
                    Ghost(Rc::new(move || {
                        div()
                            .w(px(LANE_WIDTH - 18.))
                            .opacity(0.95)
                            .child(card_face(&card, links, &p, today).border_color(hx(p.accent.alpha(0.45))))
                            .into_any_element()
                    }))
                })
            })
    }

    fn card_composer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        div()
            .id("composer")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(8.))
            .rounded(px(10.))
            .bg(hx(p.panel))
            .border_1()
            .border_color(hx(p.accent.alpha(0.45)))
            .child(input_frame(p, 32.).child(Input::new(&self.inp.card_draft).context_menu(field_menu(cx.weak_entity(), self.inp.card_draft.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(12.))))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(accent_button("composer-add", p, "Add card", "").h(px(28.)).on_click(cx.listener(|this, _, window, cx| {
                        this.submit_card_draft(window, cx);
                        let st = this.inp.card_draft.clone();
                        st.update(cx, |st, cx| st.focus(window, cx));
                        cx.notify();
                    })))
                    .child(div().flex_1())
                    .child(icon_button("composer-cancel", p, "x", "Cancel", 26.).on_click(cx.listener(|this, _, _, cx| {
                        this.s.composer.clear();
                        this.s.card_draft.clear();
                        cx.notify();
                    }))),
            )
            .with_animation(
                "composer-in",
                Animation::new(std::time::Duration::from_millis(150)).with_easing(ease_out),
                |el, t| el.opacity(t).mt(px(-4. * (1. - t))),
            )
    }

    fn add_lane_tile(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        if self.s.adding_lane {
            return div()
                .id("add-lane-form")
                .w(px(LANE_WIDTH))
                .flex_none()
                .self_start()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(10.))
                .rounded(px(14.))
                .bg(hx(p.field))
                .border_1()
                .border_color(hx(p.accent.alpha(0.45)))
                .child(input_frame(p, 32.).child(Input::new(&self.inp.lane_draft).context_menu(field_menu(cx.weak_entity(), self.inp.lane_draft.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(12.))))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .child(accent_button("lane-form-add", p, "Add lane", "").h(px(28.)).on_click(cx.listener(|this, _, window, cx| {
                            this.submit_lane_draft(window, cx);
                            let st = this.inp.lane_draft.clone();
                            st.update(cx, |st, cx| st.focus(window, cx));
                            cx.notify();
                        })))
                        .child(div().flex_1())
                        .child(icon_button("lane-form-cancel", p, "x", "Cancel", 26.).on_click(cx.listener(|this, _, _, cx| {
                            this.s.adding_lane = false;
                            cx.notify();
                        }))),
                )
                .with_animation(
                    "lane-form-in",
                    Animation::new(std::time::Duration::from_millis(150)).with_easing(ease_out),
                    |el, t| el.opacity(t).ml(px(-6. * (1. - t))),
                )
                .into_any_element();
        }
        let hover = p.hover;
        div()
            .id("add-lane")
            .w(px(LANE_WIDTH))
            .h(px(46.))
            .flex_none()
            .self_start()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .px(px(14.))
            .gap(px(8.))
            .rounded(px(14.))
            .border_1()
            .border_color(hx(p.border))
            .cursor_pointer()
            .hover(move |s| s.bg(hx(hover)))
            .child(icon("plus", 14., p.muted))
            .child(label("Add lane", 12., 560., p.muted))
            .on_click(cx.listener(|this, _, _, cx| {
                this.s.close_popovers();
                this.menu = None;
                this.s.adding_lane = true;
                this.s.lane_draft.clear();
                this.s.composer.clear();
                cx.notify();
            }))
            .into_any_element()
    }

    /// The sidebar's list of the workspace's boards. Rows reorder by dragging.
    pub fn board_list(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = &self.pal;
        let Some(w) = self.s.ws() else { return vec![] };
        let hover = p.hover;
        let n = w.boards.len();
        w.boards
            .iter()
            .enumerate()
            .map(|(i, bd)| {
                let active = bd.id == w.active_board && self.s.page == Page::Board;
                let drop = self.board_drop.as_ref().filter(|(id, _)| *id == bd.id).map(|(_, after)| *after);
                let (tone, weight) = if active { (p.text, 620.) } else { (p.muted, 480.) };
                let (id1, id2, id3, id4) = (bd.id.clone(), bd.id.clone(), bd.id.clone(), bd.id.clone());
                let next = w.boards.get(i + 1).map(|b| b.id.clone()).unwrap_or_default();
                let _ = n;
                let (gname, gcolor, gp) = (bd.name.clone(), bd.color.clone(), p.clone());
                div()
                    .id(eid("board", &bd.id))
                    .relative()
                    .w_full()
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(8.))
                    .gap(px(9.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .when(active, |d| d.bg(hx(p.field)).border_color(hx(p.border)))
                    .when(!active, |d| d.hover(move |s| s.bg(hx(hover))))
                    .child(div().size(px(8.)).flex_none().rounded(px(3.)).bg(hx(label_color(&bd.color))))
                    .child(label_trunc(bd.name.clone(), 11.5, weight, tone).flex_1())
                    .child(label(bd.card_count().to_string(), 9.5, 400., p.muted))
                    .when_some(drop, |d, after| {
                        let line = div().absolute().left(px(4.)).right(px(4.)).h(px(2.)).rounded(px(1.)).bg(hx(p.accent));
                        d.child(if after { line.bottom(px(-1.)) } else { line.top(px(-1.)) })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.s.open_board(&id1);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            let items = this.board_menu(&id2);
                            this.open_menu(items, ev.position);
                            cx.notify();
                        }),
                    )
                    .on_drag_move::<BoardDrag>(cx.listener(move |this, ev: &DragMoveEvent<BoardDrag>, _, cx| {
                        let inside = ev.bounds.contains(&ev.event.position);
                        let dragged = ev.drag(cx).0.clone();
                        let next = if inside && dragged != id3 {
                            let after = ev.event.position.y >= ev.bounds.origin.y + ev.bounds.size.height / 2.;
                            Some((id3.clone(), after))
                        } else if this.board_drop.as_ref().is_some_and(|(id, _)| *id == id3) {
                            None
                        } else {
                            return;
                        };
                        if this.board_drop != next {
                            this.board_drop = next;
                            cx.notify();
                        }
                    }))
                    .on_drop::<BoardDrag>(cx.listener(move |this, d: &BoardDrag, _, cx| {
                        let after = this.board_drop.take().is_some_and(|(_, after)| after);
                        let target = if after { next.clone() } else { id4.clone() };
                        this.s.move_board(&d.0, &target);
                        cx.notify();
                    }))
                    .on_drag(BoardDrag(bd.id.clone()), {
                        let dragging = self.dragging.clone();
                        move |d: &BoardDrag, _, _, cx| {
                            *dragging.borrow_mut() = d.0.clone();
                            let (name, color, p) = (gname.clone(), gcolor.clone(), gp.clone());
                            cx.new(|_| {
                                Ghost(Rc::new(move || {
                                    div()
                                        .w(px(220.))
                                        .h(px(32.))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .px(px(8.))
                                        .gap(px(9.))
                                        .rounded(px(7.))
                                        .bg(hx(p.field))
                                        .border_1()
                                        .border_color(hx(p.border))
                                        .opacity(0.92)
                                        .child(div().size(px(8.)).rounded(px(3.)).bg(hx(label_color(&color))))
                                        .child(label_trunc(name.clone(), 11.5, 620., p.text))
                                        .into_any_element()
                                }))
                            })
                        }
                    })
                    .into_any_element()
            })
            .collect()
    }
}
