//! The JSON files on disk: `config.json` (accounts and appearance) and
//! `cache.json` (message lists). Loading repairs what it reads; saving writes
//! a temp file and renames it over the old one. Output is byte-compatible with
//! Go's `json.MarshalIndent(v, "", "  ")`.

use super::model::*;
use std::io;
use std::path::{Path, PathBuf};

/// The folder name under `%APPDATA%`.
pub const APP_DATA_DIR: &str = "Oxide Mail";
/// The folder the app used before it was renamed to Oxide Mail.
pub const LEGACY_DATA_DIR: &str = "Go Mail";
/// Environment overrides for the data files; any of them skips migration.
const DATA_ENV: [&str; 3] = ["OXIDE_MAIL_CONFIG", "OXIDE_MAIL_CACHE", "OXIDE_MAIL_LOGOS"];

/// Copies the pre-rename data folder (`%APPDATA%\Go Mail`) to the new one
/// once: only when the new folder does not exist yet and the old one does.
/// The old folder is never changed. Skipped when a data override is set;
/// errors are logged and otherwise ignored.
pub fn migrate_legacy_data() {
    if DATA_ENV.iter().any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty())) {
        return;
    }
    let Ok(new) = user_data_dir() else { return };
    let Some(parent) = new.parent() else { return };
    if let Err(e) = migrate_dir(&parent.join(LEGACY_DATA_DIR), &new) {
        eprintln!("migrate legacy data: {e}");
    }
}

/// Copies `old` to `new` recursively when `new` is missing and `old` exists.
/// Returns whether anything was copied.
fn migrate_dir(old: &Path, new: &Path) -> io::Result<bool> {
    if new.exists() || !old.is_dir() {
        return Ok(false);
    }
    copy_dir(old, new)?;
    Ok(true)
}

fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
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

pub struct Store {
    dir: PathBuf,
    config: PathBuf,
    cache: PathBuf,
}

impl Store {
    /// The production store: `%APPDATA%\Oxide Mail\config.json` and
    /// `cache.json`. `OXIDE_MAIL_CONFIG` and `OXIDE_MAIL_CACHE` point either
    /// file elsewhere.
    /// With `OXIDE_MAIL_CONFIG` set, the data folder (window state, logos) is
    /// that file's folder, so a test run leaves the real one alone.
    pub fn open() -> anyhow::Result<Store> {
        let config = std::env::var_os("OXIDE_MAIL_CONFIG").filter(|s| !s.is_empty()).map(PathBuf::from);
        let dir = match config.as_ref().and_then(|c| c.parent()).filter(|d| !d.as_os_str().is_empty()) {
            Some(d) => d.to_path_buf(),
            None => user_data_dir()?,
        };
        let cache = std::env::var_os("OXIDE_MAIL_CACHE").filter(|s| !s.is_empty()).map(PathBuf::from);
        Ok(Store {
            config: config.unwrap_or_else(|| dir.join("config.json")),
            cache: cache.unwrap_or_else(|| dir.join("cache.json")),
            dir,
        })
    }

    pub fn new(dir: impl Into<PathBuf>, config: impl Into<PathBuf>, cache: impl Into<PathBuf>) -> Store {
        Store { dir: dir.into(), config: config.into(), cache: cache.into() }
    }

    /// The app's data folder (window state, logos, crash log live here).
    pub fn dir(&self) -> &Path {
        &self.dir
    }
    pub fn config_file(&self) -> &Path {
        &self.config
    }
    pub fn cache_file(&self) -> &Path {
        &self.cache
    }

    /// Where sender logos are cached; `OXIDE_MAIL_LOGOS` overrides it.
    pub fn logos_dir(&self) -> PathBuf {
        match std::env::var_os("OXIDE_MAIL_LOGOS").filter(|s| !s.is_empty()) {
            Some(d) => PathBuf::from(d),
            None => self.dir.join("logos"),
        }
    }

    pub fn crash_log(&self) -> PathBuf {
        self.dir.join("crash.log")
    }

    /// Reads the config as stored: passwords stay encrypted (see
    /// [`Config::decrypt_passwords`]). A missing file gives the defaults; a
    /// broken one is copied to `config.json.broken` and the defaults are
    /// returned with the error.
    pub fn load(&self) -> (Config, Option<anyhow::Error>) {
        let bytes = match std::fs::read(&self.config) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (default_config(), None),
            Err(e) => return (default_config(), Some(e.into())),
        };
        match serde_json::from_slice::<Config>(&bytes) {
            Ok(mut c) => {
                normalize(&mut c);
                (c, None)
            }
            Err(e) => {
                let mut broken = self.config.clone().into_os_string();
                broken.push(".broken");
                let _ = std::fs::write(broken, &bytes);
                (default_config(), Some(e.into()))
            }
        }
    }

    /// Writes the config as given. Use [`Config::for_disk`] first so
    /// passwords are encrypted, as Go's saveConfig does.
    pub fn save(&self, c: &Config) -> anyhow::Result<()> {
        write_atomic(&self.config, to_json(c)?.as_bytes())
    }

    /// Reads the message cache; anything unreadable is an empty cache.
    pub fn load_cache(&self) -> CacheFile {
        std::fs::read(&self.cache).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save_cache(&self, c: &CacheFile) -> anyhow::Result<()> {
        write_atomic(&self.cache, to_json(c)?.as_bytes())
    }

    pub fn clear_cache(&self) {
        let _ = std::fs::remove_file(&self.cache);
    }

    /// The size of `cache.json` in bytes, zero when missing.
    pub fn cache_size(&self) -> u64 {
        std::fs::metadata(&self.cache).map(|m| m.len()).unwrap_or(0)
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.to_path_buf().into_os_string();
    tmp.push(".tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Go's MarshalIndent output: two-space indent, and `<`, `>`, `&`, U+2028
/// and U+2029 escaped as `<` and so on (Go's HTML-safe escaping).
pub fn to_json<T: serde::Serialize>(v: &T) -> anyhow::Result<String> {
    let mut out = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut out, GoFormatter::default());
    v.serialize(&mut ser)?;
    Ok(String::from_utf8(out)?)
}

#[derive(Default)]
struct GoFormatter<'a>(serde_json::ser::PrettyFormatter<'a>);

impl serde_json::ser::Formatter for GoFormatter<'_> {
    fn write_string_fragment<W: ?Sized + io::Write>(&mut self, w: &mut W, fragment: &str) -> io::Result<()> {
        let mut start = 0;
        for (i, ch) in fragment.char_indices() {
            let esc = match ch {
                '<' => "\\u003c",
                '>' => "\\u003e",
                '&' => "\\u0026",
                '\u{2028}' => "\\u2028",
                '\u{2029}' => "\\u2029",
                _ => continue,
            };
            w.write_all(fragment[start..i].as_bytes())?;
            w.write_all(esc.as_bytes())?;
            start = i + ch.len_utf8();
        }
        w.write_all(fragment[start..].as_bytes())
    }
    fn begin_array<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_array(w)
    }
    fn end_array<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array(w)
    }
    fn begin_array_value<W: ?Sized + io::Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_array_value(w, first)
    }
    fn end_array_value<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array_value(w)
    }
    fn begin_object<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object(w)
    }
    fn end_object<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object(w)
    }
    fn begin_object_key<W: ?Sized + io::Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_object_key(w, first)
    }
    fn begin_object_value<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object_value(w)
    }
    fn end_object_value<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object_value(w)
    }
}

fn user_data_dir() -> anyhow::Result<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return Ok(PathBuf::from(appdata).join(APP_DATA_DIR));
    }
    if let Some(home) = std::env::var_os("HOME") {
        return Ok(PathBuf::from(home).join(".config").join(APP_DATA_DIR));
    }
    anyhow::bail!("no user data directory")
}

/// Repairs a config read from disk, as Go's loadConfig does: migrates the
/// single-account format and canvas signatures, clamps the active index,
/// lifts the active account's theme into `theme`, and fills theme defaults.
pub fn normalize(c: &mut Config) {
    if c.accounts.is_empty() && !c.account.email.is_empty() {
        c.accounts = vec![c.account.clone()];
        c.active = 0;
    }
    c.account = Account::default();
    for acct in &mut c.accounts {
        if acct.signature_canvas.is_empty() {
            let mut imgs = std::mem::take(&mut acct.signature_images);
            if imgs.is_empty() && !acct.signature_image.is_empty() {
                imgs = vec![acct.signature_image.clone()];
            }
            for (j, data) in imgs.into_iter().enumerate() {
                acct.signature_canvas.push(SignatureImage {
                    data,
                    x: 6.0 + (j % 3) as f32 * 7.0,
                    y: 6.0 + (j % 4) as f32 * 6.0,
                    width: 22.0,
                });
            }
            acct.signature_image.clear();
        }
    }
    if c.active < 0 || c.active as usize >= c.accounts.len() {
        c.active = 0;
    }
    if let Some(a) = c.active_account() {
        if !a.theme.theme.is_empty() {
            c.theme = a.theme.clone();
        }
    }
    let order = std::mem::take(&mut c.folder_order);
    if !order.is_empty() {
        if let Some(a) = c.active_account_mut() {
            a.folder_order = order;
        }
    }
    let t = &mut c.theme;
    // Legacy configs stored the theme in "preset"; even older ones stored an
    // accent id there. Keep the accent and fall back to the default theme.
    if t.theme.is_empty() && !t.preset.is_empty() {
        if t.preset == "system" || is_preset_theme(&t.preset) || custom_theme_by_id(&c.custom_themes, &t.preset).is_some() {
            t.theme = t.preset.clone();
        } else {
            if t.accent.is_empty() {
                t.accent = t.preset.clone();
            }
            t.theme = "nocturne".into();
        }
    }
    if t.theme.is_empty() {
        t.theme = "nocturne".into();
    }
    if t.font_size == 0.0 {
        t.font_size = 14.0;
    }
    if t.radius == 0 {
        t.radius = 9;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("oxidemail-test-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let st = Store::new(&dir, dir.join("config.json"), dir.join("cache.json"));
        (dir, st)
    }

    #[test]
    fn round_trip_keeps_config() {
        let (dir, st) = temp_store();
        let (c, err) = st.load();
        assert!(err.is_none());
        assert_eq!(c, default_config());
        let mut c = c;
        c.accounts.push(Account { email: "alex@example.com".into(), password: "secret".into(), ..Default::default() });
        c.theme.accent = "#2b3b79".into();
        st.save(&c.for_disk(|p| format!("enc:{p}"))).unwrap();
        let (mut back, err) = st.load();
        assert!(err.is_none());
        back.decrypt_passwords(|p| p.trim_start_matches("enc:").to_string());
        assert_eq!(back.accounts[0].password, "secret");
        assert_eq!(back.accounts[0].theme, c.theme);
        assert_eq!(back.theme, c.theme);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn writes_like_go() {
        let mut c = default_config();
        c.theme.accent = "a<b>&".into();
        let text = to_json(&c).unwrap();
        let want = r#"{
  "accounts": null,
  "active": 0,
  "theme": {
    "theme": "nocturne",
    "accent": "a\u003cb\u003e\u0026",
    "compact": false,
    "fontSize": 14,
    "radius": 9
  },
  "account": {
    "name": "",
    "email": "",
    "imap_host": "",
    "imap_port": "",
    "smtp_host": "",
    "smtp_port": "",
    "password": "",
    "theme": {
      "theme": "",
      "accent": "",
      "compact": false,
      "fontSize": 0,
      "radius": 0
    }
  }
}"#;
        assert_eq!(text, want);
    }

    #[test]
    fn migrates_legacy_single_account_and_preset() {
        let json = r#"{"account":{"email":"a@b.c","password":"pw","signatureImage":"AAA"},"active":5,"theme":{"preset":"violet"},"folderOrder":["INBOX","Sent"]}"#;
        let mut c: Config = serde_json::from_str(json).unwrap();
        normalize(&mut c);
        assert_eq!(c.accounts.len(), 1);
        assert_eq!(c.active, 0);
        assert_eq!(c.account, Account::default());
        let a = &c.accounts[0];
        assert_eq!(a.folder_order, ["INBOX", "Sent"]);
        assert_eq!(a.signature_canvas.len(), 1);
        assert_eq!((a.signature_canvas[0].x, a.signature_canvas[0].y, a.signature_canvas[0].width), (6.0, 6.0, 22.0));
        assert!(a.signature_image.is_empty());
        assert_eq!(c.theme.theme, "nocturne");
        assert_eq!(c.theme.accent, "violet");
        assert_eq!((c.theme.font_size, c.theme.radius), (14.0, 9));
    }

    #[test]
    fn active_account_theme_wins() {
        let json = r#"{"accounts":[{"email":"a@b.c","theme":{"theme":"linen","accent":"","compact":true,"fontSize":13,"radius":6}}],"active":0,"theme":{"theme":"dusk","accent":"","compact":false,"fontSize":14,"radius":9}}"#;
        let mut c: Config = serde_json::from_str(json).unwrap();
        normalize(&mut c);
        assert_eq!(c.theme.theme, "linen");
        assert!(c.theme.compact);
        assert_eq!(c.theme.radius, 6);
    }

    #[test]
    fn cache_round_trip_and_nulls() {
        let (dir, st) = temp_store();
        assert_eq!(st.load_cache(), CacheFile::default());
        assert_eq!(st.cache_size(), 0);
        let mut c = CacheFile::default();
        c.add_at("me@x.y", "INBOX", Message { uid: 3, subject: "<hi>".into(), ..Default::default() });
        c.accounts.entry("me@x.y".into()).or_default().insert("Empty".into(), vec![]);
        st.save_cache(&c).unwrap();
        let text = std::fs::read_to_string(st.cache_file()).unwrap();
        assert!(text.contains(r#""Empty": null"#));
        assert!(text.contains(r#""Subject": "\u003chi\u003e""#));
        assert_eq!(st.load_cache(), c);
        assert!(st.cache_size() > 0);
        st.clear_cache();
        assert_eq!(st.cache_size(), 0);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn broken_config_is_kept_aside() {
        let (dir, st) = temp_store();
        std::fs::write(st.config_file(), "{nope").unwrap();
        let (c, err) = st.load();
        assert!(err.is_some());
        assert_eq!(c, default_config());
        assert!(dir.join("config.json.broken").exists());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn migrate_copies_legacy_folder_once() {
        let root = std::env::temp_dir().join(format!("oxidemail-migrate-{}", new_id("t")));
        let old = root.join(LEGACY_DATA_DIR);
        let new = root.join(APP_DATA_DIR);
        std::fs::create_dir_all(old.join("logos")).unwrap();
        std::fs::write(old.join("config.json"), b"{\"a\":1}").unwrap();
        std::fs::write(old.join("logos").join("x.png"), b"png").unwrap();

        assert!(migrate_dir(&old, &new).unwrap());
        assert_eq!(std::fs::read(new.join("config.json")).unwrap(), b"{\"a\":1}");
        assert_eq!(std::fs::read(new.join("logos").join("x.png")).unwrap(), b"png");
        // The old folder is left as it was.
        assert_eq!(std::fs::read(old.join("config.json")).unwrap(), b"{\"a\":1}");

        // Once the new folder exists, nothing is copied again.
        std::fs::write(new.join("config.json"), b"new").unwrap();
        assert!(!migrate_dir(&old, &new).unwrap());
        assert_eq!(std::fs::read(new.join("config.json")).unwrap(), b"new");

        // No old folder: nothing to do.
        let other = root.join("none");
        assert!(!migrate_dir(&root.join("missing"), &other).unwrap());
        assert!(!other.exists());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn reads_real_go_files_without_loss() {
        // The Go build's files (the legacy folder), when present, must survive
        // a round trip. Read-only.
        let Some(appdata) = std::env::var_os("APPDATA") else { return };
        let dir = PathBuf::from(appdata).join(LEGACY_DATA_DIR);
        if let Ok(bytes) = std::fs::read(dir.join("config.json")) {
            let c: Config = serde_json::from_slice(&bytes).expect("Go config parses");
            // No debug print: this is the user's real data.
            assert!(to_json(&c).unwrap().as_bytes() == bytes.as_slice(), "re-encoding changed the Go config");
        }
        if let Ok(bytes) = std::fs::read(dir.join("cache.json")) {
            let c: CacheFile = serde_json::from_slice(&bytes).expect("Go cache parses");
            assert!(to_json(&c).unwrap().as_bytes() == bytes.as_slice(), "re-encoding changed the Go cache");
        }
    }
}
