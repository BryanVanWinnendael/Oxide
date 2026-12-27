//! Palettes, accents and the chrome gradient. A port of the Go app's theme.go;
//! colors use MyGo's 8-bit RGBA model so mixes land on the same values.

use crate::core::{CustomTheme, LABEL_COLORS, Settings, is_custom_color};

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
        gpui::Rgba { r: c.r as f32 / 255.0, g: c.g as f32 / 255.0, b: c.b as f32 / 255.0, a: c.a as f32 / 255.0 }.into()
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientPoint {
    pub color: Color,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub bg: Color,
    pub side: Color,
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
    pub shadow: Color,
    pub overlay: Color,
    pub has_gradient: bool,
    pub gradient: Vec<GradientPoint>,
    pub gradient_alpha: f32,
    pub gradient_grain: f32,
    pub gradient_mode: String,
}

pub struct GradientPreset {
    pub name: &'static str,
    pub colors: [&'static str; 3],
}

pub const GRADIENT_PRESETS: [GradientPreset; 3] = [
    GradientPreset { name: "Dusk", colors: ["#6d5dfc", "#a855f7", "#c45f93"] },
    GradientPreset { name: "Tide", colors: ["#2f9fd8", "#1fb3a8", "#5fb56d"] },
    GradientPreset { name: "Bloom", colors: ["#b84f90", "#e2697e", "#d98b4f"] },
];

const CUSTOM_TINT_MIX: f32 = 0.45;
pub const DEFAULT_GRADIENT_ALPHA: f32 = 0.55;
const CHROME_TEXT_SCRIM: f32 = 0.30;
const BUILT_IN_GRADIENT_ALPHA: f32 = 0.46;
pub const MAX_THEME_GRADIENT_POINTS: usize = 3;
pub const MIN_THEME_GRADIENT_POINTS: usize = 1;
const GRADIENT_BITMAP_SIZE: f32 = 320.0;

pub struct AccentPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub hex: &'static str,
}

pub const ACCENT_PRESETS: [AccentPreset; 9] = [
    AccentPreset { id: "coral", name: "Coral", hex: "#ff7058" },
    AccentPreset { id: "ember", name: "Ember", hex: "#f59e0b" },
    AccentPreset { id: "mint", name: "Mint", hex: "#54d6a0" },
    AccentPreset { id: "emerald", name: "Emerald", hex: "#10b981" },
    AccentPreset { id: "sky", name: "Sky", hex: "#5ca8ff" },
    AccentPreset { id: "violet", name: "Violet", hex: "#a78bfa" },
    AccentPreset { id: "rose", name: "Rose", hex: "#f472b6" },
    AccentPreset { id: "lime", name: "Lime", hex: "#a8e063" },
    AccentPreset { id: "slate", name: "Slate", hex: "#a9afba" },
];

pub fn preset_accent(id: &str) -> Option<&'static str> {
    Some(match id {
        "nocturne" | "daylight" | "linen" => "coral",
        "slate" => "sky",
        "cocoa" => "ember",
        "dusk" => "violet",
        "tide" => "mint",
        "bloom" => "rose",
        _ => return None,
    })
}

#[allow(clippy::too_many_arguments)]
fn preset(
    id: &str, name: &str, dark: bool, c: [&str; 9], border: (u8, u8, u8, f32), shadow: (u8, u8, u8, f32),
    overlay: (u8, u8, u8, f32), gradient: &[(&str, f32, f32)],
) -> Palette {
    let h = Color::hex;
    Palette {
        id: id.into(),
        name: name.into(),
        dark,
        bg: h(c[0]),
        side: h(c[1]),
        panel: h(c[2]),
        field: h(c[3]),
        hover: h(c[4]),
        border: Color::rgba(border.0, border.1, border.2, border.3),
        text: h(c[5]),
        muted: h(c[6]),
        accent: Color::TRANSPARENT,
        good: h(c[7]),
        warn: h(c[8]),
        bad: Color::TRANSPARENT,
        shadow: Color::rgba(shadow.0, shadow.1, shadow.2, shadow.3),
        overlay: Color::rgba(overlay.0, overlay.1, overlay.2, overlay.3),
        has_gradient: !gradient.is_empty(),
        gradient: gradient.iter().map(|&(c, x, y)| GradientPoint { color: h(c), x, y }).collect(),
        gradient_alpha: if gradient.is_empty() { 0.0 } else { BUILT_IN_GRADIENT_ALPHA },
        gradient_grain: 0.0,
        gradient_mode: String::new(),
    }
}

pub fn theme_presets() -> Vec<Palette> {
    let mut v = vec![
        preset("nocturne", "Dark", true,
            ["#0b0b0b", "#111111", "#161616", "#1d1d1d", "#242424", "#f4f4f6", "#8a8f9f", "#59d39b", "#f2b35d"],
            (255, 255, 255, 0.075), (0, 0, 0, 0.34), (4, 5, 8, 0.62), &[]),
        preset("daylight", "Light", false,
            ["#e9ebef", "#f6f7f9", "#ffffff", "#f2f3f6", "#e9ebef", "#1a1c22", "#5d6472", "#159664", "#c47b16"],
            (20, 24, 34, 0.12), (30, 34, 44, 0.16), (24, 28, 36, 0.35), &[]),
        preset("slate", "Slate", true,
            ["#0d1117", "#131922", "#19212b", "#222b36", "#2b3541", "#e8eef6", "#93a3b5", "#5fcf9c", "#e9bd6d"],
            (160, 190, 220, 0.10), (0, 0, 0, 0.38), (4, 8, 14, 0.66), &[]),
        preset("cocoa", "Cocoa", true,
            ["#110e0c", "#191512", "#221c18", "#2b241f", "#352d26", "#f6eee5", "#b3a08d", "#a7d18a", "#e9bc72"],
            (235, 205, 170, 0.09), (0, 0, 0, 0.4), (10, 6, 4, 0.66), &[]),
        preset("linen", "Linen", false,
            ["#ebe7df", "#f6f2ea", "#fffdf8", "#f2eee6", "#e9e4da", "#26221c", "#6d6456", "#2f7d58", "#a86d1e"],
            (70, 58, 42, 0.13), (60, 50, 36, 0.15), (42, 34, 24, 0.34), &[]),
        preset("dusk", "Dusk", true,
            ["#0b0a16", "#121029", "#171430", "#1f1a3b", "#272146", "#f1edff", "#a29cc4", "#70d6b6", "#f0c477"],
            (185, 175, 255, 0.10), (0, 0, 0, 0.42), (5, 4, 14, 0.68),
            &[("#6d5dfc", 0.12, 0.20), ("#a855f7", 0.50, 0.54), ("#c45f93", 0.86, 0.82)]),
        preset("tide", "Tide", true,
            ["#06151b", "#0a1f27", "#0e2932", "#14343f", "#1b414d", "#edf9fb", "#94b6c0", "#6bcf9a", "#e8c16c"],
            (150, 225, 235, 0.10), (0, 0, 0, 0.42), (3, 10, 14, 0.67),
            &[("#2f9fd8", 0.10, 0.18), ("#1fb3a8", 0.50, 0.56), ("#5fb56d", 0.88, 0.84)]),
        preset("bloom", "Bloom", true,
            ["#150c14", "#1d121c", "#251826", "#2f2031", "#3a293c", "#fdf0f7", "#b99eaf", "#90d4a3", "#f1bd73"],
            (255, 190, 220, 0.10), (0, 0, 0, 0.42), (12, 5, 11, 0.68),
            &[("#b84f90", 0.12, 0.20), ("#e2697e", 0.50, 0.55), ("#d98b4f", 0.88, 0.82)]),
    ];
    let bads = ["#ff6b70", "#d84a4f", "#f27b85", "#f08379", "#c04a45", "#ff8296", "#ff7f86", "#ff7d8d"];
    for (p, bad) in v.iter_mut().zip(bads) {
        p.bad = Color::hex(bad);
    }
    v
}

/// Over a material, push secondary text away from the middle of the scale.
pub fn vibrancy_palette(mut p: Palette) -> Palette {
    if p.dark {
        p.muted = p.muted.mix(Color::hex("#ffffff"), 0.42);
        p.border = p.text.alpha(0.14);
    } else {
        p.muted = p.muted.mix(Color::hex("#000000"), 0.32);
        p.border = p.text.alpha(0.13);
    }
    p
}

pub fn accent_color(id: &str) -> Color {
    let id = id.trim();
    if id.starts_with('#') {
        if let Some(c) = parse_theme_color(id) {
            return c;
        }
    }
    ACCENT_PRESETS.iter().find(|a| a.id == id).map(|a| Color::hex(a.hex)).unwrap_or(Color::hex("#ff7058"))
}

pub fn accent_label(id: &str) -> &'static str {
    ACCENT_PRESETS.iter().find(|a| a.id == id).map(|a| a.name).unwrap_or("Coral")
}

pub fn theme_by_id(id: &str) -> Palette {
    let all = theme_presets();
    all.iter().find(|p| p.id == id).cloned().unwrap_or_else(|| all[0].clone())
}

/// Applies a custom tint to its base palette.
pub fn custom_palette(ct: &CustomTheme) -> Palette {
    let base = theme_by_id(&ct.base);
    let mut p = base.clone();
    p.id = ct.id.clone();
    p.name = ct.name.trim().to_string();
    if p.name.is_empty() {
        p.name = "Custom theme".into();
    }
    p.bg = custom_chrome_color(&base, color_or(&ct.background, base.bg));
    p.side = p.bg;
    let surface = color_or(&ct.surface, Color::TRANSPARENT);
    if surface.a != 0 {
        p.panel = surface;
        p.field = p.panel.mix(p.text, 0.06);
        p.hover = p.panel.mix(p.text, 0.10);
        p.border = p.text.alpha(0.10);
    }
    p.has_gradient = false;
    p.gradient.clear();
    p.gradient_alpha = 0.0;
    p.gradient_grain = clamp01(ct.gradient_grain);
    p.gradient_mode = ct.gradient_mode.trim().to_string();
    if ct.gradient {
        let points = custom_gradient_points(ct);
        if points.len() >= MIN_THEME_GRADIENT_POINTS {
            p.has_gradient = true;
            p.gradient = points;
            p.gradient_alpha = custom_gradient_alpha(ct);
        }
    }
    let mut bgs = gradient_backdrops(&p);
    if surface.a != 0 {
        bgs.push(p.panel);
    }
    p.muted = readable_muted_against(&p, &bgs);
    match ct.text_color.trim() {
        "black" => p.text = Color::hex("#000000"),
        "white" => p.text = Color::hex("#ffffff"),
        _ => {}
    }
    if !ct.accent.is_empty() {
        p.accent = accent_color(&ct.accent);
        if !p.dark && ct.accent == "lime" {
            p.accent = Color::hex("#6d9e2f");
        }
    }
    p
}

/// Saved mesh points, or the two colors of the pre-mesh format.
pub fn custom_gradient_points(ct: &CustomTheme) -> Vec<GradientPoint> {
    let mut points = Vec::with_capacity(MAX_THEME_GRADIENT_POINTS);
    for cp in &ct.gradient_points {
        let c = color_or(&cp.color, Color::TRANSPARENT);
        if c.a == 0 {
            continue;
        }
        points.push(GradientPoint { color: c, x: clamp01(cp.x), y: clamp01(cp.y) });
        if points.len() == MAX_THEME_GRADIENT_POINTS {
            break;
        }
    }
    if points.is_empty() {
        let from = color_or(&ct.from, Color::TRANSPARENT);
        if from.a != 0 {
            points.push(GradientPoint { color: from, x: 0.18, y: 0.28 });
        }
        let to = color_or(&ct.to, Color::TRANSPARENT);
        if to.a != 0 {
            points.push(GradientPoint { color: to, x: 0.82, y: 0.72 });
        }
    }
    points
}

pub fn custom_gradient_alpha(ct: &CustomTheme) -> f32 {
    if ct.gradient_opacity <= 0.0 && ct.gradient_points.is_empty() {
        return DEFAULT_GRADIENT_ALPHA;
    }
    ct.gradient_opacity.clamp(0.0, 1.0)
}

pub fn custom_theme_problem(ct: &CustomTheme, accent: Color) -> Option<&'static str> {
    let mut p = custom_palette(ct);
    if accent.a != 0 {
        p.accent = accent;
    }
    p.muted = readable_muted(&p);
    for bg in gradient_backdrops(&p) {
        if contrast_ratio(p.text, bg) < 4.5 {
            return Some(
                "That theme leaves chrome text hard to read. Choose softer colors, more transparency, or a darker window tint.",
            );
        }
    }
    None
}

/// The worst-case chrome backgrounds for text.
pub fn gradient_backdrops(p: &Palette) -> Vec<Color> {
    if !p.has_gradient || p.gradient.len() < MIN_THEME_GRADIENT_POINTS {
        return vec![p.bg];
    }
    let mut bgs = vec![p.bg];
    for point in &p.gradient {
        let rendered = p.bg.mix(point.color, p.gradient_alpha);
        bgs.push(rendered);
        bgs.push(rendered.mix(p.bg, CHROME_TEXT_SCRIM));
    }
    bgs
}

/// The mesh rendered to a small premultiplied-free RGBA bitmap (straight
/// alpha, BGRA order for gpui's image pipeline when `bgra` is set).
pub fn render_gradient_bitmap(points: &[GradientPoint], alpha: f32, aspect: f32, bgra: bool) -> (u32, u32, Vec<u8>) {
    let aspect = aspect.clamp(0.25, 8.0);
    let (mut w, mut h) = (GRADIENT_BITMAP_SIZE as i32, (GRADIENT_BITMAP_SIZE / aspect).round() as i32);
    if aspect < 1.0 {
        w = (GRADIENT_BITMAP_SIZE * aspect).round() as i32;
        h = GRADIENT_BITMAP_SIZE as i32;
    }
    let (w, h) = (w.max(32) as usize, h.max(32) as usize);
    let a = alpha_byte(alpha);
    let mut px = vec![0u8; w * h * 4];
    let points = &points[..points.len().min(MAX_THEME_GRADIENT_POINTS)];
    for y in 0..h {
        let ny = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let nx = (x as f32 + 0.5) / w as f32;
            let (mut total, mut r, mut g, mut b) = (0f64, 0f64, 0f64, 0f64);
            for p in points {
                let dx = (nx - p.x) * aspect;
                let dy = ny - p.y;
                let weight = 1.0 / ((dx * dx + dy * dy) as f64 + 0.00001);
                total += weight;
                r += weight * p.color.r as f64;
                g += weight * p.color.g as f64;
                b += weight * p.color.b as f64;
            }
            if total == 0.0 {
                continue;
            }
            let (r, g, b) = ((r / total + 0.5) as u8, (g / total + 0.5) as u8, (b / total + 0.5) as u8);
            let i = (y * w + x) * 4;
            let (c0, c2) = if bgra { (b, r) } else { (r, b) };
            px[i] = c0;
            px[i + 1] = g;
            px[i + 2] = c2;
            px[i + 3] = a;
        }
    }
    (w as u32, h as u32, px)
}

/// A 128×128 tile of white noise with alpha carrying the grain.
pub fn grain_tile() -> Vec<u8> {
    const SIZE: usize = 128;
    let mut px = vec![0u8; SIZE * SIZE * 4];
    let mut seed: u32 = 0x2545f491;
    for i in 0..SIZE * SIZE {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        px[i * 4] = 255;
        px[i * 4 + 1] = 255;
        px[i * 4 + 2] = 255;
        px[i * 4 + 3] = (seed >> 24) as u8;
    }
    px
}

/// Hue in degrees, saturation and value in 0..1.
pub fn hsv_color(h: f32, s: f32, v: f32) -> Color {
    let mut h = h % 360.0;
    if h < 0.0 {
        h += 360.0;
    }
    let (s, v) = (clamp01(s), clamp01(v));
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color::rgb(((r + m) * 255.0 + 0.5) as u8, ((g + m) * 255.0 + 0.5) as u8, ((b + m) * 255.0 + 0.5) as u8)
}

/// Inverse of hsv_color: (hue degrees, saturation, value).
pub fn color_hsv(c: Color) -> (f32, f32, f32) {
    let (r, g, b) = (c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let mut h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    let s = if max == 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

pub fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

pub fn readable_muted(p: &Palette) -> Color {
    readable_muted_against(p, &gradient_backdrops(p))
}

pub fn readable_muted_against(p: &Palette, bgs: &[Color]) -> Color {
    if min_contrast(p.muted, bgs) >= 4.5 {
        return p.muted;
    }
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..12 {
        let mid = (lo + hi) / 2.0;
        if min_contrast(p.muted.mix(p.text, mid), bgs) >= 4.5 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    p.muted.mix(p.text, hi)
}

fn min_contrast(fg: Color, bgs: &[Color]) -> f64 {
    bgs.iter().map(|&bg| contrast_ratio(fg, bg)).fold(f64::MAX, f64::min)
}

pub fn contrast_ratio(a: Color, b: Color) -> f64 {
    let (mut la, mut lb) = (relative_luminance(a), relative_luminance(b));
    if la < lb {
        std::mem::swap(&mut la, &mut lb);
    }
    (la + 0.05) / (lb + 0.05)
}

pub fn custom_chrome_color(base: &Palette, tint: Color) -> Color {
    tint.mix(base.bg, CUSTOM_TINT_MIX)
}

pub fn color_or(s: &str, fallback: Color) -> Color {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || u32::from_str_radix(h, 16).is_err() {
        return fallback;
    }
    Color::hex(h)
}

/// Accepts #rgb, #rrggbb (hash optional) and rgb(r, g, b).
pub fn parse_theme_color(s: &str) -> Option<Color> {
    let s = s.trim().to_lowercase();
    if s.is_empty() {
        return None;
    }
    if s.starts_with("rgb") {
        let open = s.find('(')?;
        let end = s.rfind(')')?;
        if end <= open {
            return None;
        }
        let parts: Vec<&str> =
            s[open + 1..end].split(|c| c == ',' || c == ' ' || c == '\t').filter(|p| !p.is_empty()).collect();
        if parts.len() != 3 {
            return None;
        }
        let mut rgb = [0u8; 3];
        for (i, part) in parts.iter().enumerate() {
            let n: i32 = part.parse().ok()?;
            if !(0..=255).contains(&n) {
                return None;
            }
            rgb[i] = n as u8;
        }
        return Some(Color::rgb(rgb[0], rgb[1], rgb[2]));
    }
    let h = s.trim_start_matches('#');
    let h: String = match h.len() {
        3 => h.chars().flat_map(|c| [c, c]).collect(),
        6 => h.to_string(),
        _ => return None,
    };
    u32::from_str_radix(&h, 16).ok()?;
    Some(Color::hex(&h))
}

fn lime_fix(p: &mut Palette, accent_id: &str) {
    if !p.dark && accent_id == "lime" {
        p.accent = Color::hex("#6d9e2f");
    }
}

/// Follows the desktop for System, resolves custom themes and the accent.
pub fn resolve_palette(settings: &Settings, system_dark: bool, customs: &[CustomTheme]) -> Palette {
    let mut id = settings.theme.as_str();
    if id.is_empty() || id == "system" {
        id = if system_dark { "nocturne" } else { "daylight" };
    }
    let mut p;
    if let Some(ct) = customs.iter().find(|c| c.id == id) {
        p = custom_palette(ct);
        let accent = if ct.accent.is_empty() { settings.accent.as_str() } else { ct.accent.as_str() };
        p.accent = accent_color(accent);
        lime_fix(&mut p, accent);
    } else {
        p = theme_by_id(id);
        if let Some(accent) = preset_accent(id) {
            p.accent = accent_color(accent);
            lime_fix(&mut p, accent);
        } else if p.accent.a == 0 {
            p.accent = accent_color(&settings.accent);
            lime_fix(&mut p, &settings.accent);
        }
    }
    if p.has_gradient {
        p.muted = readable_muted(&p);
    }
    p
}

/// Dark or white text, whichever has more contrast on c.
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

/// Label hues stay the same in every theme so a card means the same thing in
/// light and dark.
pub fn label_color(key: &str) -> Color {
    Color::hex(match key {
        _ if is_custom_color(key) => key,
        "red" => "#e5534b",
        "orange" => "#ec8a3a",
        "yellow" => "#d9a92b",
        "green" => "#3aa76d",
        "teal" => "#2aa39f",
        "blue" => "#4a8cf0",
        "purple" => "#9670ec",
        "pink" => "#df63a3",
        _ => "#8b8f98",
    })
}

/// How a label keeps this color: the name of a built-in one when it is the
/// same color, so both count as one label, or else its hex.
pub fn label_key(c: Color) -> String {
    match LABEL_COLORS.into_iter().find(|key| label_color(key) == c) {
        Some(key) => key.into(),
        None => c.to_hex(),
    }
}

pub fn label_name(key: &str) -> String {
    if key.is_empty() {
        return "None".into();
    }
    if is_custom_color(key) {
        return key.to_uppercase();
    }
    let mut c = key.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_accent_is_coral() {
        let d = crate::core::default_data();
        let p = resolve_palette(&d.settings, true, &[]);
        assert_eq!(p.accent, Color::hex("#ff7058"));
        assert_eq!(p.bg, Color::hex("#0b0b0b"));
    }

    #[test]
    fn system_follows_desktop() {
        let s = Settings { theme: "system".into(), ..Default::default() };
        assert!(resolve_palette(&s, true, &[]).dark);
        assert!(!resolve_palette(&s, false, &[]).dark);
    }

    #[test]
    fn contrast_text_picks_readable() {
        assert_eq!(contrast_text(Color::hex("#ff7058")), Color::hex("#16171b"));
        assert_eq!(contrast_text(Color::hex("#1d1d1d")), Color::hex("#ffffff"));
    }

    #[test]
    fn parses_theme_colors() {
        assert_eq!(parse_theme_color("#abc"), Some(Color::hex("#aabbcc")));
        assert_eq!(parse_theme_color("rgb(1, 2, 3)"), Some(Color::rgb(1, 2, 3)));
        assert_eq!(parse_theme_color("ff7058"), Some(Color::hex("#ff7058")));
        assert_eq!(parse_theme_color("nope"), None);
    }

    #[test]
    fn label_keys_round_trip() {
        for key in LABEL_COLORS {
            assert_eq!(label_key(label_color(key)), key);
        }
        let own = label_key(Color::rgb(0x12, 0xab, 0x9f));
        assert_eq!(own, "#12ab9f");
        assert_eq!(label_color(&own), Color::rgb(0x12, 0xab, 0x9f));
        assert_eq!(label_name(&own), "#12AB9F");
    }

    #[test]
    fn hsv_round_trip() {
        let c = Color::hex("#5ca8ff");
        let (h, s, v) = color_hsv(c);
        let back = hsv_color(h, s, v);
        assert!((back.r as i32 - c.r as i32).abs() <= 1 && (back.b as i32 - c.b as i32).abs() <= 1);
    }
}
