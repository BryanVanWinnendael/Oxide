//! The hub's two palettes and their mapping onto the widget theme. A port of
//! the Go app's internal/theme/theme.go; colors use MyGo's 8-bit RGBA model
//! so mixes land on the same values. The hub has no accents, custom themes
//! or window materials: just Nocturne, Daylight and "system".

use gpui::{App, px, transparent_black};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

fn alpha_byte(a: f32) -> u8 {
    (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

impl Color {
    pub const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };

    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }
    pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
        Color { r, g, b, a: alpha_byte(a) }
    }
    /// Parses "#rrggbb" or "#rgb"; panics on bad input like MyGo's Hex.
    pub fn hex(s: &str) -> Color {
        parse_hex(s).unwrap_or_else(|| panic!("invalid color {s:?}"))
    }
    pub fn alpha(self, a: f32) -> Color {
        Color { a: alpha_byte(self.a as f32 / 255.0 * a), ..self }
    }
    /// The color t of the way from self to o.
    pub fn mix(self, o: Color, t: f32) -> Color {
        let t = t.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (a as f32 * (1.0 - t) + b as f32 * t + 0.5) as u8;
        Color { r: m(self.r, o.r), g: m(self.g, o.g), b: m(self.b, o.b), a: m(self.a, o.a) }
    }
    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl From<Color> for gpui::Hsla {
    fn from(c: Color) -> gpui::Hsla {
        gpui::Rgba::from(c).into()
    }
}
impl From<Color> for gpui::Rgba {
    fn from(c: Color) -> gpui::Rgba {
        gpui::Rgba { r: c.r as f32 / 255.0, g: c.g as f32 / 255.0, b: c.b as f32 / 255.0, a: c.a as f32 / 255.0 }
    }
}

fn hex_digit(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

fn parse_hex(s: &str) -> Option<Color> {
    let h = s.trim().trim_start_matches('#').as_bytes();
    let d: Vec<u8> = h.iter().map(|&c| hex_digit(c)).collect::<Option<_>>()?;
    match d.len() {
        3 => Some(Color::rgb(d[0] * 17, d[1] * 17, d[2] * 17)),
        4 => Some(Color { r: d[0] * 17, g: d[1] * 17, b: d[2] * 17, a: d[3] * 17 }),
        6 => Some(Color::rgb(d[0] << 4 | d[1], d[2] << 4 | d[3], d[4] << 4 | d[5])),
        8 => Some(Color { r: d[0] << 4 | d[1], g: d[2] << 4 | d[3], b: d[4] << 4 | d[5], a: d[6] << 4 | d[7] }),
        _ => None,
    }
}

/// The small set of colors the hub draws with. It follows the Nocturne
/// palette of Oxide Post and Oxide Mail so the suite reads as one family. Its own
/// accent is the theme's extreme: white on Nocturne, black on Daylight.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: bool,
    pub bg: Color,
    pub panel: Color,
    pub field: Color,
    pub hover: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub good: Color,
    pub warn: Color,
    pub bad: Color,
}

/// The saved theme choices, in the order the title-bar toggle shows them.
pub const THEME_CHOICES: [&str; 3] = ["system", "nocturne", "daylight"];
/// What a missing or unknown setting falls back to.
pub const DEFAULT_THEME: &str = "nocturne";

pub fn nocturne() -> Palette {
    let h = Color::hex;
    Palette {
        id: "nocturne",
        name: "Nocturne",
        dark: true,
        bg: h("#0b0b0b"),
        panel: h("#161616"),
        field: h("#1d1d1d"),
        hover: h("#242424"),
        border: Color::rgba(255, 255, 255, 0.075),
        text: h("#f4f4f6"),
        muted: h("#8a8f9f"),
        accent: h("#ffffff"),
        good: h("#59d39b"),
        warn: h("#f2b35d"),
        bad: h("#ff6b70"),
    }
}

pub fn daylight() -> Palette {
    let h = Color::hex;
    Palette {
        id: "daylight",
        name: "Daylight",
        dark: false,
        bg: h("#e9ebef"),
        panel: h("#ffffff"),
        field: h("#f2f3f6"),
        hover: h("#e9ebef"),
        border: Color::rgba(20, 24, 34, 0.12),
        text: h("#1a1c22"),
        muted: h("#5d6472"),
        accent: h("#000000"),
        good: h("#159664"),
        warn: h("#c47b16"),
        bad: h("#c73f45"),
    }
}

impl Palette {
    /// Moves the flat accent away from its extreme so a pure white or black
    /// face still reacts to hover and press.
    pub fn accent_state(&self, amount: f32) -> Color {
        let toward = if self.dark { Color::hex("#000000") } else { Color::hex("#ffffff") };
        self.accent.mix(toward, amount)
    }
}

/// Picks the app's palette. "system" (or anything unknown) follows the desktop.
pub fn resolve(id: &str, system_dark: bool) -> Palette {
    match id {
        "nocturne" => nocturne(),
        "daylight" => daylight(),
        _ if system_dark => nocturne(),
        _ => daylight(),
    }
}

/// The widget tokens a palette maps to (theme.go Apply onto ui.Theme).
#[derive(Clone, Debug, PartialEq)]
pub struct Tokens {
    pub dark: bool,
    pub background: Color,
    pub surface: Color,
    pub surface_hover: Color,
    pub surface_pressed: Color,
    pub border: Color,
    pub text: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub accent_text: Color,
    pub danger: Color,
    pub warning: Color,
    pub success: Color,
    pub selection: Color,
    pub focus: Color,
    pub inverse: Color,
    pub inverse_text: Color,
    pub scrollbar: Color,
    pub scrollbar_width: f32,
    pub radius: f32,
    pub spacing: f32,
    pub font: &'static str,
    pub font_size: f32,
}

pub fn apply(p: &Palette) -> Tokens {
    Tokens {
        dark: p.dark,
        background: p.bg,
        surface: p.field,
        surface_hover: p.hover,
        surface_pressed: p.hover.mix(p.text, 0.06),
        border: p.border,
        text: p.text,
        text_muted: p.muted,
        accent: p.accent,
        accent_hover: p.accent_state(0.10),
        accent_pressed: p.accent_state(0.20),
        accent_text: contrast_text(p.accent),
        danger: p.bad,
        warning: p.warn,
        success: p.good,
        selection: p.accent.alpha(0.28),
        focus: p.accent.alpha(0.7),
        inverse: p.text,
        inverse_text: p.bg,
        scrollbar: p.text.alpha(0.18),
        scrollbar_width: 8.0,
        radius: 8.0,
        spacing: 4.0,
        font: "Segoe UI",
        font_size: 13.0,
    }
}

/// Maps the palette onto gpui-component's theme, which colors the inputs and
/// scrollbars.
pub fn apply_component_theme(p: &Palette, cx: &mut App) {
    let t = apply(p);
    gpui_component::Theme::update(cx, |c| {
        c.font_family = t.font.into();
        c.font_size = px(t.font_size);
        c.radius = px(t.radius);
        // Root paints this under every window; the views paint their own
        // chrome, so a window material could show through.
        c.colors.background = transparent_black();
        c.tokens.background = transparent_black().into();
        c.colors.foreground = t.text.into();
        c.colors.caret = t.text.into();
        c.colors.selection = t.selection.into();
        c.colors.muted_foreground = t.text_muted.into();
        c.colors.border = t.border.into();
        c.colors.input = t.border.into();
        c.colors.ring = t.focus.into();
        c.colors.popover = p.panel.into();
        c.colors.popover_foreground = t.text.into();
        c.colors.scrollbar = Color::TRANSPARENT.into();
        c.colors.scrollbar_thumb = t.scrollbar.into();
        c.colors.scrollbar_thumb_hover = p.text.alpha(0.28).into();
    });
}

/// The ink that stays readable on c.
pub fn contrast_text(c: Color) -> Color {
    let l = relative_luminance(c);
    let dark = Color::hex("#16171b");
    let ld = relative_luminance(dark);
    let white_contrast = 1.05 / (l + 0.05);
    let dark_contrast = (l + 0.05) / (ld + 0.05);
    if dark_contrast >= white_contrast { dark } else { Color::hex("#ffffff") }
}

pub fn relative_luminance(c: Color) -> f64 {
    let ch = |v: u8| {
        let s = v as f64 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
}

/// Keeps a state color legible as small text: on light grounds it is
/// darkened toward the text color.
pub fn readable_ink(c: Color, p: &Palette) -> Color {
    if p.dark { c } else { c.mix(p.text, 0.38) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_picks_palette() {
        assert_eq!(resolve("nocturne", false).id, "nocturne");
        assert_eq!(resolve("daylight", true).id, "daylight");
        assert_eq!(resolve("system", true).id, "nocturne");
        assert_eq!(resolve("system", false).id, "daylight");
        assert_eq!(resolve("bogus", false).id, "daylight");
    }

    #[test]
    fn accent_is_the_extreme() {
        assert_eq!(nocturne().accent, Color::hex("#ffffff"));
        assert_eq!(daylight().accent, Color::hex("#000000"));
        assert_eq!(contrast_text(nocturne().accent), Color::hex("#16171b"));
        assert_eq!(contrast_text(daylight().accent), Color::hex("#ffffff"));
    }

    #[test]
    fn accent_state_moves_off_the_extreme() {
        let n = nocturne();
        assert_eq!(n.accent_state(0.10), Color::rgb(230, 230, 230));
        assert_eq!(daylight().accent_state(0.20), Color::rgb(51, 51, 51));
        let t = apply(&n);
        assert_eq!(t.accent_hover, n.accent_state(0.10));
        assert_eq!(t.inverse_text, n.bg);
        assert_eq!(t.font_size, 13.0);
    }

    #[test]
    fn readable_ink_darkens_only_on_light() {
        let n = nocturne();
        assert_eq!(readable_ink(n.warn, &n), n.warn);
        let d = daylight();
        assert_eq!(readable_ink(d.warn, &d), d.warn.mix(d.text, 0.38));
    }

    #[test]
    fn choices_resolve() {
        assert!(THEME_CHOICES.contains(&DEFAULT_THEME));
        for id in THEME_CHOICES {
            resolve(id, true);
        }
    }
}
