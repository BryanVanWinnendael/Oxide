//! The JSON file on disk, the certificate folder beside it and the PFX
//! passwords. Loading repairs and migrates what it reads; saving writes a
//! temp file and renames it over the old one.

use super::model::*;
use super::query::absorb_inline_query;
use serde::Serialize;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Cheap to clone; clones share the password fallback, so a clone can be
/// moved into the thread that sends a request.
#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
    file: PathBuf,
    /// Whether passwords go to the OS credential store. Off for test stores.
    keychain: bool,
    fallback: Arc<Mutex<HashMap<String, String>>>,
}

/// The Credential Manager service Oxide Post stores passwords under, then the
/// legacy (pre-rename) and development identifiers that may still hold some.
const KEYCHAIN_SERVICES: [&str; 4] = [
    "com.bryanvanwinnendael.oxidepost",
    "com.bryanvanwinnendael.gopost",
    "com.bryanvanwinnendael.gopost.dev",
    "com.example.gopost",
];

/// The environment variable that points the data folder elsewhere.
pub const DATA_DIR_ENV: &str = "OXIDE_POST_DATA_DIR";
const DATA_FILE: &str = "oxidepost.json";
/// The folder and file name used before the app was renamed.
const LEGACY_DIR_NAME: &str = "Go Post";
const LEGACY_DATA_FILE: &str = "gopost.json";

/// Copies the pre-rename data folder (`%APPDATA%\Go Post`) to the new one
/// (`%APPDATA%\Oxide Post`) when only the old one exists. The old folder is
/// never changed. Skipped when `OXIDE_POST_DATA_DIR` is set; errors are logged.
pub fn migrate_legacy_data() {
    if std::env::var_os(DATA_DIR_ENV).is_some() {
        return;
    }
    let Ok(new) = user_data_dir() else { return };
    let Some(old) = new.parent().map(|p| p.join(LEGACY_DIR_NAME)) else { return };
    if let Err(e) = migrate_dir(&old, &new) {
        eprintln!("cannot copy the old data folder: {e}");
    }
}

/// Copies `old` to `new` if `new` is missing and `old` exists, then renames
/// the copied data file to its new name. Returns whether it copied.
fn migrate_dir(old: &Path, new: &Path) -> io::Result<bool> {
    if new.exists() || !old.is_dir() {
        return Ok(false);
    }
    copy_dir(old, new)?;
    let (legacy, file) = (new.join(LEGACY_DATA_FILE), new.join(DATA_FILE));
    if legacy.is_file() && !file.exists() {
        std::fs::rename(legacy, file)?;
    }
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

impl Store {
    /// The production store: `%APPDATA%\Oxide Post\oxidepost.json`.
    /// `OXIDE_POST_DATA_DIR` points it elsewhere.
    pub fn open() -> anyhow::Result<Store> {
        let dir = match std::env::var_os(DATA_DIR_ENV) {
            Some(d) => PathBuf::from(d),
            None => user_data_dir()?,
        };
        std::fs::create_dir_all(dir.join("certificates"))?;
        let mut s = Store::new(&dir, dir.join(DATA_FILE));
        s.keychain = true;
        if let Ok(b) = std::fs::read(dir.join("passwords.json"))
            && let Ok(m) = serde_json::from_slice::<HashMap<String, String>>(&b) {
                *s.fallback.lock().unwrap() = m;
            }
        Ok(s)
    }

    /// A store over an explicit directory and file, for tests. It keeps
    /// passwords in `passwords.json` only, never in the OS keychain.
    pub fn new(dir: impl Into<PathBuf>, file: impl Into<PathBuf>) -> Store {
        Store { dir: dir.into(), file: file.into(), keychain: false, fallback: Arc::default() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
    pub fn file(&self) -> &Path {
        &self.file
    }
    pub fn cert_dir(&self) -> PathBuf {
        self.dir.join("certificates")
    }

    /// Reads the data. A missing file gives the sample data; a broken file is
    /// copied to `oxidepost.json.broken` and the sample data is returned with the error.
    pub fn load(&self) -> (Data, Option<anyhow::Error>) {
        let bytes = match std::fs::read(&self.file) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (default_data(), None),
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

    /// Keeps a PFX password in the OS credential store when it is available,
    /// and in a user-only `passwords.json` when it is not.
    pub fn save_password(&self, id: &str, password: &str) -> anyhow::Result<()> {
        let mut fb = self.fallback.lock().unwrap();
        if self.keychain && keychain::set(KEYCHAIN_SERVICES[0], &secret_key(id), password.as_bytes()) {
            fb.remove(id);
        } else {
            fb.insert(id.to_string(), password.to_string());
        }
        self.write_fallback(&fb)
    }

    pub fn password(&self, id: &str) -> anyhow::Result<String> {
        if self.keychain {
            for service in KEYCHAIN_SERVICES {
                if let Some(b) = keychain::get(service, &secret_key(id)) {
                    return Ok(String::from_utf8_lossy(&b).into_owned());
                }
            }
        }
        match self.fallback.lock().unwrap().get(id) {
            Some(p) => Ok(p.clone()),
            None => anyhow::bail!("password not stored"),
        }
    }

    pub fn delete_password(&self, id: &str) {
        if self.keychain {
            for service in KEYCHAIN_SERVICES {
                keychain::delete(service, &secret_key(id));
            }
        }
        let mut fb = self.fallback.lock().unwrap();
        fb.remove(id);
        let _ = self.write_fallback(&fb);
    }

    fn write_fallback(&self, fb: &HashMap<String, String>) -> anyhow::Result<()> {
        std::fs::write(self.dir.join("passwords.json"), serde_json::to_vec(fb)?)?;
        Ok(())
    }

    /// Removes a certificate's file, its password and its entry.
    pub fn delete_certificate(&self, d: &mut Data, id: &str) -> bool {
        let Some(i) = d.certificates.iter().position(|c| c.id == id) else { return false };
        let _ = remove_file(&self.cert_dir().join(&d.certificates[i].file_name));
        self.delete_password(id);
        d.certificates.remove(i);
        true
    }
}

fn secret_key(id: &str) -> String {
    format!("certificate/{id}")
}

/// Removes a file; a file that is already gone is not an error.
pub fn remove_file(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Windows Credential Manager entries in mygo's layout: generic credentials
/// with target "service/account", user name "account", raw bytes as blob.
#[cfg(windows)]
mod keychain {
    fn entry(service: &str, account: &str) -> Option<keyring::Entry> {
        keyring::Entry::new_with_target(&format!("{service}/{account}"), service, account).ok()
    }
    pub fn set(service: &str, account: &str, secret: &[u8]) -> bool {
        entry(service, account).is_some_and(|e| e.set_secret(secret).is_ok())
    }
    pub fn get(service: &str, account: &str) -> Option<Vec<u8>> {
        entry(service, account)?.get_secret().ok()
    }
    pub fn delete(service: &str, account: &str) {
        if let Some(e) = entry(service, account) {
            let _ = e.delete_credential();
        }
    }
}

/// Elsewhere passwords live in the fallback file.
#[cfg(not(windows))]
mod keychain {
    pub fn set(_: &str, _: &str, _: &[u8]) -> bool {
        false
    }
    pub fn get(_: &str, _: &str) -> Option<Vec<u8>> {
        None
    }
    pub fn delete(_: &str, _: &str) {}
}

/// Pretty JSON with two-space indent, escaped like Go's `json.MarshalIndent`.
pub fn to_json(d: &Data) -> anyhow::Result<String> {
    go_json(d)
}

/// Serializes like Go's `json.MarshalIndent(v, "", "  ")`: `<`, `>`, `&`,
/// U+2028 and U+2029 are written as `\uXXXX`.
pub fn go_json<T: Serialize + ?Sized>(v: &T) -> anyhow::Result<String> {
    let mut out = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut out, GoFormatter(serde_json::ser::PrettyFormatter::new()));
    v.serialize(&mut ser)?;
    Ok(String::from_utf8(out)?)
}

struct GoFormatter<'a>(serde_json::ser::PrettyFormatter<'a>);

impl serde_json::ser::Formatter for GoFormatter<'_> {
    fn write_string_fragment<W: ?Sized + io::Write>(&mut self, w: &mut W, fragment: &str) -> io::Result<()> {
        let mut start = 0;
        for (i, c) in fragment.char_indices() {
            let esc = match c {
                '<' => "\\u003c",
                '>' => "\\u003e",
                '&' => "\\u0026",
                '\u{2028}' => "\\u2028",
                '\u{2029}' => "\\u2029",
                _ => continue,
            };
            w.write_all(&fragment.as_bytes()[start..i])?;
            w.write_all(esc.as_bytes())?;
            start = i + c.len_utf8();
        }
        w.write_all(&fragment.as_bytes()[start..])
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
        return Ok(PathBuf::from(appdata).join("Oxide Post"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        return Ok(PathBuf::from(home).join(".config").join("Oxide Post"));
    }
    anyhow::bail!("no user data directory")
}

/// Repairs and migrates data read from disk or a backup, as the Go store's
/// Load does: fills defaults, moves old auth to "inherit", gives every
/// workspace a valid theme, fixes tabs and splits inline queries into rows.
pub fn normalize(d: &mut Data) {
    if d.workspaces.is_empty() {
        *d = default_data();
    }
    if d.settings.theme.is_empty() {
        d.settings = default_data().settings;
    }
    if d.settings.timeout_ms <= 0 {
        d.settings.timeout_ms = 30000;
    }
    if d.settings.font_size <= 0.0 {
        d.settings.font_size = 14.0;
    }
    // Before folder authorization existed, "none" was simply the default.
    if d.version < 2 {
        for r in d.workspaces.iter_mut().flat_map(|w| &mut w.collections).flat_map(|c| &mut c.requests) {
            if r.auth_type.is_empty() || r.auth_type == "none" {
                r.auth_type = "inherit".into();
            }
        }
    }
    d.version = 2;
    if d.settings.material.is_empty() {
        d.settings.material = if d.settings.acrylic { "acrylic" } else { "none" }.into();
    }
    let customs = d.custom_themes.clone();
    for ws in &mut d.workspaces {
        if ws.theme.is_empty() {
            ws.theme = d.settings.theme.clone();
        }
        if ws.material.is_empty() {
            ws.material = d.settings.material.clone();
        }
        if !valid_theme(&ws.theme, &customs) {
            ws.theme = "system".into();
        }
        ws.ensure_tabs();
        for r in ws.collections.iter_mut().flat_map(|c| &mut c.requests) {
            absorb_inline_query(r);
        }
    }
    if d.workspaces.iter().all(|w| w.id != d.active_workspace) {
        d.active_workspace = d.workspaces[0].id.clone();
    }
    d.sync_settings_from_workspace();
}

impl Data {
    /// Settings mirrors the active workspace's theme and material.
    pub fn sync_settings_from_workspace(&mut self) {
        if let Some(active) = self.ws() {
            let (theme, material) = (active.theme.clone(), active.material.clone());
            self.settings.acrylic = material == "acrylic";
            self.settings.theme = theme;
            self.settings.material = material;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn temp_store() -> Store {
        let dir = std::env::temp_dir().join(format!("oxidepost-test-{}", new_id("t")));
        std::fs::create_dir_all(dir.join("certificates")).unwrap();
        Store::new(&dir, dir.join(DATA_FILE))
    }

    #[test]
    fn migrates_legacy_folder_by_copying() {
        let root = std::env::temp_dir().join(format!("oxidepost-migrate-{}", new_id("t")));
        let (old, new) = (root.join(LEGACY_DIR_NAME), root.join("Oxide Post"));
        std::fs::create_dir_all(old.join("certificates")).unwrap();
        std::fs::write(old.join(LEGACY_DATA_FILE), "{}").unwrap();
        std::fs::write(old.join("certificates").join("c.pfx"), "pfx").unwrap();

        assert!(migrate_dir(&old, &new).unwrap());
        assert_eq!(std::fs::read_to_string(new.join(DATA_FILE)).unwrap(), "{}");
        assert!(!new.join(LEGACY_DATA_FILE).exists());
        assert_eq!(std::fs::read_to_string(new.join("certificates").join("c.pfx")).unwrap(), "pfx");
        // The old folder is left exactly as it was.
        assert_eq!(std::fs::read_to_string(old.join(LEGACY_DATA_FILE)).unwrap(), "{}");
        assert!(old.join("certificates").join("c.pfx").is_file());

        // An existing new folder is never overwritten.
        std::fs::write(new.join(DATA_FILE), "new").unwrap();
        assert!(!migrate_dir(&old, &new).unwrap());
        assert_eq!(std::fs::read_to_string(new.join(DATA_FILE)).unwrap(), "new");
        // Nothing to copy without an old folder.
        assert!(!migrate_dir(&root.join("missing"), &root.join("other")).unwrap());
        assert!(!root.join("other").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn round_trip_keeps_data() {
        let st = temp_store();
        let (d, err) = st.load();
        assert!(err.is_none());
        assert_eq!(d, default_data());
        st.save(&d).unwrap();
        let (back, err) = st.load();
        assert!(err.is_none());
        assert_eq!(back, d);
        std::fs::remove_dir_all(st.dir()).ok();
    }

    #[test]
    fn writes_like_go() {
        let mut d = default_data();
        d.workspaces[0].collections[0].requests[0].body = "<a & b>".into();
        let text = to_json(&d).unwrap();
        let escaped = "\"body\": \"\\u003ca \\u0026 b\\u003e\"";
        assert!(text.contains(escaped), "HTML characters not escaped");
        assert!(text.contains("\"fontSize\": 14,"));
        assert!(text.starts_with("{\n  \"version\": 2,\n  \"workspaces\": [\n    {\n      \"id\": \"ws_personal\""));
        assert!(!text.contains("customThemes"), "omitempty field written");
        assert!(!text.contains("\"query\""), "omitempty query written");
    }

    #[test]
    fn migrates_old_auth_to_inherit_once() {
        let json = r#"{"version":1,"activeWorkspace":"w","workspaces":[{"id":"w","name":"W","theme":"nocturne","material":"none",
            "collections":[{"id":"c","name":"C","requests":[
              {"id":"r_old","name":"Old","method":"GET","url":"https://x.test","authType":"none"},
              {"id":"r_bearer","name":"Bearer","method":"GET","url":"https://x.test","authType":"bearer"}]}],
            "openTabs":["r_old"],"activeTab":"r_old"}],
            "settings":{"theme":"nocturne","timeoutMs":30000,"fontSize":14,"material":"none"}}"#;
        let st = temp_store();
        std::fs::write(st.file(), json).unwrap();
        let (mut got, err) = st.load();
        assert!(err.is_none());
        assert_eq!(got.version, 2);
        let r = &got.workspaces[0].collections[0].requests;
        assert_eq!((r[0].auth_type.as_str(), r[1].auth_type.as_str()), ("inherit", "bearer"));
        // A choice made after the migration is not converted again.
        got.workspaces[0].collections[0].requests[0].auth_type = "none".into();
        st.save(&got).unwrap();
        let (again, _) = st.load();
        assert_eq!(again.workspaces[0].collections[0].requests[0].auth_type, "none");
        std::fs::remove_dir_all(st.dir()).ok();
    }

    #[test]
    fn reads_go_nulls_and_repairs() {
        let json = r#"{"version":2,"workspaces":[{"id":"w","name":"W","collections":[{"id":"c","name":"C","requests":[
            {"id":"r","name":"R","method":"GET","url":"https://x.test/s?q=1&p=2","headers":null,"bodyType":"none","authType":"inherit"}]}],
            "environments":null,"openTabs":null,"activeTab":"gone","history":null,"theme":"deleted"}],
            "activeWorkspace":"x","certificates":null,"settings":{"theme":"","accent":"","timeoutMs":0,"fontSize":0}}"#;
        let mut d: Data = serde_json::from_str(json).unwrap();
        normalize(&mut d);
        let ws = &d.workspaces[0];
        assert_eq!(ws.theme, "system");
        assert_eq!(ws.material, "none");
        assert_eq!(ws.active_tab, "");
        assert_eq!(ws.collections[0].requests[0].query.len(), 2, "inline query not absorbed");
        assert_eq!(d.active_workspace, "w");
        assert_eq!(d.settings.timeout_ms, 30000);
        assert_eq!(d.settings.accent, "emerald");
        assert_eq!(d.settings.theme, "system", "settings mirror the active workspace");
    }

    #[test]
    fn passwords_fall_back_to_file() {
        let st = temp_store();
        assert!(st.password("c1").is_err());
        st.save_password("c1", "pw").unwrap();
        assert_eq!(st.password("c1").unwrap(), "pw");
        let text = std::fs::read_to_string(st.dir().join("passwords.json")).unwrap();
        assert!(text.contains("\"c1\":\"pw\""));
        st.delete_password("c1");
        assert!(st.password("c1").is_err());
        std::fs::remove_dir_all(st.dir()).ok();
    }

    /// Go writes nil slices as null where Rust writes []; both read the same.
    fn nulls_as_empty(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                for x in m.values_mut() {
                    if x.is_null() {
                        *x = serde_json::Value::Array(vec![]);
                    } else {
                        nulls_as_empty(x);
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(nulls_as_empty),
            _ => {}
        }
    }

    #[test]
    fn reads_real_go_file_without_loss() {
        // The legacy Go build's file, when present, must survive a round trip
        // (read only; nothing is written).
        let Some(appdata) = std::env::var_os("APPDATA") else { return };
        let path = PathBuf::from(appdata).join(LEGACY_DIR_NAME).join(LEGACY_DATA_FILE);
        let Ok(bytes) = std::fs::read(&path) else { return };
        let d: Data = serde_json::from_slice(&bytes).expect("Go file parses");
        let mut original: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let mut again: serde_json::Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
        nulls_as_empty(&mut original);
        nulls_as_empty(&mut again);
        // No debug print: this is the user's real data.
        assert!(original == again, "re-encoding changed the Go file");
    }
}
