//! The hub's own preferences: `%APPDATA%\Oxide Hub\settings.json`, the same
//! JSON as the earlier Go build. Port of `internal/settings`.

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

/// The data folder's name under the user config folder.
const DIR_NAME: &str = "Oxide Hub";
/// Where the hub kept its data before it was renamed.
const LEGACY_DIR_NAME: &str = "go-hub";
const ENV_DATA_DIR: &str = "OXIDE_HUB_DATA_DIR";

fn env_data_dir() -> Option<PathBuf> {
    std::env::var_os(ENV_DATA_DIR).filter(|d| !d.is_empty()).map(PathBuf::from)
}

/// The hub's config folder: `OXIDE_HUB_DATA_DIR` when set, else
/// `%APPDATA%\Oxide Hub` on Windows (the user config folder elsewhere).
pub fn data_dir() -> Option<PathBuf> {
    env_data_dir().or_else(|| user_config_dir().map(|d| d.join(DIR_NAME)))
}

/// Copies the pre-rename data folder (`go-hub`) to the new one on first
/// start. The old folder is never changed; skipped when the data folder is
/// overridden. Errors are logged and otherwise ignored.
pub fn migrate_legacy_data() {
    if env_data_dir().is_some() {
        return;
    }
    if let Some(base) = user_config_dir() {
        if let Err(e) = migrate_from(&base.join(LEGACY_DIR_NAME), &base.join(DIR_NAME)) {
            eprintln!("oxide-hub: could not copy the old data folder: {e}");
        }
    }
}

/// Copies `old` to `new` when `new` does not exist yet and `old` does.
/// Returns whether anything was copied.
fn migrate_from(old: &Path, new: &Path) -> std::io::Result<bool> {
    if new.exists() || !old.is_dir() {
        return Ok(false);
    }
    copy_dir(old, new)?;
    Ok(true)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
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
        let dir = std::env::temp_dir().join(format!("oxide-hub-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("oxide-hub").join("settings.json");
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

    #[test]
    fn migrates_legacy_folder_once() {
        let base = std::env::temp_dir().join(format!("oxide-hub-test-{}", uuid::Uuid::new_v4()));
        let (old, new) = (base.join(LEGACY_DIR_NAME), base.join(DIR_NAME));
        // Nothing to copy.
        assert!(!migrate_from(&old, &new).unwrap());
        assert!(!new.exists());
        std::fs::create_dir_all(old.join("sub")).unwrap();
        std::fs::write(old.join("settings.json"), r#"{"theme":"daylight"}"#).unwrap();
        std::fs::write(old.join("sub").join("window-state.json"), "{}").unwrap();
        assert!(migrate_from(&old, &new).unwrap());
        assert_eq!(load_from(&new.join("settings.json")).theme, "daylight");
        assert_eq!(std::fs::read_to_string(new.join("sub").join("window-state.json")).unwrap(), "{}");
        // The old folder is left as it was.
        assert_eq!(std::fs::read_to_string(old.join("settings.json")).unwrap(), r#"{"theme":"daylight"}"#);
        // An existing new folder is never overwritten.
        std::fs::write(new.join("settings.json"), r#"{"theme":"system"}"#).unwrap();
        assert!(!migrate_from(&old, &new).unwrap());
        assert_eq!(load_from(&new.join("settings.json")).theme, "system");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
