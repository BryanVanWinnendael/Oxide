//! The Go app's widgets (widgets.go) as GPUI element builders. They only
//! build visuals; callers attach the click handlers.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::*;

use crate::theme::{Color, Palette, contrast_text};

pub fn hx(c: Color) -> Hsla {
    c.into()
}

pub fn w(weight: f32) -> FontWeight {
    FontWeight(weight)
}

pub fn eid(prefix: &str, id: &str) -> ElementId {
    ElementId::Name(SharedString::from(format!("{prefix}:{id}")))
}

pub fn icon(name: &str, size: f32, color: Color) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(hx(color))
}

/// A single-line label.
pub fn label(text: impl Into<SharedString>, size: f32, weight: f32, color: Color) -> Div {
    div().text_size(px(size)).font_weight(w(weight)).text_color(hx(color)).whitespace_nowrap().child(text.into())
}

/// A single-line label that ellipsizes when it runs out of room.
pub fn label_trunc(text: impl Into<SharedString>, size: f32, weight: f32, color: Color) -> Div {
    label(text, size, weight, color).min_w_0().overflow_hidden().text_ellipsis()
}

/// A wrapping paragraph.
pub fn para(text: impl Into<SharedString>, size: f32, color: Color) -> Div {
    div().text_size(px(size)).text_color(hx(color)).child(text.into())
}

/// The accent button's hover and pressed fills, as MyGo's theme derives them.
pub fn accent_hover(p: &Palette) -> Color {
    p.accent.mix(p.text, 0.10)
}
pub fn accent_pressed(p: &Palette) -> Color {
    p.accent.mix(Color::rgb(0, 0, 0), 0.18)
}

/// The tooltip surface: MyGo's "inverse" colors, kept inside the theme.
pub struct Tip {
    text: SharedString,
    bg: Color,
    fg: Color,
    border: Color,
    hidden: bool,
}

thread_local! {
    static TIPS_OFF: Cell<bool> = const { Cell::new(false) };
}

/// Keeps tooltips from covering an open menu: its trigger stays hovered.
pub fn suppress_tooltips(off: bool) {
    TIPS_OFF.with(|c| c.set(off));
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.hidden || TIPS_OFF.with(|c| c.get()) {
            return div().into_any_element();
        }
        div()
            .mt(px(6.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(hx(self.bg))
            .border_1()
            .border_color(hx(self.border))
            .text_size(px(11.))
            .text_color(hx(self.fg))
            .child(self.text.clone())
            .into_any_element()
    }
}

pub fn tooltip(p: &Palette, text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    let (bg, fg, border) = (p.field.mix(p.text, 0.04), p.text, p.border);
    move |_, cx| cx.new(|_| Tip { text: text.clone(), bg, fg, border, hidden: TIPS_OFF.with(|c| c.get()) }).into()
}

pub fn button_base(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).flex().flex_row().items_center().justify_center().flex_none().cursor_pointer()
}

pub fn icon_button(id: impl Into<ElementId>, p: &Palette, name: &str, tip: &str, size: f32) -> Stateful<Div> {
    let hover = p.hover;
    button_base(id)
        .size(px(size))
        .rounded(px(8.))
        .hover(move |s| s.bg(hx(hover)))
        .tooltip(tooltip(p, tip.to_string()))
        .child(icon(name, size * 0.46, p.muted))
}

pub fn plain_button(id: impl Into<ElementId>, p: &Palette, text: &str, ic: &str) -> Stateful<Div> {
    let hover = p.hover;
    button_base(id)
        .h(px(34.))
        .px(px(12.))
        .gap(px(7.))
        .rounded(px(8.))
        .bg(hx(p.field))
        .border_1()
        .border_color(hx(p.border))
        .hover(move |s| s.bg(hx(hover)))
        .when(!ic.is_empty(), |b| b.child(icon(ic, 14., p.muted)))
        .child(label(text.to_string(), 12.5, 550., p.text))
}

pub fn accent_button(id: impl Into<ElementId>, p: &Palette, text: &str, ic: &str) -> Stateful<Div> {
    let fg = contrast_text(p.accent);
    let (hover, pressed) = (accent_hover(p), accent_pressed(p));
    button_base(id)
        .h(px(34.))
        .px(px(14.))
        .gap(px(7.))
        .rounded(px(8.))
        .bg(hx(p.accent))
        .hover(move |s| s.bg(hx(hover)))
        .active(move |s| s.bg(hx(pressed)))
        .when(!ic.is_empty(), |b| b.child(icon(ic, 14., fg)))
        .child(label(text.to_string(), 12.5, 650., fg))
}

pub fn danger_button(id: impl Into<ElementId>, p: &Palette, text: &str, ic: &str) -> Stateful<Div> {
    let fg = contrast_text(p.bad);
    let hover = p.bad.mix(p.text, 0.06);
    let pressed = p.bad.mix(Color::rgb(0, 0, 0), 0.12);
    button_base(id)
        .h(px(34.))
        .px(px(14.))
        .gap(px(7.))
        .rounded(px(8.))
        .bg(hx(p.bad))
        .hover(move |s| s.bg(hx(hover)))
        .active(move |s| s.bg(hx(pressed)))
        .when(!ic.is_empty(), |b| b.child(icon(ic, 14., fg)))
        .child(label(text.to_string(), 12.5, 650., fg))
}

pub fn ghost_button(id: impl Into<ElementId>, p: &Palette, text: &str, ic: &str) -> Stateful<Div> {
    let hover = p.hover;
    button_base(id)
        .h(px(32.))
        .px(px(9.))
        .gap(px(6.))
        .rounded(px(7.))
        .hover(move |s| s.bg(hx(hover)))
        .when(!ic.is_empty(), |b| b.child(icon(ic, 14., p.muted)))
        .child(label(text.to_string(), 12., 400., p.muted))
}

/// MyGo's text field frame: a surface with a border that holds an `Input`.
pub fn input_frame(p: &Palette, h: f32) -> Div {
    div()
        .w_full()
        .h(px(h))
        .flex()
        .flex_row()
        .items_center()
        .px(px(10.))
        .rounded(px(8.))
        .bg(hx(p.field))
        .border_1()
        .border_color(hx(p.border))
}

/// The accent outline MyGo puts on a focused text field. Place it inside a
/// relative frame; it paints over the frame's border while `focus` has focus.
pub fn focus_ring(focus: FocusHandle, color: Color, radius: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            if focus.is_focused(window) {
                window.paint_quad(quad(bounds, px(radius), transparent_black(), px(1.), hx(color), BorderStyle::Solid));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// `input_frame` for the field `st`, with the accent ring while it has focus.
pub fn field_frame(p: &Palette, h: f32, st: &Entity<gpui_component::input::InputState>, cx: &App) -> Div {
    input_frame(p, h).relative().child(focus_ring(st.read(cx).focus_handle(cx), p.accent, 8.))
}

pub fn section_label(text: &str, p: &Palette) -> Div {
    tracked_label(&text.to_uppercase(), 10., 650., p.muted, 0.7)
}

/// A single-line label with extra space between its letters (MyGo's
/// LetterSpacing), for short uppercase captions.
pub fn tracked_label(text: &str, size: f32, weight: f32, color: Color, spacing: f32) -> Div {
    let text: SharedString = text.to_string().into();
    let n = text.chars().count().max(1);
    // The plain text, invisible, sizes the label; each glyph is then painted
    // where the shaped line puts it, moved right by the spacing so far.
    let shown = text.clone();
    div()
        .relative()
        .flex_none()
        .pr(px(spacing * (n - 1) as f32))
        .text_size(px(size))
        .font_weight(w(weight))
        .text_color(transparent_black())
        .whitespace_nowrap()
        .child(text)
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    let style = window.text_style();
                    let run = |len: usize| TextRun { len, font: style.font(), color: hx(color), background_color: None, underline: None, strikethrough: None };
                    let size = px(size);
                    let line_height = window.line_height();
                    let full = window.text_system().shape_line(shown.clone(), size, &[run(shown.len())], None);
                    for (i, (at, ch)) in shown.char_indices().enumerate() {
                        let ch: SharedString = ch.to_string().into();
                        let glyph = window.text_system().shape_line(ch.clone(), size, &[run(ch.len())], None);
                        let origin = point(bounds.origin.x + full.x_for_index(at) + px(spacing * i as f32), bounds.origin.y);
                        let _ = glyph.paint(origin, line_height, TextAlign::Left, None, window, cx);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}

pub fn badge(text: &str, color: Color) -> Div {
    label(text.to_string(), 10., 650., color).py(px(3.)).px(px(7.)).rounded(px(99.)).bg(hx(color.alpha(0.12)))
}

pub fn first_letter(s: &str) -> String {
    s.trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "W".into())
}

/// Element bounds measured during prepaint, read back by drag targets and
/// popovers on the next event.
pub type Rects = Rc<RefCell<HashMap<String, Bounds<Pixels>>>>;

/// An invisible layer that records its parent's bounds under `key`.
pub fn measure(rects: &Rects, key: impl Into<String>) -> impl IntoElement {
    let rects = rects.clone();
    let key = key.into();
    canvas(move |b, _, _| {
        rects.borrow_mut().insert(key, b);
    }, |_, _, _, _| {})
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A full-window layer for overlays, drawn above everything else.
pub fn layer<E: IntoElement>(window: &Window, priority: usize, child: E) -> impl IntoElement + use<E> {
    let size = window.viewport_size();
    deferred(anchored().position(point(px(0.), px(0.))).child(div().relative().w(size.width).h(size.height).child(child)))
        .with_priority(priority)
}

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

// Oxide Post's widgets (widgets.go).

/// The color of an HTTP method (methodColor).
pub fn method_color(p: &Palette, method: &str) -> Color {
    match method.to_uppercase().as_str() {
        "GET" => p.good,
        "POST" => p.warn,
        "PUT" => Color::hex("#69a7ff"),
        "PATCH" => Color::hex("#b18cff"),
        "DELETE" => p.bad,
        _ => p.muted,
    }
}

/// The color of a status code (statusPill).
pub fn status_color(p: &Palette, code: i32) -> Color {
    if code <= 0 {
        return p.muted;
    }
    match crate::core::status_kind(code) {
        "ok" => p.good,
        "redirect" => Color::hex("#69a7ff"),
        "warn" => p.warn,
        "error" => p.bad,
        _ => p.muted,
    }
}

pub fn dot(color: Color, size: f32) -> Div {
    div().size(px(size)).flex_none().rounded(px(size)).bg(hx(color))
}

/// A method name on a tinted chip of a fixed width.
pub fn method_chip(p: &Palette, method: &str, width: f32) -> Div {
    let col = method_color(p, method);
    div()
        .h(px(24.))
        .w(px(width))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .bg(hx(col.alpha(0.13)))
        .child(label(method.to_uppercase(), 10., 700., col))
}

pub fn status_pill(p: &Palette, code: i32) -> Div {
    let col = status_color(p, code);
    div()
        .h(px(24.))
        .px(px(9.))
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .rounded(px(99.))
        .bg(hx(col.alpha(0.12)))
        .child(dot(col, 5.))
        .child(label(code.to_string(), 11., 700., col))
}

/// A tab of the request editor or response pane (tabButton).
pub fn tab_button(id: impl Into<ElementId>, p: &Palette, text: &str, selected: bool, count: &str) -> Stateful<Div> {
    let hover = p.hover;
    button_base(id)
        .h(px(30.))
        .px(px(11.))
        .gap(px(6.))
        .rounded(px(7.))
        // Only the selected tab has a border (and the width it takes).
        .when(selected, |d| d.bg(hx(p.field)).border_1().border_color(hx(p.border)))
        .when(!selected, |d| d.hover(move |s| s.bg(hx(hover))))
        .child(label(text.to_string(), 12., if selected { 650. } else { 500. }, if selected { p.text } else { p.muted }))
        .when(!count.is_empty(), |d| d.child(label(count.to_string(), 10., 400., p.muted)))
}

/// The compact bordered toolbar button (smallButton).
pub fn small_button(id: impl Into<ElementId>, p: &Palette, text: &str, ic: &str, tip: &str) -> Stateful<Div> {
    let hover = p.hover;
    button_base(id)
        .h(px(26.))
        .px(px(9.))
        .gap(px(6.))
        .rounded(px(7.))
        .bg(hx(p.field))
        .border_1()
        .border_color(hx(p.border))
        .hover(move |s| s.bg(hx(hover)))
        .when(!tip.is_empty(), |d| d.tooltip(tooltip(p, tip.to_string())))
        .when(!ic.is_empty(), |b| b.child(icon(ic, 13., p.accent)))
        .child(label(text.to_string(), 11.5, 600., p.text))
}

/// "+ label" under a list (addRow).
pub fn add_row(id: impl Into<ElementId>, p: &Palette, text: &str) -> Stateful<Div> {
    ghost_button(id, p, text, "plus")
}

/// A raised card (card).
pub fn card(p: &Palette) -> Div {
    div().flex().flex_col().bg(hx(p.panel)).rounded(px(14.)).border_1().border_color(hx(p.border))
}

/// A card on the field color (softCard).
pub fn soft_card(p: &Palette) -> Div {
    div().flex().flex_col().bg(hx(p.field)).rounded(px(12.)).border_1().border_color(hx(p.border))
}

pub fn hdivider(p: &Palette) -> Div {
    div().w_full().h(px(1.)).flex_none().bg(hx(p.border))
}

pub fn key_value_hint(p: &Palette, text: &str) -> Div {
    para(text.to_string(), 11., p.muted)
}

/// A centered icon, title and text, with an optional action button the
/// caller builds (emptyState).
pub fn empty_state(p: &Palette, ic: &str, title: &str, body: &str, action: Option<AnyElement>) -> Div {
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
        .children(action)
}

/// MyGo's checkbox: a rounded box that fills with the accent when on.
pub fn checkbox(id: impl Into<ElementId>, p: &Palette, checked: bool, text: &str) -> Stateful<Div> {
    let fg = contrast_text(p.accent);
    let hover = p.accent;
    div()
        .id(id)
        .group("checkbox")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .flex_none()
        .cursor_pointer()
        .child(
            div()
                .size(px(16.))
                .flex_none()
                .rounded(px(4.))
                .when(checked, |d| d.bg(hx(p.accent)).child(icon("checkmark", 16., fg)))
                .when(!checked, |d| {
                    d.bg(hx(p.bg)).border_1().border_color(hx(p.border.mix(p.text, 0.25))).group_hover("checkbox", move |s| s.border_color(hx(hover)))
                }),
        )
        .when(!text.is_empty(), |d| d.child(label(text.to_string(), 12., 400., p.text)))
}

/// A dialog-style error row (the red box under a dialog title).
pub fn error_row(p: &Palette, text: &str) -> Div {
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
        .child(para(text.to_string(), 10.8, p.text).flex_1())
}
