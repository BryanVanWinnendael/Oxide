//! The message list (app.go listPane, messageRow, searchResultRow) and its
//! filter popover with the date picker (filterDropdown, datePickerPanel).

use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Input, InputState};
use gpui_component::scroll::ScrollableElement;
use jiff::ToSpan;
use jiff::civil::{Date, Weekday};

use super::MainView;
use super::kit::*;
use super::menu::field_menu;
use crate::core::{Message, SHARED};
use crate::state::{ListEntry, parse_filter_date, short_date};
use crate::theme::{Color, contrast_text};

/// Every row is this tall, so the list can be virtual (rowH).
/// The pitch of a message row as Go lays it out: 68⅓px of row plus the
/// list's 1px gap.
pub const ROW_H: f32 = 69.33;

fn rgb((r, g, b): (u8, u8, u8)) -> Color {
    Color::rgb(r, g, b)
}

fn today() -> Date {
    jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::system()).date()
}

impl MainView {
    /// Keeps the state's scroll numbers current, restores a folder's saved
    /// offset, and loads the next page near the bottom (infinite scroll).
    pub(super) fn track_list_scroll(&mut self) {
        let base = self.list_scroll.0.borrow().base_handle.clone();
        if self.s.scroll_restore {
            self.s.scroll_restore = false;
            base.set_offset(point(px(0.), px(-self.s.scroll_y)));
            return;
        }
        if self.s.pending_scroll {
            self.s.pending_scroll = false;
            if let Some(pos) = self.s.sel.and_then(|sel| self.s.list_entries().iter().position(|e| e.index == sel)) {
                self.list_scroll.scroll_to_item(pos, ScrollStrategy::Center);
            }
        }
        self.s.scroll_y = -f32::from(base.offset().y);
        self.s.scroll_max = f32::from(base.max_offset().y);
        self.s.maybe_load_more();
    }

    pub(super) fn list_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.pal.clone();
        let entries = self.s.list_entries();
        let count = if self.s.loading_msgs {
            "Loading…".to_string()
        } else if self.s.bg_fetching {
            format!("{} (loading more…)", entries.len())
        } else {
            entries.len().to_string()
        };
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .py(px(10.))
            .px(px(14.))
            .child(label_trunc(self.s.folder_label(), 16., 700., p.text).flex_1())
            .child(label(count, 11.5, 400., p.muted))
            .child(icon_button("refresh-list", &p, "refresh", "Refresh", 28.).on_click(cx.listener(|this, _, _, cx| {
                this.s.refresh();
                cx.notify();
            })));

        let n = self.s.active_filter_count();
        let filter_open = self.s.filter_panel_open;
        let hover = p.hover;
        let filter_button = div()
            .id("filter-toggle")
            .relative()
            .size(px(40.))
            .flex_none()
            .rounded(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(filter_open, |d| d.bg(hx(p.hover)))
            .hover(move |s| s.bg(hx(hover)))
            .child(measure(&self.rects, "filter-button"))
            .child(icon("filter", 22., p.muted))
            .when(n > 0, |d| {
                let w = if n > 9 { 22. } else { 18. };
                d.child(
                    div()
                        .absolute()
                        .top(px(-2.))
                        .left(px(40. - w + 2.))
                        .size(px(w))
                        .rounded(px(w / 2.))
                        .bg(hx(p.accent))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(label(n.to_string(), 10., 700., contrast_text(p.accent))),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.s.account_open = false;
                this.s.filter_panel_open = !this.s.filter_panel_open;
                this.filter_seq += 1;
                cx.notify();
            }));
        let search = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .pb(px(8.))
            .px(px(12.))
            .flex_none()
            .child(
                input_frame(&p, 30.).flex_1().relative().child(focus_ring(self.inp.filter.read(cx).focus_handle(cx), p.accent, 8.)).child(
                    Input::new(&self.inp.filter)
                        .context_menu(field_menu(cx.weak_entity(), self.inp.filter.clone()))
                        .appearance(false)
                        .w_full()
                        .h_full()
                        .px(px(0.))
                        .text_size(px(12.)),
                ),
            )
            .when(!self.s.filter_query.is_empty(), |d| {
                d.child(icon_button("clear-filter", &p, "x", "Clear search", 28.).on_click(cx.listener(|this, _, _, cx| {
                    this.s.filter_query.clear();
                    cx.notify();
                })))
            })
            .child(filter_button);

        let error = (!self.s.err_msg.is_empty())
            .then(|| div().w_full().py(px(8.)).px(px(14.)).bg(hx(p.bad.alpha(0.1))).child(para(self.s.err_msg.clone(), 11.5, p.bad)));

        let centered = || div().flex_1().flex().flex_col().items_center().justify_center().gap(px(8.)).p(px(24.));
        let body = if self.s.loading_msgs && self.s.msgs.is_empty() {
            centered().child(label("Loading…", 12.5, 400., p.muted)).into_any_element()
        } else if self.s.msgs.is_empty() && entries.is_empty() {
            centered()
                .child(div().size(px(44.)).rounded(px(22.)).bg(hx(p.field)).flex().items_center().justify_center().child(icon("inbox", 20., p.muted)))
                .child(label("Nothing here yet", 14., 600., p.text))
                .child(label("Messages in this folder will show up here.", 12., 400., p.muted))
                .into_any_element()
        } else if entries.is_empty() {
            centered()
                .when(!self.s.filter_query.trim().is_empty() || n > 0, |d| {
                    d.child(label("No matching mail", 14., 600., p.text)).child(label("Try a different search.", 12., 400., p.muted))
                })
                .into_any_element()
        } else {
            let list = uniform_list(
                "messages",
                entries.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                    range.filter_map(|pos| entries.get(pos).copied()).map(|e| this.message_row(e, cx)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.list_scroll)
            .size_full()
            .px(px(6.))
            .pt(px(6.));
            div().relative().flex_1().min_h_0().child(list).vertical_scrollbar(&self.list_scroll).into_any_element()
        };
        let _ = window;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(search)
            .child(hdivider(&p))
            .children(error)
            .child(body)
            .with_animation(
                ElementId::Name(format!("mail-list:{}", self.s.folder).into()),
                Animation::new(Duration::from_millis(170)).with_easing(ease_out),
                |el, t| el.opacity(t).mt(px(5. * (1. - t))),
            )
            .into_any_element()
    }

    /// One list row (messageRow); search hits open like searchResultRow.
    fn message_row(&self, e: ListEntry, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.pal;
        let Some(m) = self.s.msgs.get(e.index) else { return div().h(px(ROW_H)).into_any_element() };
        let chosen = if e.ext {
            self.s.viewing.as_ref().is_some_and(|v| v.uid == m.uid && self.s.viewing_folder == m.folder)
        } else {
            self.s.sel == Some(e.index) && self.s.viewing.is_none()
        };
        let (subject_color, weight) = if m.read { (p.muted, 500.) } else { (p.text, 600.) };
        let shared = self.s.folder == SHARED;
        let account = shared.then(|| {
            let c = rgb(self.s.account_color(&m.folder));
            div().flex().flex_row().items_center().gap(px(5.)).flex_none().child(dot(c, 8.)).child(label(m.folder.clone(), 10., 600., c))
        });
        let top = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .py(px(6.))
            .px(px(10.))
            .children(account)
            .child(label_trunc(m.from_name.clone(), 12.5, weight, p.text).flex_1())
            .child(label(short_date(m), 10.5, 400., p.muted).flex_none())
            .when(m.flagged, |d| d.child(icon("flag", 12., p.warn)))
            .when(!e.ext && !m.attachments.is_empty(), |d| d.child(icon("attachment", 12., p.muted)))
            .when(!m.read, |d| d.child(dot(p.accent, 6.)));
        let subject = if e.ext {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(label_trunc(m.subject.clone(), 12.5, 400., subject_color).flex_1())
                .child(label(m.folder.clone(), 9., 400., p.accent).flex_none())
        } else {
            label_trunc(m.subject.clone(), 12.5, 400., subject_color)
        };
        let hover = p.hover;
        let warn = p.warn;
        let msg: Message = m.clone();
        let i = e.index;
        let ext = e.ext;
        let row = div()
            .id(eid(if ext { "ext" } else { "msg" }, &format!("{}:{}", m.uid, m.folder)))
            .size_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            // MyGo draws a border without taking room for it: 9 + 1 = Go's 10.
            .p(px(9.))
            .rounded(px(10.))
            .border_1()
            .border_color(hx(if m.flagged && !chosen { warn } else { Color::TRANSPARENT }))
            .cursor_pointer()
            .when(chosen, |d| d.bg(hx(p.field)))
            .when(!chosen, |d| d.hover(move |s| s.bg(hx(hover))))
            .child(self.sender_avatar(&m.from_name, &m.from_addr, 32.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(top).child(subject))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.close_popovers();
                if ext {
                    this.s.view_message(msg.clone());
                } else {
                    this.s.select_message(i);
                }
                cx.notify();
            }))
            .when(!ext, |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.close_popovers();
                        let items = this.message_menu(i);
                        this.open_menu(items, ev.position);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            });
        div().h(px(ROW_H)).w_full().pb(px(1.)).child(row).into_any_element()
    }

    // The filter popover.

    pub(super) fn filter_popover(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.s.filter_panel_open {
            return None;
        }
        let anchor = self.rects.borrow().get("filter-button").copied()?;
        let p = self.pal.clone();
        // PopoverBase: under the button, starting at its left edge, kept in the window.
        let panel_w = 280.;
        let left = f32::from(anchor.left()).min(f32::from(window.viewport_size().width) - panel_w - 8.).max(8.);
        let shared = self.s.folder == SHARED;
        let caption = |t: &str| label(t.to_string(), 11., 400., p.muted);
        let (flagged, unread) = (self.s.filter_flagged, self.s.filter_unread);
        let from_opts = self.s.from_options();
        let to_opts = self.s.to_options();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .py(px(6.))
                    .px(px(10.))
                    .child(checkbox("filter-flagged", &p, flagged, "Flagged").on_click(cx.listener(move |this, _, _, cx| {
                        this.s.filter_flagged = !flagged;
                        cx.notify();
                    })))
                    .child(checkbox("filter-unread", &p, unread, "Unread").on_click(cx.listener(move |this, _, _, cx| {
                        this.s.filter_unread = !unread;
                        cx.notify();
                    }))),
            )
            .child(caption("From"))
            .child(self.filter_input(&self.inp.filter_from.clone(), cx))
            .children(self.suggestions("from", &self.inp.filter_from.clone(), &self.s.filter_from, from_opts, window, cx))
            .child(caption(if shared { "To (account)" } else { "To" }))
            .child(self.filter_input(&self.inp.filter_to.clone(), cx))
            .children(self.suggestions("to", &self.inp.filter_to.clone(), &self.s.filter_to, to_opts, window, cx))
            .child(self.date_field("After", "dateFrom", cx))
            .child(self.date_field("Before", "dateTo", cx))
            .child(text_button("clear-filters", &p, "Clear filters", false, 8.).h(px(27.)).rounded(px(6.)).w_full().on_click(cx.listener(|this, _, _, cx| {
                this.s.clear_filters();
                cx.notify();
            })));
        let panel = div()
            .id("filter-panel")
            .absolute()
            .left(px(left))
            .top(anchor.bottom())
            .w(px(panel_w))
            .max_h(relative(0.86))
            .p(px(10.))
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
            .child(div().id("filter-scroll").size_full().child(body).overflow_y_scrollbar())
            .with_animation(
                ElementId::NamedInteger("filter-pop".into(), self.filter_seq as u64),
                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                |el, t| el.opacity(t).mt(px(-6. * (1. - t))),
            );
        let backdrop = div().id("filter-backdrop").absolute().size_full().occlude().on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                // A press outside the date picker closes only the picker.
                if this.s.filter_date_from_open || this.s.filter_date_to_open {
                    this.s.filter_date_from_open = false;
                    this.s.filter_date_to_open = false;
                } else {
                    this.s.filter_panel_open = false;
                }
                cx.notify();
            }),
        );
        Some(layer(window, 1, div().size_full().child(backdrop).child(panel)))
    }

    fn filter_input(&self, input: &Entity<InputState>, cx: &mut Context<Self>) -> Div {
        input_frame(&self.pal, 28.).child(
            Input::new(input)
                .context_menu(field_menu(cx.weak_entity(), input.clone()))
                .appearance(false)
                .w_full()
                .h_full()
                .px(px(0.))
                .text_size(px(11.)),
        )
    }

    /// Up to five matching values under a focused From/To field (Combobox).
    fn suggestions(
        &self,
        key: &'static str,
        input: &Entity<InputState>,
        value: &str,
        opts: Vec<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !input.read(cx).focus_handle(cx).is_focused(window) {
            return None;
        }
        let q = value.trim().to_lowercase();
        let shown: Vec<String> = opts.into_iter().filter(|o| *o != value && (q.is_empty() || o.to_lowercase().contains(&q))).take(5).collect();
        if shown.is_empty() {
            return None;
        }
        let p = &self.pal;
        let hover = p.hover;
        let mut list = div().flex().flex_col().p(px(4.)).rounded(px(8.)).bg(hx(p.hover.alpha(0.5))).border_1().border_color(hx(p.border));
        for (i, opt) in shown.into_iter().enumerate() {
            let v = opt.clone();
            list = list.child(
                div()
                    .id(ElementId::NamedInteger(key.into(), i as u64))
                    .py(px(4.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hx(hover)))
                    .child(label_trunc(opt, 11., 400., p.text))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if key == "from" {
                            this.s.filter_from = v.clone();
                        } else {
                            this.s.filter_to = v.clone();
                        }
                        cx.notify();
                    })),
            );
        }
        Some(list)
    }

    /// A typeable date with a calendar button (dateFilterField).
    fn date_field(&self, caption: &str, key: &'static str, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let (input, open) = if key == "dateFrom" {
            (self.inp.date_from.clone(), self.s.filter_date_from_open)
        } else {
            (self.inp.date_to.clone(), self.s.filter_date_to_open)
        };
        let hover = p.hover;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(label(caption.to_string(), 11., 400., p.muted))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .child(self.filter_input(&input, cx).flex_1())
                    .child(
                        div()
                            .id(eid("cal", key))
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .when(open, |d| d.bg(hx(p.hover)))
                            .hover(move |s| s.bg(hx(hover)))
                            .child(icon("calendar", 14., p.muted))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let (value, was) = if key == "dateFrom" {
                                    (this.s.filter_date_from.clone(), this.s.filter_date_from_open)
                                } else {
                                    (this.s.filter_date_to.clone(), this.s.filter_date_to_open)
                                };
                                if !was {
                                    this.s.focus_date_cursor(key, &value);
                                }
                                this.s.filter_date_from_open = key == "dateFrom" && !was;
                                this.s.filter_date_to_open = key == "dateTo" && !was;
                                cx.notify();
                            })),
                    ),
            )
            .when(open, |d| d.child(self.date_picker(key, cx)))
    }

    /// datePickerPanel + monthCalendar.
    fn date_picker(&self, key: &'static str, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let value = if key == "dateFrom" { &self.s.filter_date_from } else { &self.s.filter_date_to };
        let selected = parse_filter_date(value);
        let month = self
            .s
            .date_cursor
            .filter(|_| self.s.date_cursor_key == key)
            .unwrap_or_else(|| selected.unwrap_or_else(today))
            .first_of_month();
        let hover = p.hover;
        let step = |id: &str, text: &'static str, to: Date, cx: &mut Context<Self>| {
            div()
                .id(eid(id, key))
                .py(px(2.))
                .px(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(hx(hover)))
                .child(label(text, 15., 400., p.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.s.date_cursor = Some(to);
                    this.s.date_cursor_key = key.into();
                    cx.notify();
                }))
        };
        let set = move |this: &mut MainView, v: String| {
            if key == "dateFrom" {
                this.s.filter_date_from = v;
                this.s.filter_date_from_open = false;
            } else {
                this.s.filter_date_to = v;
                this.s.filter_date_to_open = false;
            }
        };
        let mut start = month;
        while start.weekday() != Weekday::Sunday {
            start = start.yesterday().unwrap_or(start);
        }
        let now = today();
        let mut grid = div().flex().flex_col().gap(px(2.)).child(
            div()
                .flex()
                .flex_row()
                .gap(px(1.))
                .justify_center()
                .children(["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"].map(|wd| div().w(px(32.)).flex().justify_center().child(label(wd, 9., 400., p.muted)))),
        );
        let fg_on = contrast_text(p.accent);
        for w in 0..6i64 {
            let mut row = div().flex().flex_row().gap(px(1.)).justify_center();
            for i in 0..7i64 {
                let day = start.saturating_add((w * 7 + i).days());
                let chosen = selected == Some(day);
                let fg = if chosen {
                    fg_on
                } else if day.month() != month.month() {
                    p.muted
                } else {
                    p.text
                };
                row = row.child(
                    div()
                        .id(eid("day", &format!("{key}{day}")))
                        .w(px(32.))
                        .h(px(28.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(chosen, |d| d.bg(hx(p.accent)))
                        .when(!chosen, |d| d.hover(move |s| s.bg(hx(hover))))
                        .when(!chosen && day == now, |d| d.border_1().border_color(hx(p.accent)))
                        .child(label(day.day().to_string(), 11., 400., fg))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            set(this, day.to_string());
                            cx.notify();
                        })),
                );
            }
            grid = grid.child(row);
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(12.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(label("Choose date", 12., 600., p.text))
                    .child(icon_button(eid("date-close", key), p, "x", "Close", 22.).on_click(cx.listener(move |this, _, _, cx| {
                        this.s.filter_date_from_open = false;
                        this.s.filter_date_to_open = false;
                        cx.notify();
                    }))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(label("Year", 10., 400., p.muted))
                    .child(step("prev-year", "\u{2039}", month.saturating_add((-1).years()), cx))
                    .child(div().w(px(44.)).flex().justify_center().child(label(month.year().to_string(), 11., 600., p.text)))
                    .child(step("next-year", "\u{203a}", month.saturating_add(1.years()), cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(step("prev-month", "\u{2039}", month.saturating_add((-1).months()), cx))
                    .child(div().flex_1().flex().justify_center().child(label(month.strftime("%B %Y").to_string(), 11., 600., p.text)))
                    .child(step("next-month", "\u{203a}", month.saturating_add(1.months()), cx)),
            )
            .child(grid)
            .child(hdivider(p))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(plain_button(eid("date-today", key), p, "Today", "").on_click(cx.listener(move |this, _, _, cx| {
                        set(this, today().to_string());
                        cx.notify();
                    })))
                    .child(ghost_button(eid("date-clear", key), p, "Clear", "").on_click(cx.listener(move |this, _, _, cx| {
                        set(this, String::new());
                        cx.notify();
                    }))),
            )
    }
}
