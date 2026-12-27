//! The JSON file on disk. Loading repairs what it reads; saving writes a temp
//! file and renames it over the old one.

use super::model::*;
use std::path::{Path, PathBuf};

pub struct Store {
    dir: PathBuf,
    file: PathBuf,
}

impl Store {
    /// The production store: `%APPDATA%\Oxide Board\oxideboard.json`.
    /// `OXIDE_BOARD_DATA_DIR` points it elsewhere.
    pub fn open() -> anyhow::Result<Store> {
        let dir = match std::env::var_os(DATA_DIR_ENV) {
            Some(d) => PathBuf::from(d),
            None => user_data_dir()?,
        };
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(DATA_FILE);
        Ok(Store { dir, file })
    }

    pub fn new(dir: impl Into<PathBuf>, file: impl Into<PathBuf>) -> Store {
        Store { dir: dir.into(), file: file.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Reads the data. A missing file gives the sample data; a broken file is
    /// copied to `oxideboard.json.broken` and the sample data is returned with the error.
    pub fn load(&self) -> (Data, Option<anyhow::Error>) {
        let bytes = match std::fs::read(&self.file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (default_data(), None),
            Err(e) => return (default_data(), Some(e.into())),
        };
        match serde_json::from_slice::<Data>(&bytes) {
            Ok(mut d) => {
                normalize(&mut d);
                (d, None)
            }
            Err(e) => {
                let mut broken = self.file.clone().into_os_string();
                broken.push(".broken");
                let _ = std::fs::write(broken, &bytes);
                (default_data(), Some(e.into()))
            }
        }
    }

    pub fn save(&self, d: &Data) -> anyhow::Result<()> {
        let text = to_json(d)?;
        let mut tmp = self.file.clone().into_os_string();
        tmp.push(".tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &self.file)?;
        Ok(())
    }
}

/// Pretty JSON with two-space indent, like Go's MarshalIndent.
pub fn to_json(d: &Data) -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(d)?)
}

const DATA_DIR_ENV: &str = "OXIDE_BOARD_DATA_DIR";
const DATA_FILE: &str = "oxideboard.json";
const APP_FOLDER: &str = "Oxide Board";
/// The folder and file name used before the app was renamed.
const LEGACY_APP_FOLDER: &str = "Go Board";
const LEGACY_DATA_FILE: &str = "goboard.json";

/// The parent of the per-app data folders (`%APPDATA%` or `~/.config`).
fn data_root() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return Some(PathBuf::from(appdata));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
}

fn user_data_dir() -> anyhow::Result<PathBuf> {
    match data_root() {
        Some(root) => Ok(root.join(APP_FOLDER)),
        None => anyhow::bail!("no user data directory"),
    }
}

/// Copies the data of the app's old name (`Go Board`) into the new folder on
/// first launch. The old folder is never changed. Does nothing when the data
/// folder is overridden, when the new folder already exists, or when there is
/// nothing to migrate; errors are logged and otherwise ignored.
pub fn migrate_legacy_data() {
    if std::env::var_os(DATA_DIR_ENV).is_some() {
        return;
    }
    let Some(root) = data_root() else { return };
    if let Err(e) = migrate_from(&root.join(LEGACY_APP_FOLDER), &root.join(APP_FOLDER)) {
        eprintln!("cannot migrate the old data folder: {e}");
    }
}

/// Copies `old` to `new` when only `old` exists, then gives the copied data
/// file its new name. Returns whether anything was copied.
fn migrate_from(old: &Path, new: &Path) -> std::io::Result<bool> {
    if new.exists() || !old.is_dir() {
        return Ok(false);
    }
    copy_dir(old, new)?;
    let legacy = new.join(LEGACY_DATA_FILE);
    let current = new.join(DATA_FILE);
    if legacy.is_file() && !current.exists() {
        std::fs::rename(legacy, current)?;
    }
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
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Repairs data read from disk or an import: fills defaults, drops unknown
/// labels and themes, and makes sure every workspace has a board.
pub fn normalize(d: &mut Data) {
    if d.workspaces.is_empty() {
        *d = default_data();
        return;
    }
    if d.settings.theme.is_empty() {
        d.settings = default_data().settings;
    }
    if d.settings.font_size <= 0.0 {
        d.settings.font_size = 14.0;
    }
    if d.settings.material.is_empty() {
        d.settings.material = if d.settings.acrylic { "acrylic" } else { "none" }.into();
    }
    d.version = 1;
    let customs = d.custom_themes.clone();
    for ws in &mut d.workspaces {
        if ws.id.is_empty() {
            ws.id = new_id("ws");
        }
        if ws.theme.is_empty() {
            ws.theme = d.settings.theme.clone();
        }
        if ws.material.is_empty() {
            ws.material = d.settings.material.clone();
        }
        if !valid_theme(&ws.theme, &customs) {
            ws.theme = "system".into();
        }
        if ws.boards.is_empty() {
            ws.boards = vec![Board::new("Board")];
        }
        for b in &mut ws.boards {
            if !valid_label(&b.color) {
                b.color.clear();
            }
            for col in &mut b.columns {
                if col.limit < 0 {
                    col.limit = 0;
                }
                if !valid_label(&col.rules.label) {
                    col.rules.label.clear();
                }
                col.rules.due_days = col.rules.due_days.map(|n| n.clamp(0, MAX_DUE_DAYS));
                for c in &mut col.cards {
                    if !valid_label(&c.label) {
                        c.label.clear();
                    }
                }
            }
            b.clean_links();
        }
        ws.fix_current();
    }
    if d.workspaces.iter().all(|w| w.id != d.active_workspace) {
        d.active_workspace = d.workspaces[0].id.clone();
    }
    // Settings mirrors the active workspace.
    if let Some(active) = d.workspace(&d.active_workspace).cloned() {
        d.settings.theme = active.theme.clone();
        d.settings.material = active.material.clone();
        d.settings.acrylic = active.material == "acrylic";
    }
}

/// Reads a backup file. An empty or unreadable backup is an error.
pub fn parse_backup(bytes: &[u8]) -> anyhow::Result<Data> {
    let mut d: Data =
        serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("this file is not a Oxide Board backup"))?;
    if d.workspaces.is_empty() {
        anyhow::bail!("this backup has no workspaces");
    }
    normalize(&mut d);
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_keeps_data() {
        let dir = std::env::temp_dir().join(format!("oxideboard-test-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let st = Store::new(&dir, dir.join("oxideboard.json"));
        let (d, err) = st.load();
        assert!(err.is_none());
        assert_eq!(d, default_data());
        st.save(&d).unwrap();
        let (back, err) = st.load();
        assert!(err.is_none());
        assert_eq!(back, d);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn reads_go_nulls_and_repairs() {
        let json = r#"{"version":0,"workspaces":[{"id":"w","name":"W","boards":[{"id":"b","name":"B","color":"neon","columns":[{"id":"c","name":"C","limit":-2,"rules":{"label":"neon","tags":null,"dueDays":-4},"cards":null},{"id":"c2","name":"D","rules":null,"cards":[{"id":"x","relations":[{"kind":"blockedBy","card":"y"},{"kind":"relates","card":"gone"},{"kind":"odd","card":"y"},{"kind":"relates","card":"x"}]},{"id":"y","relations":[{"kind":"blockedBy","card":"x"}]},{"id":"z","relations":null}]}]}],"activeBoard":"gone","theme":"nope"}],"activeWorkspace":"x","settings":{"theme":"","accent":"","compact":false,"fontSize":0,"acrylic":false}}"#;
        let mut d: Data = serde_json::from_str(json).unwrap();
        normalize(&mut d);
        let ws = &d.workspaces[0];
        assert_eq!(ws.theme, "system");
        assert_eq!(ws.active_board, "b");
        assert_eq!(ws.boards[0].color, "");
        assert_eq!(ws.boards[0].columns[0].limit, 0);
        assert_eq!(ws.boards[0].columns[0].rules, Rules { due_days: Some(0), ..Default::default() });
        assert!(ws.boards[0].columns[1].rules.is_empty());
        let links: Vec<_> = ws.boards[0].columns[1].cards.iter().map(|c| c.relations.len()).collect();
        assert_eq!(links, [1, 0, 0]);
        assert_eq!(d.active_workspace, "w");
        assert_eq!(d.settings.font_size, 14.0);
        assert_eq!(d.settings.accent, "coral");
    }

    #[test]
    fn empty_backup_is_rejected() {
        assert!(parse_backup(br#"{"workspaces":[]}"#).is_err());
        assert!(parse_backup(serde_json::to_string(&default_data()).unwrap().as_bytes()).is_ok());
    }

    #[test]
    fn migration_copies_old_folder_once() {
        let root = std::env::temp_dir().join(format!("oxideboard-migrate-{}", new_id("t")));
        let (old, new) = (root.join("Go Board"), root.join("Oxide Board"));
        std::fs::create_dir_all(old.join("sub")).unwrap();
        std::fs::write(old.join(LEGACY_DATA_FILE), "{}").unwrap();
        std::fs::write(old.join("window-state.json"), "[]").unwrap();
        std::fs::write(old.join("sub").join("x.txt"), "x").unwrap();

        assert!(migrate_from(&old, &new).unwrap());
        assert_eq!(std::fs::read_to_string(new.join(DATA_FILE)).unwrap(), "{}");
        assert!(!new.join(LEGACY_DATA_FILE).exists());
        assert_eq!(std::fs::read_to_string(new.join("window-state.json")).unwrap(), "[]");
        assert_eq!(std::fs::read_to_string(new.join("sub").join("x.txt")).unwrap(), "x");
        // The old folder is left as it was.
        assert_eq!(std::fs::read_to_string(old.join(LEGACY_DATA_FILE)).unwrap(), "{}");

        // Once the new folder exists, nothing is copied again.
        std::fs::write(new.join(DATA_FILE), "new").unwrap();
        assert!(!migrate_from(&old, &new).unwrap());
        assert_eq!(std::fs::read_to_string(new.join(DATA_FILE)).unwrap(), "new");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn migration_without_old_folder_does_nothing() {
        let root = std::env::temp_dir().join(format!("oxideboard-migrate-{}", new_id("t")));
        assert!(!migrate_from(&root.join("Go Board"), &root.join("Oxide Board")).unwrap());
        assert!(!root.join("Oxide Board").exists());
    }

    #[test]
    fn reads_real_file_without_loss() {
        // The user's file, when present, must survive a round trip (read only).
        let Some(appdata) = std::env::var_os("APPDATA") else { return };
        let path = PathBuf::from(appdata).join(APP_FOLDER).join(DATA_FILE);
        let Ok(bytes) = std::fs::read(&path) else { return };
        let d: Data = serde_json::from_slice(&bytes).expect("data file parses");
        let original: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let again: serde_json::Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
        // No debug print: this is the user's real data.
        assert!(original == again, "re-encoding changed the data file");
    }
}
