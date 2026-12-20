//! The theme editor's draft (the Go version's theme_editor.go without the UI). Every
//! edit lands in the config at once, so the windows behind the editor preview
//! it.

use crate::core::{self, CustomGradientPoint, CustomTheme, custom_theme_by_id, is_preset_theme};
use crate::state::State;
use crate::theme::{
    self, Color, DEFAULT_GRADIENT_ALPHA, GradientPreset, MAX_THEME_GRADIENT_POINTS, MIN_THEME_GRADIENT_POINTS, Palette,
    accent_color, clamp01, color_or, custom_gradient_points, hsv_color, parse_theme_color, preset_gradient_points,
    preset_theme_points, theme_by_id,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Gradient,
    Accent,
    Surface,
}

#[derive(Clone)]
pub struct Editor {
    pub draft: CustomTheme,
    pub original: CustomTheme,
    pub index: Option<usize>,
    pub point: usize,
    pub target: Target,
    /// The hex fields. They follow the draft when it changes from elsewhere,
    /// never while the user types.
    pub hex: String,
    pub surface_hex: String,
    pub accent_hex: String,
    /// Bumped when the fields must be rewritten from the draft.
    pub inputs_seq: usize,
}

fn hex(c: Color) -> String {
    c.to_hex()
}

pub fn preset_points(gp: &GradientPreset) -> Vec<CustomGradientPoint> {
    preset_theme_points(gp)
}

fn normalized(name: &str) -> String {
    name.trim().to_lowercase()
}

impl State {
    fn next_theme_name(&self) -> String {
        let used: Vec<String> = self.config.custom_themes.iter().map(|t| normalized(&t.name)).collect();
        (1..)
            .map(|i| if i == 1 { "Custom theme".to_string() } else { format!("Custom theme {i}") })
            .find(|n| !used.contains(&normalized(n)))
            .unwrap()
    }

    /// Seeds a mesh from what is on screen: a gradient theme keeps its mesh,
    /// a solid one gets one point of its chrome color.
    fn default_points(p: &Palette, base: &str) -> Vec<CustomGradientPoint> {
        if !p.gradient.is_empty() {
            return p
                .gradient
                .iter()
                .take(MAX_THEME_GRADIENT_POINTS)
                .map(|g| CustomGradientPoint { color: hex(g.color), x: g.x, y: g.y })
                .collect();
        }
        let chrome = if p.bg.a == 0 { theme_by_id(base).bg } else { p.bg };
        vec![CustomGradientPoint { color: hex(chrome), x: 0.5, y: 0.5 }]
    }

    /// Opens the editor on a custom theme, or on a new one started from the
    /// palette `p` the user sees.
    pub fn open_editor(&mut self, id: Option<&str>, p: &Palette) {
        let mut ed;
        if let Some(ct) = id.and_then(|id| custom_theme_by_id(&self.config.custom_themes, id)).cloned() {
            let index = self.config.custom_themes.iter().position(|t| t.id == ct.id);
            ed = Editor::new(ct, index);
            ed.ensure(p, &self.config.theme.accent);
        } else {
            let mut base = self.config.theme.theme.clone();
            if let Some(existing) = custom_theme_by_id(&self.config.custom_themes, &base) {
                base = existing.base.clone();
            }
            if base.is_empty() || base == "system" {
                base = if p.id.is_empty() { "nocturne".into() } else { p.id.clone() };
            }
            if !is_preset_theme(&base) {
                base = "nocturne".into();
            }
            let chrome = if p.bg.a != 0 { p.bg } else { theme_by_id(&base).bg };
            let mut accent = p.accent;
            if accent.a == 0 {
                accent = theme::preset_accent(&base).map(accent_color).unwrap_or(Color::TRANSPARENT);
            }
            if accent.a == 0 {
                accent = accent_color(&self.config.theme.accent);
            }
            let draft = CustomTheme {
                id: core::new_id("theme"),
                name: self.next_theme_name(),
                base: base.clone(),
                background: hex(chrome),
                accent: hex(accent),
                gradient: true,
                gradient_opacity: DEFAULT_GRADIENT_ALPHA,
                gradient_mode: "auto".into(),
                text_color: "auto".into(),
                gradient_points: Self::default_points(p, &base),
                ..Default::default()
            };
            ed = Editor::new(draft, None);
        }
        ed.sync_legacy();
        ed.sync_inputs();
        self.editor = Some(ed);
        self.editor_changed();
        if let Some(ed) = &mut self.editor {
            ed.original = ed.draft.clone();
        }
    }

    /// Writes the draft back into the data, so every window previews it.
    pub fn editor_changed(&mut self) {
        let Some(ed) = &mut self.editor else { return };
        ed.sync_legacy();
        let themes = &mut self.config.custom_themes;
        match ed.index.filter(|&i| i < themes.len() && themes[i].id == ed.draft.id) {
            Some(i) => themes[i] = ed.draft.clone(),
            None => match themes.iter().position(|t| t.id == ed.draft.id) {
                Some(i) => {
                    ed.index = Some(i);
                    themes[i] = ed.draft.clone();
                }
                None => {
                    themes.push(ed.draft.clone());
                    ed.index = Some(themes.len() - 1);
                }
            },
        }
        self.config.theme.theme = ed.draft.id.clone();
    }

    pub fn close_editor(&mut self) {
        self.editor = None;
        self.save();
    }

    pub fn editor_revert(&mut self) {
        let Some(ed) = &mut self.editor else { return };
        ed.draft = ed.original.clone();
        ed.point = 0;
        ed.sync_inputs();
        self.editor_changed();
    }

    /// Applies `f` to the editor and previews the result.
    pub fn edit(&mut self, f: impl FnOnce(&mut Editor)) {
        if let Some(ed) = &mut self.editor {
            f(ed);
            self.editor_changed();
        }
    }
}

impl Editor {
    fn new(draft: CustomTheme, index: Option<usize>) -> Editor {
        Editor {
            original: draft.clone(),
            draft,
            index,
            point: 0,
            target: Target::Gradient,
            hex: String::new(),
            surface_hex: String::new(),
            accent_hex: String::new(),
            inputs_seq: 0,
        }
    }

    /// Converts an older theme to editable points (ensurePickerDraft).
    fn ensure(&mut self, p: &Palette, _accent: &str) {
        let mut pts: Vec<CustomGradientPoint> = custom_gradient_points(&self.draft)
            .iter()
            .map(|g| CustomGradientPoint { color: hex(g.color), x: g.x.clamp(0.0, 1.0), y: g.y.clamp(0.0, 1.0) })
            .collect();
        if pts.is_empty() {
            pts = State::default_points(p, &self.draft.base);
            pts.truncate(1);
        }
        self.draft.gradient = true;
        self.draft.gradient_points = pts;
        if self.draft.gradient_opacity <= 0.0 {
            self.draft.gradient_opacity = DEFAULT_GRADIENT_ALPHA;
        }
        if self.draft.gradient_mode.is_empty() {
            self.draft.gradient_mode = "auto".into();
        }
        if self.draft.text_color.is_empty() {
            self.draft.text_color = "auto".into();
        }
        if self.point >= self.draft.gradient_points.len() {
            self.point = 0;
        }
    }

    fn sync_legacy(&mut self) {
        let pts = &self.draft.gradient_points;
        if let Some(p) = pts.first() {
            self.draft.from = p.color.clone();
        }
        if let Some(p) = pts.get(1) {
            self.draft.to = p.color.clone();
        }
    }

    pub fn sync_inputs(&mut self) {
        self.sync_point_hex();
        self.surface_hex = self.draft.surface.trim().to_string();
        let a = &self.draft.accent;
        self.accent_hex = if !a.is_empty() && !a.starts_with('#') { hex(accent_color(a)) } else { a.clone() };
        self.inputs_seq += 1;
    }

    pub fn sync_point_hex(&mut self) {
        if let Some(p) = self.draft.gradient_points.get(self.point) {
            self.hex = p.color.clone();
        }
        self.inputs_seq += 1;
    }

    pub fn point_index(&mut self) -> Option<usize> {
        if self.point < self.draft.gradient_points.len() {
            return Some(self.point);
        }
        if self.draft.gradient_points.is_empty() {
            return None;
        }
        self.point = 0;
        Some(0)
    }

    pub fn accent(&self, p: &Palette) -> Color {
        if self.draft.accent.is_empty() { p.accent } else { accent_color(&self.draft.accent) }
    }

    pub fn surface(&self) -> Color {
        color_or(&self.draft.surface, theme_by_id(&self.draft.base).panel)
    }

    /// The color the square and hue bar edit.
    pub fn active_color(&self, p: &Palette) -> Color {
        match self.target {
            Target::Accent => self.accent(p),
            Target::Surface => self.surface(),
            Target::Gradient => self
                .draft
                .gradient_points
                .get(self.point)
                .map(|g| color_or(&g.color, p.accent))
                .unwrap_or(p.accent),
        }
    }

    /// Writes the picked color into the active part. Colors are opaque.
    pub fn set_active_color(&mut self, c: Color) {
        let h = hex(Color::rgb(c.r, c.g, c.b));
        match self.target {
            Target::Accent => {
                self.draft.accent = h.clone();
                self.accent_hex = h;
            }
            Target::Surface => {
                self.draft.surface = h.clone();
                self.surface_hex = h;
            }
            Target::Gradient => {
                if let Some(i) = self.point_index() {
                    self.draft.gradient_points[i].color = h.clone();
                    self.hex = h;
                }
            }
        }
        self.inputs_seq += 1;
    }

    pub fn seed_color(&self, p: &Palette, settings_accent: &str) -> Color {
        if !self.draft.accent.is_empty() {
            accent_color(&self.draft.accent)
        } else if p.accent.a != 0 {
            p.accent
        } else {
            accent_color(settings_accent)
        }
    }

    pub fn can_add(&self) -> bool {
        self.draft.gradient_points.len() < MAX_THEME_GRADIENT_POINTS
    }

    pub fn can_remove(&self) -> bool {
        self.draft.gradient_points.len() > MIN_THEME_GRADIENT_POINTS
    }

    pub fn add_point(&mut self, seed: Color) {
        if !self.can_add() {
            return;
        }
        let (x, y) = self.free_spot();
        self.draft.gradient_points.push(CustomGradientPoint { color: hex(seed), x, y });
        self.point = self.draft.gradient_points.len() - 1;
        self.sync_point_hex();
    }

    /// The candidate spot farthest from the points already placed.
    fn free_spot(&self) -> (f32, f32) {
        const CANDIDATES: [(f32, f32); 8] = [
            (0.50, 0.18),
            (0.82, 0.50),
            (0.50, 0.82),
            (0.18, 0.50),
            (0.78, 0.22),
            (0.22, 0.78),
            (0.78, 0.78),
            (0.22, 0.22),
        ];
        let mut best = CANDIDATES[0];
        let mut best_gap = -1.0;
        for c in CANDIDATES {
            let near = self
                .draft
                .gradient_points
                .iter()
                .map(|p| (c.0 - p.x).powi(2) + (c.1 - p.y).powi(2))
                .fold(2.0f32, f32::min);
            if near > best_gap {
                best_gap = near;
                best = c;
            }
        }
        best
    }

    pub fn remove_point(&mut self) {
        if !self.can_remove() {
            return;
        }
        let n = self.draft.gradient_points.len();
        let i = if self.point < n { self.point } else { n - 1 };
        self.draft.gradient_points.remove(i);
        if self.point >= self.draft.gradient_points.len() {
            self.point = self.draft.gradient_points.len() - 1;
        }
        self.sync_point_hex();
    }

    pub fn nudge(&mut self, dx: f32, dy: f32) {
        if let Some(i) = self.point_index() {
            let p = &mut self.draft.gradient_points[i];
            p.x = clamp01(p.x + dx);
            p.y = clamp01(p.y + dy);
        }
    }

    /// The point within 28px of (px, py) on a w×h canvas, nearest first.
    pub fn nearest(&self, px: f32, py: f32, w: f32, h: f32) -> Option<usize> {
        let mut best = None;
        let mut dist = 28.0 * 28.0;
        for (i, p) in self.draft.gradient_points.iter().enumerate() {
            let d = (px - p.x * w).powi(2) + (py - p.y * h).powi(2);
            if d <= dist {
                best = Some(i);
                dist = d;
            }
        }
        best
    }

    pub fn apply_preset(&mut self, gp: &GradientPreset) {
        self.draft.gradient = true;
        self.draft.gradient_points = preset_points(gp);
        self.draft.gradient_opacity = DEFAULT_GRADIENT_ALPHA;
        self.draft.gradient_grain = 0.0;
        self.point = 0;
        self.sync_point_hex();
    }

    pub fn preset_selected(&self, gp: &GradientPreset) -> bool {
        let want = preset_points(gp);
        let got = &self.draft.gradient_points;
        want.len() == got.len()
            && want
                .iter()
                .zip(got)
                .all(|(w, g)| w.color == g.color && (w.x - g.x).abs() <= 0.001 && (w.y - g.y).abs() <= 0.001)
    }

    /// The palette a preset swatch paints.
    pub fn preset_palette(&self, gp: &GradientPreset, p: &Palette) -> Palette {
        let mut out = p.clone();
        out.has_gradient = true;
        out.gradient_alpha = 1.0;
        out.gradient_grain = 0.0;
        out.gradient = preset_gradient_points(gp);
        out.bg = theme::custom_chrome_color(&theme_by_id(&self.draft.base), color_or(&self.draft.background, p.bg));
        out
    }

    /// Typed hex for the selected point; ignored until it parses.
    pub fn type_point_hex(&mut self, v: String) -> bool {
        self.hex = v;
        let Some(c) = parse_theme_color(&self.hex) else { return false };
        let Some(i) = self.point_index() else { return false };
        self.draft.gradient_points[i].color = hex(c);
        true
    }

    pub fn type_surface_hex(&mut self, v: String) -> bool {
        self.surface_hex = v;
        let raw = self.surface_hex.trim();
        if raw.is_empty() {
            self.draft.surface.clear();
            return true;
        }
        let Some(c) = parse_theme_color(raw) else { return false };
        self.draft.surface = hex(c);
        true
    }

    pub fn type_accent_hex(&mut self, v: String) -> bool {
        self.accent_hex = v;
        let raw = self.accent_hex.trim();
        if raw.is_empty() {
            self.draft.accent.clear();
            return true;
        }
        let Some(c) = parse_theme_color(raw) else { return false };
        self.draft.accent = hex(c);
        true
    }

    pub fn pick_hsv(&mut self, h: f32, s: f32, v: f32) {
        self.set_active_color(hsv_color(h, s, v));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::test_state;
    use crate::theme::GRADIENT_PRESETS;

    #[test]
    fn new_theme_starts_from_what_is_on_screen() {
        let mut s = test_state();
        let p = s.palette();
        s.open_editor(None, &p);
        let ed = s.editor.as_ref().unwrap();
        assert_eq!(ed.draft.name, "Custom theme");
        assert_eq!(ed.draft.gradient_points.len(), 1);
        assert_eq!(ed.draft.gradient_points[0].color, p.bg.to_hex());
        assert_eq!(s.config.theme.theme, ed.draft.id);
        assert_eq!(s.config.custom_themes.len(), 1);
        // Oxide Mail's default accent is carried into the new theme.
        assert_eq!(ed.draft.accent, "#2b3b79");
    }

    // TestThemePickerPresets: a preset fills the draft; tuning deselects it.
    #[test]
    fn preset_selection_follows_draft() {
        let mut s = test_state();
        let p = s.palette();
        s.open_editor(None, &p);
        let gp = &GRADIENT_PRESETS[1];
        s.edit(|ed| ed.apply_preset(gp));
        let ed = s.editor.as_ref().unwrap();
        assert!(ed.preset_selected(gp));
        assert_eq!(ed.draft.gradient_points, preset_points(gp));
        s.edit(|ed| ed.nudge(0.05, 0.05));
        assert!(!s.editor.as_ref().unwrap().preset_selected(gp));
    }

    // TestCustomThemeRoundTrip: edits reach the stored theme and resolve.
    #[test]
    fn custom_theme_round_trip() {
        let mut s = test_state();
        let p = s.palette();
        s.open_editor(None, &p);
        let id = s.editor.as_ref().unwrap().draft.id.clone();
        s.edit(|ed| ed.draft.gradient_points[0].color = "#ff0000".into());
        assert_eq!(s.config.custom_themes[0].gradient_points[0].color, "#ff0000");
        assert_eq!(s.palette().id, id);
    }

    // TestPickerSegmentedTargetsAndMeshPositions: each target edits its own part.
    #[test]
    fn targets_edit_their_own_part() {
        let mut s = test_state();
        let p = s.palette();
        s.open_editor(None, &p);
        s.edit(|ed| {
            ed.draft.gradient_points = vec![CustomGradientPoint { color: "#6d5dfc".into(), x: 0.5, y: 0.5 }];
            ed.target = Target::Accent;
            ed.set_active_color(Color::hex("#ff0000"));
            ed.target = Target::Surface;
            ed.set_active_color(Color::hex("#101010"));
        });
        let d = &s.editor.as_ref().unwrap().draft;
        assert_eq!((d.accent.as_str(), d.surface.as_str()), ("#ff0000", "#101010"));
        assert_eq!(d.gradient_points[0].color, "#6d5dfc");
    }

    #[test]
    fn edits_preview_and_revert_restores() {
        let mut s = test_state();
        let p = s.palette();
        s.open_editor(None, &p);
        s.edit(|ed| ed.apply_preset(&GRADIENT_PRESETS[1]));
        assert_eq!(s.config.custom_themes[0].gradient_points.len(), 3);
        assert!(s.editor.as_ref().unwrap().preset_selected(&GRADIENT_PRESETS[1]));
        s.edit(|ed| ed.remove_point());
        assert_eq!(s.config.custom_themes[0].gradient_points.len(), 2);
        s.editor_revert();
        assert_eq!(s.config.custom_themes[0].gradient_points.len(), 1);
    }

    #[test]
    fn points_stay_within_limits() {
        let mut s = test_state();
        let p = s.palette();
        s.open_editor(None, &p);
        let seed = Color::hex("#ff0000");
        s.edit(|ed| {
            ed.add_point(seed);
            ed.add_point(seed);
            ed.add_point(seed);
        });
        let ed = s.editor.as_ref().unwrap();
        assert_eq!(ed.draft.gradient_points.len(), 3);
        assert_eq!(ed.point, 2);
        // From a centered point the farthest candidates are the corners.
        let first = &ed.draft.gradient_points[1];
        assert!((first.x - 0.5).abs() > 0.25 && (first.y - 0.5).abs() > 0.25);
        s.edit(|ed| {
            ed.remove_point();
            ed.remove_point();
            ed.remove_point();
        });
        assert_eq!(s.editor.as_ref().unwrap().draft.gradient_points.len(), 1);
    }

    #[test]
    fn typed_hex_applies_only_when_valid() {
        let mut s = test_state();
        let p = s.palette();
        s.open_editor(None, &p);
        let ed = s.editor.as_mut().unwrap();
        assert!(!ed.type_point_hex("#12".into()));
        assert!(ed.type_point_hex("rgb(16, 32, 48)".into()));
        assert_eq!(ed.draft.gradient_points[0].color, "#102030");
        assert!(ed.type_accent_hex(String::new()));
        assert!(ed.draft.accent.is_empty());
    }

    #[test]
    fn editing_an_existing_theme_keeps_its_slot() {
        let mut s = test_state();
        let p = s.palette();
        s.open_editor(None, &p);
        let id = s.editor.as_ref().unwrap().draft.id.clone();
        s.close_editor();
        s.open_editor(Some(&id), &p);
        s.edit(|ed| ed.draft.name = "Renamed".into());
        assert_eq!(s.config.custom_themes.len(), 1);
        assert_eq!(s.config.custom_themes[0].name, "Renamed");
    }
}
