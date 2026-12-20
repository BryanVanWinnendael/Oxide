//! The theme editor window (ui_theme_editor.go). It edits `State.editor`;
//! every change lands in the data at once, so the windows behind it preview
//! the theme live.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::*;
use gpui_component::Root;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;

use super::kit::*;
use super::menu::field_menu;
use super::{MainView, gfx, settings};
use crate::editor::{Editor, Target};
use crate::theme::{
    ACCENT_PRESETS, Color, GRADIENT_PRESETS, Palette, accent_color, clamp01, color_hsv, color_or, contrast_text, custom_palette,
    hsv_color, theme_by_id,
};

const WIDTH: f32 = 430.0;
const DOT: f32 = 10.0;
const SWATCH: f32 = 26.0;
const MONO: &str = "Cascadia Mono";

/// The parts a pointer can drag.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Drag {
    Square,
    Hue,
    Mesh(usize),
    Opacity,
    Grain,
}

impl Drag {
    fn slot(self) -> usize {
        match self {
            Drag::Square => 0,
            Drag::Hue => 1,
            Drag::Mesh(_) => 2,
            Drag::Opacity => 3,
            Drag::Grain => 4,
        }
    }
}

type Areas = Rc<RefCell<[Bounds<Pixels>; 5]>>;

/// Records where a control was laid out, for pointer math.
fn probe(areas: &Areas, slot: usize) -> impl IntoElement + use<> {
    let areas = areas.clone();
    canvas(move |b, _, _| areas.borrow_mut()[slot] = b, |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}

struct Fields {
    name: Entity<InputState>,
    hex: Entity<InputState>,
    surface: Entity<InputState>,
    accent: Entity<InputState>,
}

pub struct ThemeEditorView {
    main: Entity<MainView>,
    focus: FocusHandle,
    square_focus: FocusHandle,
    hue_focus: FocusHandle,
    mesh_focus: FocusHandle,
    fields: Fields,
    seen_seq: usize,
    drag: Option<Drag>,
    areas: Areas,
    material: String,
    _subs: Vec<Subscription>,
}

/// Ends the editing session: the draft is already in the data.
fn finish(main: &Entity<MainView>, cx: &mut App) {
    main.update(cx, |m, cx| {
        if m.editor.take().is_some() || m.s.editor.is_some() {
            m.s.close_editor();
        }
        cx.notify();
    });
}

impl ThemeEditorView {
    pub fn open(main: Entity<MainView>, cx: &mut App) {
        let min = size(px(390.), px(560.));
        let options = WindowOptions {
            window_bounds: Some(super::winstate::bounds("theme-picker", size(px(WIDTH), px(700.)), min, cx)),
            window_min_size: Some(min),
            titlebar: Some(TitlebarOptions { title: Some("Theme editor".into()), appears_transparent: true, ..Default::default() }),
            kind: WindowKind::Dialog,
            is_minimizable: true,
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let handle = window.window_handle();
            main.update(cx, |this, cx| {
                this.editor = Some(handle);
                cx.notify();
            });
            let view = cx.new(|cx| ThemeEditorView::new(main, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        })
        .detach_and_log_err(cx);
    }

    fn new(main: Entity<MainView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        super::winstate::track("theme-picker", window, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let surface_ph = main.read(cx).s.editor.as_ref().map(|e| theme_by_id(&e.draft.base).panel.to_hex()).unwrap_or_default();
        let mut field = |ph: String| cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        let fields = Fields {
            name: field("Name this theme".into()),
            hex: field("#6d5dfc or rgb(109, 93, 252)".into()),
            surface: field(surface_ph),
            accent: field("#ff7058".into()),
        };
        let mut subs = vec![cx.observe(&main, |_, _, cx| cx.notify())];
        let typed: [(&Entity<InputState>, fn(&mut Editor, String)); 4] = [
            (&fields.name, |ed, v| ed.draft.name = v),
            (&fields.hex, |ed, v| {
                ed.type_point_hex(v);
            }),
            (&fields.surface, |ed, v| {
                ed.type_surface_hex(v);
            }),
            (&fields.accent, |ed, v| {
                ed.type_accent_hex(v);
            }),
        ];
        for (e, apply) in typed {
            subs.push(cx.subscribe_in(e, window, move |this, st, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    let v = st.read(cx).value().to_string();
                    this.edit(cx, move |ed| apply(ed, v));
                }
            }));
        }
        let m = main.clone();
        window.on_window_should_close(cx, move |_, cx| {
            finish(&m, cx);
            true
        });
        ThemeEditorView {
            main,
            focus,
            square_focus: cx.focus_handle(),
            hue_focus: cx.focus_handle(),
            mesh_focus: cx.focus_handle(),
            fields,
            seen_seq: usize::MAX,
            drag: None,
            areas: Rc::default(),
            material: String::new(),
            _subs: subs,
        }
    }

    /// Changes the draft and previews it in every window.
    fn edit(&self, cx: &mut App, f: impl FnOnce(&mut Editor)) {
        self.main.update(cx, |m, cx| {
            m.s.edit(f);
            cx.notify();
        });
    }

    fn sync_fields(&mut self, ed: &Editor, window: &mut Window, cx: &mut Context<Self>) {
        if ed.inputs_seq == self.seen_seq {
            return;
        }
        self.seen_seq = ed.inputs_seq;
        for (e, v) in [
            (&self.fields.name, &ed.draft.name),
            (&self.fields.hex, &ed.hex),
            (&self.fields.surface, &ed.surface_hex),
            (&self.fields.accent, &ed.accent_hex),
        ] {
            if e.read(cx).value().as_ref() != v.as_str() {
                let v = v.clone();
                e.update(cx, |st, cx| st.set_value(v, window, cx));
            }
        }
    }

    /// Applies a pointer at `pos` to the part being dragged.
    fn drag_to(&mut self, pos: Point<Pixels>, p: &Palette, cx: &mut App) {
        let Some(drag) = self.drag else { return };
        let b = self.areas.borrow()[drag.slot()];
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let (x, y) = (f32::from(pos.x - b.origin.x), f32::from(pos.y - b.origin.y));
        let p = p.clone();
        match drag {
            Drag::Square => self.edit(cx, |ed| {
                let (hue, _, _) = color_hsv(ed.active_color(&p));
                ed.pick_hsv(hue, clamp01(x / w), 1.0 - clamp01(y / h));
            }),
            Drag::Hue => self.edit(cx, |ed| {
                let (_, s, v) = color_hsv(ed.active_color(&p));
                ed.pick_hsv(clamp01(x / w) * 360.0, s, v);
            }),
            Drag::Mesh(i) => self.edit(cx, |ed| {
                if let Some(pt) = ed.draft.gradient_points.get_mut(i) {
                    pt.x = clamp01(x / w);
                    pt.y = clamp01(y / h);
                }
            }),
            Drag::Opacity | Drag::Grain => {
                // The knob travels the track minus half a knob at each end.
                let v = clamp01((x - 10.0) / (w - 20.0).max(1.0));
                let v = (v * 100.0).round() / 100.0;
                self.edit(cx, |ed| {
                    if drag == Drag::Opacity {
                        ed.draft.gradient_opacity = v;
                    } else {
                        ed.draft.gradient_grain = v;
                    }
                });
            }
        }
    }

    fn press(&self, drag: Drag, p: &Palette, cx: &mut Context<Self>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        let p = p.clone();
        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
            let mut drag = drag;
            if let Drag::Mesh(_) = drag {
                let b = this.areas.borrow()[2];
                let (x, y) = (f32::from(ev.position.x - b.origin.x), f32::from(ev.position.y - b.origin.y));
                let near = this.main.read(cx).s.editor.as_ref().and_then(|ed| ed.nearest(x, y, f32::from(b.size.width), f32::from(b.size.height)));
                let Some(i) = near else { return };
                drag = Drag::Mesh(i);
                this.edit(cx, |ed| {
                    ed.target = Target::Gradient;
                    ed.point = i;
                    ed.sync_point_hex();
                });
            }
            match drag {
                Drag::Square => window.focus(&this.square_focus, cx),
                Drag::Hue => window.focus(&this.hue_focus, cx),
                Drag::Mesh(_) => window.focus(&this.mesh_focus, cx),
                _ => {}
            }
            this.drag = Some(drag);
            this.drag_to(ev.position, &p, cx);
            cx.stop_propagation();
            cx.notify();
        })
    }

    fn header(&self, p: &Palette, window: &Window, cx: &App) -> impl IntoElement + use<> {
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .px(px(10.))
            .gap(px(9.))
            .child(
                div()
                    .size(px(26.))
                    .rounded(px(8.))
                    .bg(hx(p.accent))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("palette", 14., contrast_text(p.accent))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(label("Theme editor", 12.5, 700., p.text))
                    .child(label("Changes apply live", 9., 400., p.muted)),
            )
            .child(div().id("editor-drag").flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .child(self.main.read(cx).window_controls(window))
    }

    fn section_header(title: &str, subtitle: &str, p: &Palette) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(label(title.to_string(), 11.5, 650., p.text))
            .child(para(subtitle.to_string(), 9.5, p.muted))
    }

    fn name_row(&self, p: &Palette, cx: &App) -> impl IntoElement + use<> {
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(label("Theme name", 10., 600., p.muted))
            .child(field_frame(p, 34., &self.fields.name, cx).child(Input::new(&self.fields.name).context_menu(field_menu(self.main.downgrade(), self.fields.name.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(12.))))
    }

    /// A segmented row of equal buttons.
    fn segments(
        &self,
        id: &'static str,
        items: &[(&'static str, &'static str)],
        selected: &str,
        p: &Palette,
        framed: bool,
        on: impl Fn(&mut Editor, &'static str) + Copy + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let hover = p.hover;
        let mut row = div().w_full().flex().flex_row().items_center();
        row = if framed {
            row.gap(px(4.)).p(px(3.)).rounded(px(10.)).bg(hx(p.field)).border_1().border_color(hx(p.border))
        } else {
            row.gap(px(6.))
        };
        for &(key, text) in items {
            let on_ = key == selected;
            let ring = if framed { p.border } else { p.accent };
            row = row.child(
                button_base(eid(id, key))
                    .flex_1()
                    .h(px(if framed { 28. } else { 30. }))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if on_ { hx(ring) } else { transparent_black() })
                    .when(on_, |b| b.bg(hx(p.panel)))
                    .when(!on_, |b| b.hover(move |s| s.bg(hx(hover))))
                    .child(label(text, 10.5, if on_ { 650. } else { 500. }, if on_ { p.text } else { p.muted }))
                    .on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |ed| on(ed, key)))),
            );
        }
        row
    }

    fn presets(&self, ed: &Editor, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut row = div().w_full().flex().flex_row().gap(px(7.));
        for (i, gp) in GRADIENT_PRESETS.iter().enumerate() {
            let preset = ed.preset_palette(gp, p);
            let selected = ed.preset_selected(gp);
            let ring = p.text.alpha(0.55);
            row = row.child(
                button_base(ElementId::NamedInteger("preset".into(), i as u64))
                    .relative()
                    .size(px(SWATCH))
                    .rounded_full()
                    .bg(hx(preset.bg))
                    .tooltip(tooltip(p, gp.name))
                    .children(gfx::chrome_fill(&preset, 1.0, SWATCH / 2.0))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .rounded_full()
                            .border_1()
                            .border_color(hx(if selected { ring } else { p.border }))
                            .hover(move |s| s.border_color(hx(ring))),
                    )
                    .when(selected, |b| {
                        b.child(div().absolute().top(px(-4.)).left(px(-4.)).size(px(SWATCH + 8.)).rounded_full().border_2().border_color(hx(p.accent)))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |ed| ed.apply_preset(&GRADIENT_PRESETS[i])))),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(label("Start from", 10., 600., p.muted).flex_1())
                    .child(label("Pick a look, then tune it", 9., 400., p.muted)),
            )
            .child(row)
    }

    /// The mesh map: dots show where each color lands in the window.
    fn mesh(&self, ed: &Editor, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut display = custom_palette(&ed.draft);
        if display.accent.a == 0 {
            display.accent = p.accent;
        }
        let mut el = div()
            .id("mesh")
            .track_focus(&self.mesh_focus)
            .relative()
            .w_full()
            .h(px(118.))
            .rounded(px(10.))
            .bg(hx(display.bg))
            .cursor(if matches!(self.drag, Some(Drag::Mesh(_))) { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
            .child(probe(&self.areas, 2))
            .children(gfx::chrome_fill(&display, 1.0, 10.0));
        for (i, g) in ed.draft.gradient_points.iter().enumerate() {
            let sel = i == ed.point;
            let r = DOT + if sel { 2. } else { 0. };
            let col = color_or(&g.color, p.accent);
            let x = relative(clamp01(g.x));
            let y = relative(clamp01(g.y));
            let ring = |d: f32, w: f32, c: Color| {
                div()
                    .absolute()
                    .left(px(-(r + d)))
                    .top(px(-(r + d)))
                    .size(px(2. * (r + d)))
                    .rounded_full()
                    .border(px(w))
                    .border_color(hx(c))
            };
            el = el.child(
                div()
                    .absolute()
                    .left(x)
                    .top(y)
                    .size_0()
                    .child(ring(2., 1., Color::rgba(0, 0, 0, 0.30)))
                    .child(ring(0., 2., Color::rgba(255, 255, 255, 0.92)).bg(hx(col)))
                    .when(sel, |d| d.child(ring(4., 1., Color::rgba(255, 255, 255, 0.40)))),
            );
        }
        el.child(div().absolute().top_0().left_0().size_full().rounded(px(10.)).border_1().border_color(hx(p.border)))
            .on_mouse_down(MouseButton::Left, self.press(Drag::Mesh(0), p, cx))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let (dx, dy) = match ev.keystroke.key.as_str() {
                    "left" => (-0.02, 0.0),
                    "right" => (0.02, 0.0),
                    "up" => (0.0, -0.02),
                    "down" => (0.0, 0.02),
                    _ => return,
                };
                this.edit(cx, |ed| ed.nudge(dx, dy));
                cx.stop_propagation();
            }))
    }

    fn chips(&self, ed: &Editor, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut row = div().w_full().flex().flex_row().items_center().gap(px(6.)).child(label("Colors", 9.5, 400., p.muted));
        for (i, g) in ed.draft.gradient_points.iter().enumerate() {
            let sel = i == ed.point;
            row = row.child(
                button_base(ElementId::NamedInteger("chip".into(), i as u64))
                    .size(px(24.))
                    .rounded_full()
                    .bg(hx(color_or(&g.color, p.bg)))
                    .border(px(if sel { 2. } else { 1. }))
                    .border_color(hx(if sel { p.text } else { p.border }))
                    .tooltip(tooltip(p, format!("Color {}", i + 1)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |ed| {
                            ed.target = Target::Gradient;
                            ed.point = i;
                            ed.sync_point_hex();
                        })
                    })),
            );
        }
        let step = |id: &'static str, ic: &'static str, tip: &'static str, on: bool| {
            button_base(id)
                .size(px(24.))
                .rounded(px(6.))
                .bg(hx(p.field))
                .border_1()
                .border_color(hx(p.border))
                .when(!on, |b| b.cursor_default())
                .tooltip(tooltip(p, tip))
                .child(icon(ic, 14., if on { p.text } else { p.muted.alpha(0.45) }))
        };
        let seed_p = p.clone();
        let accent = self.main.read(cx).s.data.settings.accent.clone();
        row.child(div().flex_1())
            .child(step("color-add", "plus", "Add color", ed.can_add()).on_click(cx.listener(move |this, _, _, cx| {
                let (p, accent) = (seed_p.clone(), accent.clone());
                this.edit(cx, move |ed| {
                    let seed = ed.seed_color(&p, &accent);
                    ed.add_point(seed);
                })
            })))
            .child(step("color-remove", "minus", "Remove color", ed.can_remove()).on_click(cx.listener(|this, _, _, cx| this.edit(cx, |ed| ed.remove_point()))))
    }

    /// The saturation/value square and the hue bar.
    fn color_field(&self, ed: &Editor, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (h, s, v) = color_hsv(ed.active_color(p));
        let hue = hx(hsv_color(h, 1.0, 1.0));
        let white = hx(Color::rgb(255, 255, 255));
        let black = hx(Color::rgb(0, 0, 0));
        let fill = || div().absolute().top_0().left_0().size_full();
        let square = div()
            .id("sv-square")
            .track_focus(&self.square_focus)
            .relative()
            .w_full()
            .h(px(116.))
            .rounded(px(10.))
            .overflow_hidden()
            .cursor(CursorStyle::Crosshair)
            .bg(linear_gradient(90., linear_color_stop(white, 0.), linear_color_stop(hue, 1.)))
            .child(probe(&self.areas, 0))
            .child(fill().rounded(px(10.)).bg(linear_gradient(180., linear_color_stop(black.opacity(0.), 0.), linear_color_stop(black, 1.))))
            .child(fill().rounded(px(10.)).border_1().border_color(hx(p.border)))
            .child(
                div().absolute().left(relative(clamp01(s))).top(relative(1. - clamp01(v))).size_0().child(
                    div()
                        .absolute()
                        .left(px(-9.))
                        .top(px(-9.))
                        .size(px(18.))
                        .rounded_full()
                        .border_1()
                        .border_color(hx(Color::rgba(0, 0, 0, 0.35)))
                        .child(div().size_full().rounded_full().border_2().border_color(white)),
                ),
            )
            .on_mouse_down(MouseButton::Left, self.press(Drag::Square, p, cx))
            .on_key_down({
                let p = p.clone();
                cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                    let (ds, dv) = match ev.keystroke.key.as_str() {
                        "left" => (-0.02, 0.0),
                        "right" => (0.02, 0.0),
                        "up" => (0.0, 0.02),
                        "down" => (0.0, -0.02),
                        _ => return,
                    };
                    let p = p.clone();
                    this.edit(cx, move |ed| {
                        let (h, s, v) = color_hsv(ed.active_color(&p));
                        ed.pick_hsv(h, clamp01(s + ds), clamp01(v + dv));
                    });
                    cx.stop_propagation();
                })
            });

        const HUES: [(u8, u8, u8); 7] = [(255, 0, 0), (255, 255, 0), (0, 255, 0), (0, 255, 255), (0, 0, 255), (255, 0, 255), (255, 0, 0)];
        let mut bands = div().absolute().top_0().left_0().size_full().flex().flex_row();
        for (i, w) in HUES.windows(2).enumerate() {
            let a = hx(Color::rgb(w[0].0, w[0].1, w[0].2));
            let b = hx(Color::rgb(w[1].0, w[1].1, w[1].2));
            let band = div().flex_1().h_full().bg(linear_gradient(90., linear_color_stop(a, 0.), linear_color_stop(b, 1.)));
            bands = bands.child(band.when(i == 0, |d| d.rounded_l(px(6.))).when(i == 5, |d| d.rounded_r(px(6.))));
        }
        let bar = div()
            .id("hue-bar")
            .track_focus(&self.hue_focus)
            .relative()
            .w_full()
            .h(px(12.))
            .rounded(px(6.))
            .overflow_hidden()
            .cursor(CursorStyle::Crosshair)
            .child(probe(&self.areas, 1))
            .child(bands)
            .child(fill().rounded(px(6.)).border_1().border_color(hx(p.border)))
            .child(
                div().absolute().top_0().left(relative(h / 360.)).h_full().w_0().child(
                    div()
                        .absolute()
                        .left(px(-2.5))
                        .top_0()
                        .w(px(5.))
                        .h_full()
                        .rounded(px(2.5))
                        .bg(white)
                        .border_1()
                        .border_color(hx(Color::rgba(0, 0, 0, 0.28))),
                ),
            )
            .on_mouse_down(MouseButton::Left, self.press(Drag::Hue, p, cx))
            .on_key_down({
                let p = p.clone();
                cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                    let dh = match ev.keystroke.key.as_str() {
                        "left" => -4.0,
                        "right" => 4.0,
                        _ => return,
                    };
                    let p = p.clone();
                    this.edit(cx, move |ed| {
                        let (h, s, v) = color_hsv(ed.active_color(&p));
                        ed.pick_hsv((h + dh).rem_euclid(360.0), s, v);
                    });
                    cx.stop_propagation();
                })
            });
        div().flex().flex_col().gap(px(9.)).child(square).child(bar)
    }

    fn hex_input(&self, field: &Entity<InputState>, caption: String, caption_w: f32, h: f32, p: &Palette, cx: &App) -> Div {
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(label(caption, 9.5, 400., p.muted).w(px(caption_w)).flex_none())
            .child(
                field_frame(p, h, field, cx)
                    .flex_1()
                    .font_family(MONO)
                    .child(Input::new(field).context_menu(field_menu(self.main.downgrade(), field.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(10.5))),
            )
    }

    /// A MyGo slider: a 6px track and a capsule knob that stays on it.
    fn slider(&self, drag: Drag, text: &'static str, value: f32, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let frac = clamp01(value);
        let (face, edge, lift) = if p.dark {
            (Color::rgb(224, 225, 225), 0.08, 0.3)
        } else {
            (Color::rgb(255, 255, 255), 0.08, 0.1)
        };
        let id: &'static str = if drag == Drag::Opacity { "slider-opacity" } else { "slider-grain" };
        let track = div()
            .id(id)
            .relative()
            .w_full()
            .h(px(20.))
            .px(px(10.))
            .cursor_pointer()
            .child(probe(&self.areas, drag.slot()))
            .child(div().absolute().top(px(7.)).left_0().right_0().h(px(6.)).rounded(px(3.)).bg(hx(p.border)))
            .child(
                div().relative().size_full().child(div().absolute().top(px(7.)).left(px(-10.)).h(px(6.)).w(px(10.)).rounded_l(px(3.)).bg(hx(p.accent))).child(
                    div().absolute().top(px(7.)).left_0().h(px(6.)).w(relative(frac)).bg(hx(p.accent)),
                ).child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .left(relative(frac))
                        .ml(px(-10.))
                        .w(px(20.))
                        .h(px(16.))
                        .rounded(px(8.))
                        .bg(hx(face))
                        .shadow(vec![
                            BoxShadow { color: hx(Color::rgba(0, 0, 0, edge)), offset: point(px(0.), px(0.5)), blur_radius: px(1.), spread_radius: px(0.), inset: false },
                            BoxShadow { color: hx(Color::rgba(0, 0, 0, lift)), offset: point(px(0.), px(1.5)), blur_radius: px(7.), spread_radius: px(0.), inset: false },
                        ]),
                ),
            )
            .on_mouse_down(MouseButton::Left, self.press(drag, p, cx));
        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(label(text, 10., 600., p.muted).flex_1())
                    .child(label(format!("{:.0}%", frac * 100.), 9.5, 400., p.muted).font_family(MONO)),
            )
            .child(track)
    }

    fn accent_row(&self, ed: &Editor, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut row = div().w_full().flex().flex_row().flex_wrap().gap(px(5.));
        for a in ACCENT_PRESETS.iter() {
            let col = if !p.dark && a.id == "lime" { Color::hex("#6d9e2f") } else { accent_color(a.id) };
            let sel = ed.draft.accent == a.id || ed.draft.accent.eq_ignore_ascii_case(&col.to_hex());
            let id = a.id;
            row = row.child(
                button_base(eid("accent", a.id))
                    .size(px(SWATCH))
                    .rounded_full()
                    .bg(hx(col))
                    .when(sel, |b| b.border_2().border_color(hx(p.text)).child(icon("check", 12., contrast_text(col))))
                    .tooltip(tooltip(p, a.name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |ed| {
                            ed.draft.accent = id.into();
                            ed.accent_hex = col.to_hex();
                            ed.inputs_seq += 1;
                        })
                    })),
            );
        }
        div().flex().flex_col().gap(px(8.)).child(row).child(self.hex_input(&self.fields.accent, "Hex".into(), 24., 30., p, cx))
    }

    fn surface_row(&self, ed: &Editor, p: &Palette, cx: &App) -> impl IntoElement + use<> {
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(label("Hex", 9.5, 400., p.muted).w(px(24.)).flex_none())
            .child(
                div()
                    .id("surface-swatch")
                    .size(px(20.))
                    .flex_none()
                    .rounded(px(5.))
                    .bg(hx(ed.surface()))
                    .border_1()
                    .border_color(hx(p.border))
                    .tooltip(tooltip(p, "Main view color")),
            )
            .child(
                field_frame(p, 28., &self.fields.surface, cx)
                    .flex_1()
                    .font_family(MONO)
                    .child(Input::new(&self.fields.surface).context_menu(field_menu(self.main.downgrade(), self.fields.surface.clone())).appearance(false).w_full().h_full().px(px(0.)).text_size(px(10.5))),
            )
    }

    fn colors(&self, ed: &Editor, p: &Palette, cx: &mut Context<Self>) -> Div {
        let target = match ed.target {
            Target::Gradient => "gradient",
            Target::Accent => "accent",
            Target::Surface => "surface",
        };
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(Self::section_header("Colors", "Choose a part of the theme, then pick its color.", p))
            .child(self.segments(
                "target",
                &[("gradient", "Background"), ("accent", "Accent"), ("surface", "Main view")],
                target,
                p,
                true,
                |ed, k| {
                    ed.target = match k {
                        "accent" => Target::Accent,
                        "surface" => Target::Surface,
                        _ => Target::Gradient,
                    }
                },
                cx,
            ));
        if ed.target == Target::Gradient {
            col = col.child(self.presets(ed, p, cx)).child(self.mesh(ed, p, cx)).child(self.chips(ed, p, cx));
        }
        col = col.child(self.color_field(ed, p, cx));
        match ed.target {
            Target::Gradient => {
                let i = if ed.point < ed.draft.gradient_points.len() { ed.point } else { 0 };
                if !ed.draft.gradient_points.is_empty() {
                    col = col.child(self.hex_input(&self.fields.hex, format!("Color {}", i + 1), 46., 28., p, cx));
                }
                col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .gap(px(12.))
                        .child(self.slider(Drag::Opacity, "Opacity", ed.draft.gradient_opacity, p, cx))
                        .child(self.slider(Drag::Grain, "Grain", ed.draft.gradient_grain, p, cx)),
                )
            }
            Target::Accent => col.child(self.accent_row(ed, p, cx)),
            Target::Surface => col.child(self.surface_row(ed, p, cx)),
        }
    }

    fn text_row(&self, ed: &Editor, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mode = if ed.draft.text_color.is_empty() { "auto" } else { ed.draft.text_color.as_str() };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(Self::section_header("Text", "Let the palette pick the text color, or force black or white.", p))
            .child(self.segments(
                "text-mode",
                &[("auto", "Auto"), ("black", "Black"), ("white", "White")],
                mode,
                p,
                false,
                |ed, k| ed.draft.text_color = k.into(),
                cx,
            ))
    }

    fn footer(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .w_full()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .px(px(18.))
            .py(px(12.))
            .bg(hx(p.bg))
            .border_t_1()
            .border_color(hx(p.border))
            .child(plain_button("editor-revert", p, "Revert", "refresh").on_click(cx.listener(|this, _, _, cx| {
                this.main.update(cx, |m, cx| {
                    m.s.editor_revert();
                    cx.notify();
                });
            })))
            .child(div().flex_1())
            .child(accent_button("editor-done", p, "Done", "check").on_click(cx.listener(|this, _, window, cx| {
                finish(&this.main, cx);
                window.remove_window();
            })))
    }
}

impl Render for ThemeEditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let material = self.main.read(cx).s.data.settings.material.clone();
        settings::apply_material(window, &mut self.material, &material);
        let (p, ed, chrome, fill, menu) = self.main.update(cx, |m, cx| {
            m.sync_theme(window, cx);
            let p = m.pal.clone();
            let (chrome, fill) = m.chrome(&p);
            let menu = (m.top_window() == 3).then(|| m.menu_layer(window, cx).map(|e| e.into_any_element())).flatten();
            (p, m.s.editor.clone(), chrome, fill, menu)
        });
        let Some(ed) = ed else {
            return div().id("editor-root").size_full().bg(chrome).into_any_element();
        };
        self.sync_fields(&ed, window, cx);

        let body = div()
            .pt(px(18.))
            .px(px(20.))
            .pb(px(26.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(self.name_row(&p, cx))
            .child(self.colors(&ed, &p, cx))
            .child(self.text_row(&ed, &p, cx));
        let header = self.header(&p, window, cx);
        let footer = self.footer(&p, cx);
        let drag_p = p.clone();
        div()
            .id("editor-root")
            .key_context("OxidePostThemeEditor")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome)
            .text_color(hx(p.text))
            .font_family("Segoe UI")
            .text_size(px(14.))
            .line_height(relative(1.3))
            .when(!window.is_maximized() && !window.is_fullscreen(), |d| d.pt(px(1.)))
            .when(matches!(self.drag, Some(Drag::Square | Drag::Hue)), |d| d.cursor(CursorStyle::Crosshair))
            .when(matches!(self.drag, Some(Drag::Mesh(_))), |d| d.cursor(CursorStyle::ClosedHand))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if this.drag.is_none() {
                    return;
                }
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.drag = None;
                    cx.notify();
                    return;
                }
                this.drag_to(ev.position, &drag_p, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .children(fill)
            .child(header)
            .child(div().id("editor-scroll").flex_1().min_h_0().child(body).overflow_y_scrollbar())
            .child(footer)
            .children(menu)
            .into_any_element()
    }
}
