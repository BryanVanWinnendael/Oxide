//! The custom color popover: a saturation and brightness square, a hue bar
//! and a hex field. The label pickers and the color menus open it.

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::Input;

use super::MainView;
use super::kit::*;
use super::menu::field_menu;
use crate::state::State;
use crate::theme::{Color, clamp01, color_hsv, hsv_color, label_color, label_key, parse_theme_color};

const WIDTH: f32 = 264.0;
const HEIGHT: f32 = 304.0;

/// Gives the picked color to what it was opened for.
pub type SetColor = Rc<dyn Fn(&mut State, &str)>;

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Square,
    Hue,
}

impl Part {
    fn key(self) -> &'static str {
        match self {
            Part::Square => "color-square",
            Part::Hue => "color-hue",
        }
    }
}

pub struct ColorPick {
    /// Kept as picked: a gray or black still remembers its hue.
    hsv: (f32, f32, f32),
    /// False while the hex field holds something else than a color.
    valid: bool,
    set: SetColor,
    pos: Point<Pixels>,
    drag: Option<Part>,
    square: FocusHandle,
    hue: FocusHandle,
    seq: usize,
}

impl ColorPick {
    fn color(&self) -> Color {
        hsv_color(self.hsv.0, self.hsv.1, self.hsv.2)
    }
}

impl MainView {
    /// Opens the picker at the pointer, starting from the color `current`.
    pub fn open_color_picker(&mut self, current: &str, set: SetColor, window: &mut Window, cx: &mut Context<Self>) {
        let start = if current.is_empty() { self.pal.accent } else { label_color(current) };
        self.menu = None;
        self.menu_seq += 1;
        let square = cx.focus_handle();
        window.focus(&square, cx);
        self.color_pick = Some(ColorPick {
            hsv: color_hsv(start),
            valid: true,
            set,
            pos: window.mouse_position(),
            drag: None,
            square,
            hue: cx.focus_handle(),
            seq: self.menu_seq,
        });
        self.write_hex(window, cx);
        cx.notify();
    }

    pub fn close_color_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.color_pick = None;
        self.focus_root(window, cx);
        cx.notify();
    }

    /// Takes the color, unless the hex field holds none.
    pub(super) fn use_picked_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pick) = self.color_pick.as_ref().filter(|p| p.valid) else { return };
        let (key, set) = (label_key(pick.color()), pick.set.clone());
        set(&mut self.s, &key);
        self.close_color_picker(window, cx);
    }

    /// The hex field changed. Writing it after a drag also lands here, and
    /// then the color is already right.
    pub(super) fn type_picked_color(&mut self, text: String) {
        let Some(pick) = self.color_pick.as_mut() else { return };
        let typed = parse_theme_color(&text);
        pick.valid = typed.is_some();
        if let Some(c) = typed.filter(|c| *c != pick.color()) {
            pick.hsv = color_hsv(c);
        }
    }

    fn write_hex(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hex) = self.color_pick.as_ref().map(|p| p.color().to_hex()) else { return };
        self.inp.color.update(cx, |st, cx| st.set_value(hex, window, cx));
    }

    fn change_hsv(&mut self, f: impl FnOnce(&mut (f32, f32, f32)), window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pick) = self.color_pick.as_mut() {
            f(&mut pick.hsv);
            pick.valid = true;
        }
        self.write_hex(window, cx);
        cx.notify();
    }

    fn drag_color(&mut self, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(part) = self.color_pick.as_ref().and_then(|p| p.drag) else { return };
        let Some(b) = self.rects.borrow().get(part.key()).copied() else { return };
        let (w, h) = (f32::from(b.size.width).max(1.), f32::from(b.size.height).max(1.));
        let (x, y) = (clamp01(f32::from(pos.x - b.origin.x) / w), clamp01(f32::from(pos.y - b.origin.y) / h));
        self.change_hsv(
            |hsv| match part {
                Part::Square => (hsv.1, hsv.2) = (x, 1. - y),
                // 360 is red again and would send the knob back to the left.
                Part::Hue => hsv.0 = x * 359.9,
            },
            window,
            cx,
        );
    }

    fn press_color(&self, part: Part, cx: &mut Context<Self>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
            if let Some(pick) = this.color_pick.as_mut() {
                pick.drag = Some(part);
                let focus = if part == Part::Square { pick.square.clone() } else { pick.hue.clone() };
                window.focus(&focus, cx);
            }
            this.drag_color(ev.position, window, cx);
            cx.stop_propagation();
        })
    }

    pub fn color_layer(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let pick = self.color_pick.as_ref()?;
        let p = &self.pal;
        let (h, s, v) = pick.hsv;
        let (white, black) = (hx(Color::rgb(255, 255, 255)), hx(Color::rgb(0, 0, 0)));
        let ring = hx(Color::rgba(0, 0, 0, 0.35));
        let fill = || div().absolute().top_0().left_0().size_full();

        let square = div()
            .id("color-square")
            .track_focus(&pick.square)
            .relative()
            .w_full()
            .h(px(130.))
            .rounded(px(9.))
            .cursor(CursorStyle::Crosshair)
            .bg(linear_gradient(90., linear_color_stop(white, 0.), linear_color_stop(hx(hsv_color(h, 1., 1.)), 1.)))
            .child(measure(&self.rects, Part::Square.key()))
            .child(fill().rounded(px(9.)).bg(linear_gradient(180., linear_color_stop(black.opacity(0.), 0.), linear_color_stop(black, 1.))))
            .child(fill().rounded(px(9.)).border_1().border_color(hx(p.border)))
            .child(
                div().absolute().left(relative(s)).top(relative(1. - v)).size_0().child(
                    div()
                        .absolute()
                        .left(px(-8.))
                        .top(px(-8.))
                        .size(px(16.))
                        .rounded_full()
                        .border_1()
                        .border_color(ring)
                        .child(div().size_full().rounded_full().border_2().border_color(white)),
                ),
            )
            .on_mouse_down(MouseButton::Left, self.press_color(Part::Square, cx))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let (ds, dv) = match ev.keystroke.key.as_str() {
                    "left" => (-0.02, 0.),
                    "right" => (0.02, 0.),
                    "up" => (0., 0.02),
                    "down" => (0., -0.02),
                    "enter" => return this.use_picked_color(window, cx),
                    _ => return,
                };
                this.change_hsv(|hsv| (hsv.1, hsv.2) = (clamp01(hsv.1 + ds), clamp01(hsv.2 + dv)), window, cx);
                cx.stop_propagation();
            }));

        let mut bands = fill().flex().flex_row();
        for i in 0..6 {
            let stop = |n: i32| hx(hsv_color(n as f32 * 60., 1., 1.));
            let band = div().flex_1().h_full().bg(linear_gradient(90., linear_color_stop(stop(i), 0.), linear_color_stop(stop(i + 1), 1.)));
            bands = bands.child(band.when(i == 0, |d| d.rounded_l(px(6.))).when(i == 5, |d| d.rounded_r(px(6.))));
        }
        let hue = div()
            .id("color-hue")
            .track_focus(&pick.hue)
            .relative()
            .w_full()
            .h(px(14.))
            .rounded(px(7.))
            .cursor(CursorStyle::Crosshair)
            .child(measure(&self.rects, Part::Hue.key()))
            .child(bands)
            .child(
                div().absolute().top(px(-2.)).bottom(px(-2.)).left(relative(h / 360.)).w_0().child(
                    div().absolute().left(px(-3.)).top_0().w(px(6.)).h_full().rounded(px(3.)).bg(white).border_1().border_color(ring),
                ),
            )
            .on_mouse_down(MouseButton::Left, self.press_color(Part::Hue, cx))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let dh = match ev.keystroke.key.as_str() {
                    "left" => -4.,
                    "right" => 4.,
                    "enter" => return this.use_picked_color(window, cx),
                    _ => return,
                };
                this.change_hsv(|hsv| hsv.0 = (hsv.0 + dh).rem_euclid(360.), window, cx);
                cx.stop_propagation();
            }));

        let hex = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(div().size(px(30.)).flex_none().rounded(px(8.)).bg(hx(pick.color())).border_1().border_color(hx(p.border)))
            .child(
                input_frame(p, 30.).flex_1().when(!pick.valid, |d| d.border_color(hx(p.bad))).child(
                    Input::new(&self.inp.color)
                        .context_menu(field_menu(cx.weak_entity(), self.inp.color.clone()))
                        .appearance(false)
                        .w_full()
                        .h_full()
                        .px(px(0.))
                        .text_size(px(11.5)),
                ),
            );
        let buttons = div()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(8.))
            .child(div().flex_1())
            .child(plain_button("color-cancel", p, "Cancel", "").h(px(30.)).on_click(cx.listener(|this, _, window, cx| {
                this.close_color_picker(window, cx);
            })))
            .child(
                accent_button("color-use", p, "Use color", "")
                    .h(px(30.))
                    .when(!pick.valid, |d| d.opacity(0.5).cursor_default())
                    .on_click(cx.listener(|this, _, window, cx| this.use_picked_color(window, cx))),
            );

        let size = window.viewport_size();
        let clamp = |at: Pixels, len: f32, room: Pixels| f32::from(at).min(f32::from(room) - len - 8.).max(8.);
        let panel = div()
            .id("color-picker")
            .absolute()
            .left(px(clamp(pick.pos.x, WIDTH, size.width)))
            .top(px(clamp(pick.pos.y, HEIGHT, size.height)))
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap(px(11.))
            .p(px(13.))
            .bg(hx(p.panel))
            .rounded(px(13.))
            .border_1()
            .border_color(hx(p.border))
            .shadow(vec![BoxShadow {
                color: hx(p.shadow),
                offset: point(px(0.), px(18.)),
                blur_radius: px(48.),
                spread_radius: px(0.),
                inset: false,
            }])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(label("Custom color", 12.5, 650., p.text))
            .child(square)
            .child(hue)
            .child(hex)
            .child(buttons)
            .with_animation(
                ElementId::NamedInteger("color-in".into(), pick.seq as u64),
                Animation::new(Duration::from_millis(120)).with_easing(ease_out),
                |el, t| el.opacity(t),
            );
        // The panel is inside the backdrop, so a drag that leaves it goes on.
        let backdrop = div()
            .id("color-backdrop")
            .size_full()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_color_picker(window, cx)))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    this.drag_color(ev.position, window, cx);
                } else if let Some(pick) = this.color_pick.as_mut() {
                    pick.drag = None;
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if let Some(pick) = this.color_pick.as_mut() {
                        pick.drag = None;
                    }
                }),
            )
            .child(panel);
        Some(layer(window, 3, backdrop))
    }
}
