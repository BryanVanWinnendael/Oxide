//! The Go app's widgets (widgets.go) as GPUI element builders. They only
//! build visuals; callers attach the click handlers.

use std::time::Duration;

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

/// A wrapping paragraph cut off after `lines` (0: no limit).
pub fn para(text: impl Into<SharedString>, size: f32, color: Color, lines: usize) -> Div {
    let d = div().text_size(px(size)).text_color(hx(color)).child(text.into());
    if lines > 0 { d.line_clamp(lines).text_ellipsis() } else { d }
}

/// Text with MyGo's LetterSpacing: GPUI has no tracking, so each character
/// is placed on its own at its kerned position in the shaped line, moved by
/// the spacing per character before it. An invisible copy of the whole text
/// gives the box its line height.
pub fn tracked(text: &str, size: f32, weight: f32, color: Color, spacing: f32) -> Div {
    let base = div().flex_none().text_size(px(size)).font_weight(w(weight)).text_color(hx(color)).whitespace_nowrap();
    let run = TextRun {
        len: text.len(),
        font: Font { weight: w(weight), ..font(FONT) },
        color: hx(color),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let layout = TEXT_SYSTEM.with(|t| t.borrow().as_ref().map(|ts| ts.layout_line(text, px(size), &[run], None)));
    let Some(layout) = layout else { return base.child(text.to_string()) };
    let n = text.chars().count();
    let width = layout.width + px(spacing * n.saturating_sub(1) as f32);
    base.relative()
        .w(width)
        .child(div().text_color(transparent_black()).child(text.to_string()))
        .children(text.char_indices().enumerate().filter(|(_, (_, c))| *c != ' ').map(|(i, (b, c))| {
            div().absolute().top_0().left(layout.x_for_index(b) + px(spacing * i as f32)).child(c.to_string())
        }))
}

/// The UI font, as set on the root view.
pub const FONT: &str = "Segoe UI";

thread_local! {
    static TEXT_SYSTEM: std::cell::RefCell<Option<std::rc::Rc<WindowTextSystem>>> = const { std::cell::RefCell::new(None) };
}

/// Lets [`tracked`] shape text; called by the root view each frame.
pub fn set_text_system(window: &Window) {
    TEXT_SYSTEM.with(|t| *t.borrow_mut() = Some(window.text_system().clone()));
}

/// The tooltip surface, kept inside the theme.
pub struct Tip {
    text: SharedString,
    bg: Color,
    fg: Color,
    border: Color,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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
            .font_family("Segoe UI")
            .child(self.text.clone())
    }
}

pub fn tooltip(p: &Palette, text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    let (bg, fg, border) = (p.field.mix(p.text, 0.04), p.text, p.border);
    move |_, cx| cx.new(|_| Tip { text: text.clone(), bg, fg, border }).into()
}

pub fn button_base(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).flex().flex_row().items_center().justify_center().flex_none().cursor_pointer()
}

/// MyGo's Spinner: an arc that turns once every 0.9 s.
pub fn spinner(key: &str, size: f32, color: Color) -> impl IntoElement + use<> {
    icon("spinner", size, color).with_animation(eid("spin", key), Animation::new(Duration::from_millis(900)).repeat(), |el, t| {
        el.with_transformation(Transformation::rotate(percentage(t)))
    })
}

/// accentButton: the suite's primary action, white on Nocturne and black
/// on Daylight, each with the ink that reads on it.
pub fn accent_button(id: impl Into<ElementId>, p: &Palette, text: &str, ic: &str) -> Stateful<Div> {
    let fg = contrast_text(p.accent);
    let (hover, pressed) = (p.accent_state(0.10), p.accent_state(0.20));
    button_base(id)
        .h(px(34.))
        .px(px(14.))
        .gap(px(7.))
        .rounded(px(8.))
        .bg(hx(p.accent))
        .hover(move |s| s.bg(hx(hover)))
        .active(move |s| s.bg(hx(pressed)))
        .when(!ic.is_empty(), |b| b.child(icon(ic, 13., fg)))
        .child(label(text.to_string(), 12.5, 650., fg))
}

/// quietButton: a bordered second action. With `danger` it is the quieter
/// half of an uninstall.
pub fn quiet_button(id: impl Into<ElementId>, p: &Palette, text: &str, ic: &str, danger: bool) -> Stateful<Div> {
    let (fg, border, hover) = if danger { (p.bad, p.bad.alpha(0.38), p.bad.alpha(0.10)) } else { (p.text, p.border, p.hover) };
    let pressed = p.hover.mix(p.text, 0.05);
    button_base(id)
        .h(px(34.))
        .px(px(12.))
        .gap(px(7.))
        .rounded(px(8.))
        .border_1()
        .border_color(hx(border))
        .hover(move |s| s.bg(hx(hover)))
        .active(move |s| s.bg(hx(pressed)))
        .when(!ic.is_empty(), |b| b.child(icon(ic, 13., fg)))
        .child(label(text.to_string(), 12.5, 600., fg))
}

/// dangerButton: the filled removal action shown after a confirmation.
pub fn danger_button(id: impl Into<ElementId>, p: &Palette, text: &str, ic: &str) -> Stateful<Div> {
    let fg = contrast_text(p.bad);
    let hover = p.bad.mix(p.text, 0.10);
    let pressed = p.bad.mix(Color::rgb(0, 0, 0), 0.16);
    button_base(id)
        .h(px(34.))
        .px(px(13.))
        .gap(px(7.))
        .rounded(px(8.))
        .bg(hx(p.bad))
        .hover(move |s| s.bg(hx(hover)))
        .active(move |s| s.bg(hx(pressed)))
        .when(!ic.is_empty(), |b| b.child(icon(ic, 13., fg)))
        .child(label(text.to_string(), 12.5, 650., fg))
}

/// iconButton: a square, quiet control whose glyph lifts on hover.
pub fn icon_button(id: &str, p: &Palette, ic: &str, tip: &str) -> Stateful<Div> {
    let group = SharedString::from(format!("ib-{id}"));
    let (hover, pressed, text) = (p.hover, p.hover.mix(p.text, 0.08), p.text);
    button_base(SharedString::from(id.to_string()))
        .group(group.clone())
        .size(px(30.))
        .rounded(px(7.))
        .hover(move |s| s.bg(hx(hover)))
        .active(move |s| s.bg(hx(pressed)))
        .tooltip(tooltip(p, tip.to_string()))
        .child(icon(ic, 15., p.muted).group_hover(group, move |s| s.text_color(hx(text))))
}

/// linkButton: a ghost navigation control, a chevron plus a label.
/// `hovered` comes from the view: GPUI lays text out with its color, so a
/// hover style cannot recolor a label.
pub fn link_button(id: &str, p: &Palette, text: &str, ic: &str, hovered: bool) -> Stateful<Div> {
    let (hover, pressed) = (p.hover, p.hover.mix(p.text, 0.08));
    let fg = if hovered { p.text } else { p.muted };
    button_base(SharedString::from(id.to_string()))
        .h(px(26.))
        .px(px(8.))
        .gap(px(5.))
        .rounded(px(7.))
        .hover(move |s| s.bg(hx(hover)))
        .active(move |s| s.bg(hx(pressed)))
        .tooltip(tooltip(p, text.to_string()))
        .when(!ic.is_empty(), |b| b.child(icon(ic, 14., fg)))
        .child(label(text.to_string(), 12., 600., fg))
}

/// chip: one fact about an app in a compact pill.
pub fn chip(p: &Palette, text: &str) -> Div {
    div()
        .h(px(24.))
        .px(px(9.))
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .rounded(px(7.))
        .bg(hx(p.panel))
        .border_1()
        .border_color(hx(p.border))
        .child(label(text.to_string(), 10.5, 550., p.muted))
}

/// sectionLabel: heads a group of cards or rows.
pub fn section_label(p: &Palette, text: &str, meta: &str) -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .child(tracked(text, 10., 700., p.muted, 1.2))
        .child(div().flex_1())
        .when(!meta.is_empty(), |d| d.child(label(meta.to_string(), 11., 400., p.muted)))
}

/// A small filled circle.
pub fn dot(color: Color, size: f32) -> Div {
    div().size(px(size)).flex_none().rounded(px(size / 2.)).bg(hx(color))
}

/// A one-pixel rule.
pub fn hdivider(p: &Palette) -> Div {
    div().w_full().h(px(1.)).flex_none().bg(hx(p.border))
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
