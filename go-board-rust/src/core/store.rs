//! The JSON file on disk. Loading repairs what it reads; saving writes a temp
//! file and renames it over the old one.

use super::model::*;
use std::path::{Path, PathBuf};

pub struct Store {
    dir: PathBuf,
    file: PathBuf,
}

impl Store {
    /// The production store: `%APPDATA%\Go Board\goboard.json`, the same file
    /// the Go build uses. `GO_BOARD_DATA_DIR` points it elsewhere.
    pub fn open() -> anyhow::Result<Store> {
        let dir = match std::env::var_os("GO_BOARD_DATA_DIR") {
            Some(d) => PathBuf::from(d),
            None => user_data_dir()?,
        };
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("goboard.json");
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
    /// copied to `goboard.json.broken` and the sample data is returned with the error.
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

fn user_data_dir() -> anyhow::Result<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return Ok(PathBuf::from(appdata).join("Go Board"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        return Ok(PathBuf::from(home).join(".config").join("Go Board"));
    }
    anyhow::bail!("no user data directory")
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
                for c in &mut col.cards {
                    if !valid_label(&c.label) {
                        c.label.clear();
                    }
                }
            }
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
        serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("this file is not a Go Board backup"))?;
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
        let dir = std::env::temp_dir().join(format!("goboard-test-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let st = Store::new(&dir, dir.join("goboard.json"));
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
        let json = r#"{"version":0,"workspaces":[{"id":"w","name":"W","boards":[{"id":"b","name":"B","color":"neon","columns":[{"id":"c","name":"C","limit":-2,"cards":null}]}],"activeBoard":"gone","theme":"nope"}],"activeWorkspace":"x","settings":{"theme":"","accent":"","compact":false,"fontSize":0,"acrylic":false}}"#;
        let mut d: Data = serde_json::from_str(json).unwrap();
        normalize(&mut d);
        let ws = &d.workspaces[0];
        assert_eq!(ws.theme, "system");
        assert_eq!(ws.active_board, "b");
        assert_eq!(ws.boards[0].color, "");
        assert_eq!(ws.boards[0].columns[0].limit, 0);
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
    fn reads_real_go_file_without_loss() {
        // The Go build's file, when present, must survive a round trip.
        let Some(appdata) = std::env::var_os("APPDATA") else { return };
        let path = PathBuf::from(appdata).join("Go Board").join("goboard.json");
        let Ok(bytes) = std::fs::read(&path) else { return };
        let d: Data = serde_json::from_slice(&bytes).expect("Go file parses");
        let original: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let again: serde_json::Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
        // No debug print: this is the user's real data.
        assert!(original == again, "re-encoding changed the Go file");
    }
}
