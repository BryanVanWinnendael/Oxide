//! The settings window (settings.go). It is its own window; `SettingsView` hosts it and every
//! part is built by `MainView`, so the two windows share one state.

use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::Root;
use gpui_component::scroll::ScrollableElement;

use super::kit::*;
use super::menu::{action, danger, separator};
use super::{Dismiss, MainView, gfx};
use crate::core::{self, custom_theme_by_id};
use crate::state::format_bytes;
use crate::theme::{self, Color, Palette, accent_color, contrast_text};

pub const SETTINGS_RAIL_DEFAULT_WIDTH: f32 = 194.0;
const SETTINGS_RAIL_MIN_WIDTH: f32 = 170.0;

pub struct MaterialOption {
    pub id: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
    pub icon: &'static str,
}

pub const MATERIAL_OPTIONS: [MaterialOption; 3] = [
    MaterialOption { id: "none", label: "None", desc: "Solid background, no desktop material.", icon: "dot" },
    MaterialOption { id: "acrylic", label: "Acrylic", desc: "Blurs what is behind the window.", icon: "layers" },
    MaterialOption { id: "mica", label: "Mica", desc: "Tints the window with the desktop wallpaper.", icon: "sparkles" },
];

fn material_by_id(id: &str) -> &'static MaterialOption {
    MATERIAL_OPTIONS.iter().find(|m| m.id == id).unwrap_or(&MATERIAL_OPTIONS[0])
}

pub fn version_label() -> String {
    format!("Oxide Mail {}", env!("CARGO_PKG_VERSION"))
}

/// The settings window's root view.
pub struct SettingsView {
    main: Entity<MainView>,
    focus: FocusHandle,
    material: String,
    _subs: Vec<Subscription>,
}

impl SettingsView {
    pub fn open(main: Entity<MainView>, cx: &mut App) {
        let min = size(px(760.), px(600.));
        let options = WindowOptions {
            window_bounds: Some(super::winstate::bounds("settings", size(px(920.), px(760.)), min, cx)),
            window_min_size: Some(min),
            titlebar: Some(TitlebarOptions { title: Some("Oxide Mail Settings".into()), appears_transparent: true, ..Default::default() }),
            kind: WindowKind::Dialog,
            is_minimizable: true,
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let handle = window.window_handle();
            main.update(cx, |this, cx| {
                this.settings = Some(handle);
                cx.notify();
            });
            let view = cx.new(|cx| SettingsView::new(main, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        })
        .detach_and_log_err(cx);
    }

    fn new(main: Entity<MainView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        super::winstate::track("settings", window, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let subs = vec![cx.observe(&main, |_, _, cx| cx.notify())];
        let m = main.clone();
        window.on_window_should_close(cx, move |_, cx| {
            m.update(cx, |this, cx| {
                this.settings = None;
                this.menu = None;
                this.material_open = false;
                this.settings_resizing = false;
                this.close_popovers();
                this.s.save();
                cx.notify();
            });
            true
        });
        SettingsView { main, focus, material: String::new(), _subs: subs }
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let material = self.main.read(cx).s.config.theme.material.clone();
        apply_material(window, &mut self.material, &material);
        let body = self.main.update(cx, |m, cx| m.settings_window(window, cx));
        let main = self.main.clone();
        div()
            .id("settings-root")
            .key_context("OxideMailSettings")
            .track_focus(&self.focus)
            .size_full()
            .on_action(move |_: &Dismiss, _, cx| {
                main.update(cx, |this, cx| {
                    if this.menu.is_some() {
                        this.menu = None;
                    } else if this.material_open {
                        this.material_open = false;
                    } else if this.s.confirm.is_some() {
                        this.s.confirm = None;
                    }
                    cx.notify();
                });
            })
            .child(body)
    }
}

/// Puts the workspace's material behind a window, once per change.
pub fn apply_material(window: &mut Window, applied: &mut String, material: &str) {
    if applied == material {
        return;
    }
    *applied = material.to_string();
    window.set_background_appearance(match material {
        "acrylic" => WindowBackgroundAppearance::Blurred,
        "mica" => WindowBackgroundAppearance::MicaBackdrop,
        _ => WindowBackgroundAppearance::Opaque,
    });
}

impl MainView {
    pub fn settings_title(&self) -> &'static str {
        match self.settings_tab.as_str() {
            "mail" => "Mail",
            "accounts" => "Accounts",
            "about" => "About",
            _ => "Appearance",
        }
    }

    /// Everything inside the settings window.
    pub fn settings_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.sync_theme(window, cx);
        let p = self.pal.clone();
        let top = self.top_window() == 2;
        let confirm = top.then(|| self.confirm_layer(window, cx)).flatten();
        let menu = top.then(|| self.menu_layer(window, cx)).flatten();
        let material_menu = self.material_popover(window, cx);
        let (chrome, fill) = self.chrome(&p);

        let header = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .pl(px(16.))
            .pr(px(12.))
            .gap(px(9.))
            .child(
                div()
                    .size(px(26.))
                    .rounded(px(8.))
                    .bg(hx(p.accent))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("settings", 14., contrast_text(p.accent))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(label("Settings", 12.5, 700., p.text))
                    .child(label("Oxide Mail", 9., 400., p.muted)),
            )
            .child(div().id("settings-drag").flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .child(self.window_controls(window));

        let rail_w = self.settings_w.max(SETTINGS_RAIL_MIN_WIDTH);
        let rail = div()
            .relative()
            .w(px(rail_w))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .pt(px(10.))
            .pr(px(8.))
            .pb(px(12.))
            .pl(px(10.))
            .gap(px(3.))
            .child(
                div()
                    .mt(px(12.))
                    .mx(px(8.))
                    .mb(px(6.))
                    .child(tracked("PREFERENCES", 9., 700., p.muted, 0.7)),
            )
            .child(self.rail_item("appearance", "Appearance", "palette", None, cx))
            .child(self.rail_item("mail", "Mail", "pen", None, cx))
            .child(self.rail_item("accounts", "Accounts", "user", Some(self.s.config.accounts.len()), cx))
            .child(self.rail_item("about", "About", "info", None, cx))
            .child(div().flex_1())
            .child(label(version_label(), 9., 400., p.muted).px(px(6.)))
            .child(
                div()
                    .id("settings-split")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-3.))
                    .w(px(6.))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.settings_resizing = true;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );

        let tab = self.settings_tab.clone();
        let page = match tab.as_str() {
            "mail" => self.settings_mail(window, cx).into_any_element(),
            "accounts" => self.render_settings_accounts(window, cx),
            "about" => self.settings_about(cx).into_any_element(),
            _ => self.settings_appearance(cx).into_any_element(),
        };
        let stage = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mr(px(4.))
                    .mb(px(4.))
                    .ml(px(4.))
                    .flex()
                    .flex_col()
                    .bg(hx(p.panel))
                    .rounded(px(18.))
                    .border_1()
                    .border_color(hx(p.border))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("settings-title")
                            .h(px(52.))
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .px(px(24.))
                            .border_b_1()
                            .border_color(hx(p.border))
                            .window_control_area(WindowControlArea::Drag)
                            .child(label(self.settings_title(), 15., 700., p.text)),
                    )
                    .child(
                        div()
                            .id("settings-scroll")
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(790.))
                                    .pt(px(22.))
                                    .px(px(24.))
                                    .pb(px(28.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(16.))
                                    .child(page)
                                    .with_animation(
                                        ElementId::Name(format!("settings-page:{tab}").into()),
                                        Animation::new(Duration::from_millis(150)).with_easing(ease_out),
                                        |el, t| el.opacity(t).mt(px(4. * (1. - t))),
                                    ),
                            )
                            .overflow_y_scrollbar(),
                    ),
            );

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome)
            .text_color(hx(p.text))
            .font_family("Segoe UI")
            .text_size(px(14.))
            .line_height(relative(1.3))
            .when(self.settings_resizing, |d| d.cursor(CursorStyle::ResizeLeftRight))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if this.settings_resizing {
                    let max = (f32::from(window.viewport_size().width) - 420.0).max(SETTINGS_RAIL_MIN_WIDTH);
                    this.settings_w = f32::from(ev.position.x).clamp(SETTINGS_RAIL_MIN_WIDTH, max);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.settings_resizing {
                        this.settings_resizing = false;
                        cx.notify();
                    }
                }),
            )
            .children(fill)
            .child(header)
            .child(div().flex_1().min_h_0().flex().flex_row().child(rail).child(stage))
            .children(material_menu)
            .children(confirm)
            .children(menu)
            .into_any_element()
    }

    fn rail_item(&self, tab: &'static str, text: &'static str, ic: &'static str, count: Option<usize>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let on = self.settings_tab == tab || (tab == "appearance" && !matches!(self.settings_tab.as_str(), "mail" | "accounts" | "about"));
        let hover = p.hover;
        button_base(eid("settings-tab", tab))
            .w_full()
            .h(px(36.))
            .px(px(10.))
            .gap(px(9.))
            .justify_start()
            .rounded(px(8.))
            .when(on, |d| d.bg(hx(p.accent.alpha(0.12))))
            .when(!on, |d| d.hover(move |s| s.bg(hx(hover))))
            .child(icon(ic, 15., if on { p.accent } else { p.muted }))
            .child(label(text, 12., if on { 650. } else { 500. }, p.text).flex_1())
            .when_some(count, |d, n| d.child(label(n.to_string(), 9.5, 400., p.muted).py(px(2.)).px(px(6.)).rounded(px(99.)).bg(hx(p.field))))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.material_open = false;
                this.settings_tab = tab.to_string();
                cx.notify();
            }))
    }

    fn settings_section(&self, title: &str, subtitle: &str) -> Div {
        let p = &self.pal;
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .mt(px(10.))
            .child(label(title.to_string(), 13., 680., p.text))
            .when(!subtitle.is_empty(), |d| d.child(para(subtitle.to_string(), 10.5, p.muted)))
    }

    fn note_row(&self, ic: &str, text: String, py: f32, px_: f32) -> Div {
        let p = &self.pal;
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .py(px(py))
            .px(px(px_))
            .gap(px(if py > 9.5 { 9. } else { 8. }))
            .rounded(px(10.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(p.border))
            .child(icon(ic, 14., p.muted).flex_none())
            .child(para(text, 10.5, p.muted).flex_1())
    }

    fn settings_appearance(&self, cx: &mut Context<Self>) -> Div {
        // Theme and material belong to the signed-in account.
        let name = self.s.acct.email.clone();
        let hint = if name.is_empty() {
            "Theme and window background belong to this account. Every account can look different.".to_string()
        } else {
            format!("Theme and window background belong to {name}. Every account can look different.")
        };

        let mut presets = div().grid().grid_cols(4).gap(px(10.));
        presets = presets.child(self.theme_card("nocturne", "Dark", theme::theme_by_id("nocturne"), cx));
        presets = presets.child(self.theme_card("daylight", "Light", theme::theme_by_id("daylight"), cx));
        let sys = theme::resolve_palette(
            &core::ThemeSettings { theme: "system".into(), ..Default::default() },
            self.s.system_dark,
            &self.s.config.custom_themes,
        );
        presets = presets.child(self.theme_card("system", "System", sys, cx));
        for tp in theme::theme_presets() {
            if tp.id == "nocturne" || tp.id == "daylight" {
                continue;
            }
            let (id, name) = (tp.id.clone(), tp.name.clone());
            presets = presets.child(self.theme_card(&id, &name, tp, cx));
        }

        let mut customs = div().grid().grid_cols(4).gap(px(10.));
        for ct in &self.s.config.custom_themes {
            customs = customs.child(self.theme_card(&ct.id, &ct.name, theme::custom_palette(ct), cx));
        }
        customs = customs.child(self.new_theme_card(cx));

        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.note_row("mail", hint, 10., 12.))
            .child(self.settings_section(
                "Theme",
                "Dark and Light are the defaults; System follows your desktop's light or dark mode.",
            ))
            .child(presets)
            .child(self.settings_section(
                "Custom themes",
                "Start from a built-in palette, then tint the window chrome, pick the rounded stage color, and paint a one-to-three-color background. Hex and rgb values work in the editor.",
            ))
            .child(customs)
            .child(self.settings_section(
                "Window background",
                "Use the desktop's material behind the main window's sidebar and title bar. The rounded stage stays solid.",
            ))
            .child(self.material_picker(cx))
    }

    fn card_frame(&self, id: ElementId, selected: bool) -> Stateful<Div> {
        let p = &self.pal;
        let hover_border = p.text.alpha(0.16);
        button_base(id)
            .flex_col()
            .items_start()
            .justify_start()
            .h(px(94.))
            .p(px(10.))
            .rounded(px(11.))
            .gap(px(7.))
            .bg(hx(p.field))
            .border_1()
            .border_color(hx(if selected { p.accent } else { p.border }))
            .when(!selected, |d| d.hover(move |s| s.border_color(hx(hover_border))))
    }

    fn theme_card(&self, id: &str, name: &str, mut display: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        if display.accent.a == 0 {
            display.accent = theme::preset_accent(id).map(accent_color).unwrap_or(p.accent);
        }
        let theme_id = self.s.config.theme.theme.as_str();
        let selected = theme_id == id || (theme_id.is_empty() && id == "system");
        let note = if display.has_gradient {
            "gradient"
        } else if id.starts_with("theme_") {
            "custom"
        } else if display.dark {
            "dark"
        } else {
            "light"
        };
        let art = div()
            .relative()
            .flex_1()
            .h(px(44.))
            .rounded(px(7.))
            .overflow_hidden()
            .border_1()
            .border_color(hx(p.border))
            .bg(hx(display.bg))
            .children(gfx::chrome_fill(&display, 1.0, 6.0))
            .child(
                div()
                    .absolute()
                    .top(px(5.))
                    .left(px(5.))
                    .w(relative(0.42))
                    .h(relative(0.70))
                    .rounded(px(5.))
                    .bg(hx(display.panel)),
            );
        let swatches = div()
            .w(px(44.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().w_full().h(px(18.)).rounded(px(4.)).bg(hx(display.field)))
            .child(div().w_full().h(px(18.)).rounded(px(4.)).bg(hx(display.accent)));
        let foot = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(label_trunc(name.to_string(), 10.8, 600., p.text).flex_1())
            .child(if selected {
                icon("check", 12., p.accent).into_any_element()
            } else {
                label(note, 8.5, 400., p.muted).into_any_element()
            });

        let tid = id.to_string();
        let rid = id.to_string();
        let tname = name.to_string();
        self.card_frame(eid("theme", id), selected)
            .child(div().w_full().flex().flex_row().gap(px(5.)).child(art).child(swatches))
            .child(foot)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.s.set_theme(&tid);
                cx.notify();
            }))
            .when(id != "system", |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        let custom = custom_theme_by_id(&this.s.config.custom_themes, &rid).is_some();
                        let mut items = vec![];
                        if custom {
                            let id = rid.clone();
                            items.push(action("Edit", "palette", move |this, _, cx| this.open_theme_editor(Some(id.clone()), cx)));
                            items.push(separator());
                        }
                        let id = rid.clone();
                        items.push(action("Duplicate", "copy", move |this, _, _| {
                            this.s.copy_theme(&id);
                        }));
                        if custom {
                            let id = rid.clone();
                            let name = tname.clone();
                            items.push(separator());
                            items.push(danger("Delete", "trash", move |this, _, _| {
                                let id = id.clone();
                                this.s.open_confirm(
                                    "Delete theme?",
                                    &format!(
                                        "\u{201c}{name}\u{201d} will be removed. Accounts using it switch back to System."
                                    ),
                                    move |s| s.delete_custom_theme(&id),
                                );
                            }));
                        }
                        this.material_open = false;
                        this.open_menu(items, ev.position);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            })
    }

    fn new_theme_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        self.card_frame("theme-new".into(), false)
            .child(
                div()
                    .w_full()
                    .h(px(44.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hx(p.bg.alpha(0.35)))
                    .border_1()
                    .border_color(hx(p.border))
                    .child(icon("plus", 18., p.accent)),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(label_trunc("New custom theme", 10.8, 600., p.text).flex_1())
                    .child(label("gradient", 8.5, 400., p.muted)),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_theme_editor(None, cx);
                cx.notify();
            }))
    }

    fn material_picker(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.pal;
        let current = material_by_id(&self.s.config.theme.material);
        let rotation = if self.material_open { 1.0 } else { 0.0 };
        let hover = p.hover;
        let trigger = button_base("material-select")
            .relative()
            .h(px(32.))
            .px(px(10.))
            .gap(px(8.))
            .min_w(px(172.))
            .rounded(px(8.))
            .bg(hx(p.panel))
            .border_1()
            .border_color(hx(p.border))
            .hover(move |s| s.bg(hx(hover)))
            .child(measure(&self.rects, "material-select"))
            .child(icon(current.icon, 14., p.muted))
            .child(label(current.label, 10.5, 600., p.text).flex_1())
            .child(
                icon("chevron-down", 12., p.muted).with_animation(
                    ElementId::Name(format!("material-chevron-{}", self.material_open).into()),
                    Animation::new(Duration::from_millis(160)).with_easing(ease_out),
                    move |svg, t| {
                        let a = if rotation > 0.5 { t } else { 1.0 - t };
                        svg.with_transformation(Transformation::rotate(radians(a * std::f32::consts::PI)))
                    },
                ),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_popovers();
                this.menu = None;
                this.material_open = !this.material_open;
                cx.notify();
            }));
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
                    .p(px(12.))
                    .gap(px(12.))
                    .rounded(px(12.))
                    .bg(hx(p.field))
                    .border_1()
                    .border_color(hx(p.border))
                    .child(
                        div()
                            .size(px(34.))
                            .flex_none()
                            .rounded(px(10.))
                            .bg(hx(p.accent.alpha(0.10)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(current.icon, 16., p.accent)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(label("Material", 11.5, 600., p.text))
                            .child(label_trunc(current.desc, 9.5, 400., p.muted).with_animation(
                                ElementId::Name(format!("material-desc:{}", current.id).into()),
                                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                                |el, t| el.opacity(t).mt(px(3. * (1. - t))),
                            )),
                    )
                    .child(trigger),
            )
            .child(label("Available on Windows 11 and macOS. Other systems keep the solid background.", 9.5, 400., p.muted))
    }

    fn material_popover(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.material_open {
            return None;
        }
        let anchor = *self.rects.borrow().get("material-select")?;
        let p = &self.pal;
        let panel_w = 300.0;
        let panel_h = 16.0 + 24.0 + 4.0 + 3.0 * 44.0 + 4.0 + 2.0;
        let win_h = f32::from(window.viewport_size().height);
        let below = f32::from(anchor.bottom()) + 6.0;
        let top = if below + panel_h > win_h - 8.0 { f32::from(anchor.top()) - 6.0 - panel_h } else { below };
        let left = (f32::from(anchor.right()) - panel_w).max(8.0);

        let mut rows = div().flex().flex_col().gap(px(2.));
        for m in &MATERIAL_OPTIONS {
            let active = self.s.config.theme.material == m.id
                || (m.id == "none" && !MATERIAL_OPTIONS.iter().any(|o| o.id == self.s.config.theme.material));
            let hover = p.hover;
            rows = rows.child(
                button_base(eid("material", m.id))
                    .w_full()
                    .h(px(44.))
                    .px(px(8.))
                    .gap(px(9.))
                    .justify_start()
                    .rounded(px(8.))
                    .when(active, |d| d.bg(hx(p.accent.alpha(0.10))))
                    .when(!active, |d| d.hover(move |s| s.bg(hx(hover))))
                    .child(
                        div()
                            .size(px(28.))
                            .flex_none()
                            .rounded(px(8.))
                            .bg(hx(if active { p.accent.alpha(0.14) } else { p.field }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(m.icon, 14., if active { p.accent } else { p.muted })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(label_trunc(m.label, 11.3, if active { 650. } else { 540. }, p.text))
                            .child(label_trunc(m.desc, 9.3, 400., p.muted)),
                    )
                    .when(active, |d| d.child(icon("check", 13., p.accent)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.material_open = false;
                        this.s.set_material(m.id);
                        cx.notify();
                    })),
            );
        }
        let panel = div()
            .id("material-menu")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(panel_w))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .bg(hx(p.panel))
            .rounded(px(13.))
            .border_1()
            .border_color(hx(p.border))
            .shadow(vec![BoxShadow {
                color: hx(Color::rgb(0, 0, 0).alpha(0.45)),
                offset: point(px(0.), px(18.)),
                blur_radius: px(48.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .child(
                div()
                    .w_full()
                    .h(px(24.))
                    .px(px(4.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(menu_heading("Window material", p).flex_1()),
            )
            .child(rows)
            .with_animation(
                "material-pop",
                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                |el, t| el.opacity(t).mt(px(-6. * (1. - t))),
            );
        let backdrop = div()
            .id("material-backdrop")
            .absolute()
            .size_full()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.material_open = false;
                    cx.notify();
                }),
            );
        Some(layer(window, 1, div().size_full().child(backdrop).child(panel)))
    }

    /// The Mail tab (settingsMail): signature, shared mailbox, debug.
    fn settings_mail(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.pal.clone();
        let signature = if self.s.acct.email.is_empty() {
            label("Connect an account to add a signature.", 11., 400., p.muted).into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(avatar(&self.s.display_name(), 24., &p))
                        .child(label_trunc(self.s.acct.email.clone(), 11.5, 600., p.text)),
                )
                .child(self.render_signature_editor(window, cx))
                .child(para("PNG, JPEG, GIF or WebP images, up to 500 KB each. They are sent inline with the message.", 9.5, p.muted))
                .into_any_element()
        };
        let shared = self.s.config.shared_mailbox;
        let debug = self.s.config.theme.debug;
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.settings_section(
                "Signature",
                "A rich signature for new messages, replies and forwards. Leave it empty to send without one.",
            ))
            .child(signature)
            .child(self.settings_section("Shared mailbox", "Aggregate mail from every logged-in account into one mailbox."))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(checkbox("shared-mailbox", &p, shared, "Enable shared mailbox").on_click(cx.listener(move |this, _, _, cx| {
                        this.s.set_shared_mailbox(!shared);
                        cx.notify();
                    })))
                    .child(para("When enabled, a \u{201c}Shared Mailbox\u{201d} entry appears in the sidebar.", 9.5, p.muted)),
            )
            .child(self.settings_section("Debug", "Developer tools for diagnosing rendering issues."))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        checkbox("debug-text", &p, debug, "Show 'View as text' button in the mail viewer").on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.s.set_debug(!debug);
                                cx.notify();
                            },
                        )),
                    )
                    .child(para(
                        "When enabled, a button appears next to Delete to toggle between the rendered HTML and the plain-text body.",
                        9.5,
                        p.muted,
                    )),
            )
    }

    fn settings_about(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.pal;
        let path_row = |title: &str, value: String, button: Stateful<Div>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(label(title.to_string(), 11., 600., p.text))
                        .child(label_trunc(value, 9.5, 400., p.muted).font_family("Consolas")),
                )
                .child(button)
        };
        let config = self.s.store.config_file().display().to_string();
        let cache = format!("{}  \u{b7}  {}", format_bytes(self.s.cache_size()), self.s.store.cache_file().display());
        let confirm_clear = self.s.confirm_clear_cache.then(|| {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .py(px(10.))
                .px(px(12.))
                .rounded(px(9.))
                .bg(hx(p.bad.alpha(0.09)))
                .border_1()
                .border_color(hx(p.bad.alpha(0.18)))
                .child(icon("alert", 14., p.bad))
                .child(
                    para("Clear cached mail from this device? Messages stay on the server and the cache rebuilds as mail loads.", 10.5, p.text)
                        .flex_1(),
                )
                .child(ghost_button("clear-cancel", p, "Cancel", "").on_click(cx.listener(|this, _, _, cx| {
                    this.s.confirm_clear_cache = false;
                    cx.notify();
                })))
                .child(plain_button("clear-confirm", p, "Delete", "trash").on_click(cx.listener(|this, _, _, cx| {
                    this.s.confirm_clear_cache = false;
                    this.s.clear_disk_cache();
                    cx.notify();
                })))
        });
        let hosts = format!("{}  \u{b7}  {}", self.s.acct.imap_host, self.s.acct.smtp_host);
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.settings_section("About", "A native desktop mail client built with GPUI."))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .size(px(42.))
                            .rounded(px(12.))
                            .bg(hx(p.accent))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("mail", 20., contrast_text(p.accent))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(label(version_label(), 12.5, 650., p.text))
                            .child(label("IMAP + SMTP, no sync service, credentials stay on this device.", 10., 400., p.muted)),
                    ),
            )
            .child(self.settings_section("Local storage", "Oxide Mail keeps its state on this device only."))
            .child(path_row(
                "Config file",
                config,
                plain_button("open-folder", p, "Open folder", "external").on_click(cx.listener(|this, _, _, cx| {
                    let dir = this.s.store.dir().to_path_buf();
                    cx.open_with_system(&dir);
                })),
            ))
            .child(path_row(
                "Mail cache",
                cache,
                plain_button("delete-cache", p, "Delete cache", "trash").on_click(cx.listener(|this, _, _, cx| {
                    this.s.confirm_clear_cache = true;
                    cx.notify();
                })),
            ))
            .children(confirm_clear)
            .child(self.settings_section("Account", ""))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(avatar(&self.s.display_name(), 34., p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(label_trunc(self.s.acct.email.clone(), 12., 600., p.text))
                            .child(label_trunc(hosts, 9.5, 400., p.muted).font_family("Consolas")),
                    ),
            )
    }
}