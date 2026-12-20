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

/// MyGo's Button / PrimaryButton with a text label: the theme's 14px
/// regular text, `pad_x` either side, 34px high as Padding(7..8, x) makes it.
pub fn text_button(id: impl Into<ElementId>, p: &Palette, text: &str, primary: bool, pad_x: f32) -> Stateful<Div> {
    let (bg, fg, hover, pressed) = if primary {
        (p.accent, contrast_text(p.accent), accent_hover(p), accent_pressed(p))
    } else {
        (p.field, p.text, p.hover, p.hover)
    };
    button_base(id)
        .h(px(34.))
        .px(px(pad_x))
        .rounded(px(8.))
        .bg(hx(bg))
        .when(!primary, |b| b.border_1().border_color(hx(p.border)))
        .hover(move |s| s.bg(hx(hover)))
        .active(move |s| s.bg(hx(pressed)))
        .child(label(text.to_string(), 14., 400., fg))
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

/// MyGo's accent outline on a focused text field, painted over the frame.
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

/// Text with MyGo's LetterSpacing: GPUI has no tracking, so each character
/// is its own run with the spacing between them.
pub fn tracked(text: &str, size: f32, weight: f32, color: Color, spacing: f32) -> Div {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(spacing))
        .text_size(px(size))
        .font_weight(w(weight))
        .text_color(hx(color))
        .whitespace_nowrap()
        .children(text.chars().map(|c| div().child(if c == ' ' { "\u{a0}".to_string() } else { c.to_string() })))
}

/// sectionLabel: a small uppercase muted caption (10px, 600, tracking 1.2).
pub fn section_label(text: &str, p: &Palette) -> Div {
    tracked(&text.to_uppercase(), 10., 600., p.muted, 1.2)
}

/// menuHeading's caption (9.5px, 700, tracking 0.5), in the given case.
pub fn menu_heading(text: &str, p: &Palette) -> Div {
    tracked(text, 9.5, 700., p.muted, 0.5)
}

/// MyGo's initials: the first letters of the first and last words.
fn initials(name: &str) -> String {
    let (mut first, mut last) = (None, None);
    let mut in_word = false;
    for c in name.chars() {
        let letter = c.is_alphanumeric();
        if letter && !in_word {
            if first.is_none() {
                first = Some(c);
            } else {
                last = Some(c);
            }
        }
        in_word = letter;
    }
    first.into_iter().chain(last).flat_map(|c| c.to_uppercase()).collect()
}

/// MyGo's hslColor.
fn hsl(h: f32, s: f32, l: f32) -> Color {
    let c = (1. - (2. * l - 1.).abs()) * s;
    let x = c * (1. - ((h / 60.) % 2. - 1.).abs());
    let m = l - c / 2.;
    let (r, g, b) = match h {
        h if h < 60. => (c, x, 0.),
        h if h < 120. => (x, c, 0.),
        h if h < 180. => (0., c, x),
        h if h < 240. => (0., x, c),
        h if h < 300. => (x, 0., c),
        _ => (c, 0., x),
    };
    let to = |v: f32| ((v + m) * 255.).round().clamp(0., 255.) as u8;
    Color::rgb(to(r), to(g), to(b))
}

/// MyGo's Avatar: the name's initials in white on the hue of its FNV-1a
/// hash. The initials keep MyGo's size (0.4 × 2.25 × the 14px font) at any
/// avatar size, as in Go.
pub fn avatar(name: &str, size: f32, _p: &Palette) -> Div {
    let h = name.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(size / 2.))
        .bg(hx(hsl((h % 360) as f32, 0.45, 0.55)))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .child(label(initials(name), 12.6, 600., Color::rgb(255, 255, 255)))
}

/// A small filled circle.
pub fn dot(color: Color, size: f32) -> Div {
    div().size(px(size)).flex_none().rounded(px(size / 2.)).bg(hx(color))
}

/// A one-pixel rule.
pub fn hdivider(p: &Palette) -> Div {
    div().w_full().h(px(1.)).flex_none().bg(hx(p.border))
}

/// MyGo's Checkbox: a box and its label; the caller attaches the click.
pub fn checkbox(id: impl Into<ElementId>, p: &Palette, checked: bool, text: &str) -> Stateful<Div> {
    let fg = contrast_text(p.accent);
    let bx = div()
        .size(px(16.))
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |d| d.bg(hx(p.accent)).border_color(hx(p.accent)).child(icon("check", 11., fg)))
        .when(!checked, |d| d.bg(hx(p.bg)).border_color(hx(p.border.mix(p.text, 0.25))));
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .cursor_pointer()
        .child(bx)
        .when(!text.is_empty(), |d| d.child(label(text.to_string(), 14., 400., p.text)))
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
