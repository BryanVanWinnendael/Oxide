//! The hub's own preferences: `%APPDATA%\go-hub\settings.json`, the same
//! file and JSON as the Go build. Port of `internal/settings`.

use std::path::{Path, PathBuf};

/// The themes the hub accepts; anything else falls back to the default.
pub const THEMES: [&str; 3] = ["system", "nocturne", "daylight"];
pub const DEFAULT_THEME: &str = "nocturne";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub theme: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { theme: DEFAULT_THEME.into() }
    }
}

/// The hub's config folder: `GO_HUB_DATA_DIR` when set, else Go's
/// `os.UserConfigDir()/go-hub` (`%APPDATA%\go-hub` on Windows).
pub fn data_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("GO_HUB_DATA_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    user_config_dir().map(|d| d.join("go-hub"))
}

fn user_config_dir() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))
    }
}

/// Where the settings file lives, if a config folder exists.
pub fn settings_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("settings.json"))
}

/// Reads the saved theme, falling back to Nocturne.
pub fn load() -> Settings {
    settings_path().map(|p| load_from(&p)).unwrap_or_default()
}

/// Reads a settings file; a missing or broken file or an unknown theme gives
/// the default. Keys match case-insensitively, as Go's decoder does.
pub fn load_from(path: &Path) -> Settings {
    let mut s = Settings::default();
    let Ok(b) = std::fs::read(path) else { return s };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_slice::<serde_json::Value>(&b) else { return s };
    let theme = map.get("theme").or_else(|| map.iter().find(|(k, _)| k.eq_ignore_ascii_case("theme")).map(|(_, v)| v));
    if let Some(serde_json::Value::String(t)) = theme {
        if THEMES.contains(&t.as_str()) {
            s.theme = t.clone();
        }
    }
    s
}

/// Writes the theme choice; failures are ignored, as in Go.
pub fn save(theme: &str) {
    if let Some(p) = settings_path() {
        let _ = save_to(&p, theme);
    }
}

/// Writes `{"theme": ...}` indented with two spaces and a trailing newline.
pub fn save_to(path: &Path, theme: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut b = serde_json::to_vec_pretty(&serde_json::json!({ "theme": theme }))?;
    b.push(b'\n');
    std::fs::write(path, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_fallbacks() {
        let dir = std::env::temp_dir().join(format!("go-hub-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("go-hub").join("settings.json");
        assert_eq!(load_from(&path).theme, "nocturne");
        save_to(&path, "daylight").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\n  \"theme\": \"daylight\"\n}\n");
        assert_eq!(load_from(&path).theme, "daylight");
        std::fs::write(&path, r#"{"Theme":"system"}"#).unwrap();
        assert_eq!(load_from(&path).theme, "system");
        std::fs::write(&path, r#"{"theme":"neon"}"#).unwrap();
        assert_eq!(load_from(&path).theme, "nocturne");
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(load_from(&path).theme, "nocturne");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
