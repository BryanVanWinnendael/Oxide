//! The store's non-UI logic from `internal/app` (remote.go, install.go,
//! store.go, lightbox.go): the setup cache, install/uninstall/self-update
//! flows, picture downloads and the small labels the store shows. The flow
//! functions block; call them from a background thread and report stages
//! back to the UI through the `stage` callback.

use super::catalog::{self, App, HubUpdate};
use super::install::{self, Info, Registry};
use super::remote::{self, Timeout};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// How long install and uninstall wait for Windows to (un)list an app.
pub const WAIT: Duration = Duration::from_secs(30);

/// What a busy app is doing right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Busy {
    Download,
    Install,
    Uninstall,
}

impl Busy {
    /// The Go build's state string.
    pub fn as_str(self) -> &'static str {
        match self {
            Busy::Download => "download",
            Busy::Install => "install",
            Busy::Uninstall => "uninstall",
        }
    }

    /// The spinner text beside a busy app.
    pub fn label(self, app_name: &str) -> String {
        match self {
            Busy::Download => format!("Downloading {app_name}…"),
            Busy::Install => format!("Installing {app_name}…"),
            Busy::Uninstall => format!("Removing {app_name}…"),
        }
    }
}

pub fn app_by_id<'a>(apps: &'a [App], id: &str) -> Option<&'a App> {
    apps.iter().find(|a| a.id == id)
}

/// The catalog's hub version is newer than the running build.
pub fn hub_update_available(hub: &HubUpdate) -> bool {
    !hub.version.is_empty() && catalog::is_newer(&hub.version, catalog::VERSION)
}

/// A synthetic app for downloading the hub's own setup. Never listed.
pub fn hub_app(hub: &HubUpdate) -> App {
    App { id: catalog::SELF_ID.into(), name: "Oxide Hub".into(), version: hub.version.clone(), setup: hub.setup.clone(), ..Default::default() }
}

/// Go's `path.Base`.
fn path_base(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return "/".into();
    }
    t.rsplit('/').next().unwrap_or(t).to_string()
}

/// The cached setup's file name. It includes the catalog revision so a new
/// release cannot reuse an installer cached under an older catalog.
pub fn setup_cache_name(app: &App, updated: &str) -> String {
    let mut base = path_base(&remote::url_path(&app.setup));
    if base == "." || base == "/" || base.is_empty() {
        base = format!("{}.exe", app.id);
    }
    let mut parts = vec![app.id.clone(), remote::cache_clean(&app.version, "-")];
    let rev = remote::cache_clean(updated, "-");
    if !rev.is_empty() {
        parts.push(rev);
    }
    parts.push(base);
    parts.join("-")
}

/// `%LOCALAPPDATA%\Oxide Hub\downloads` (the user cache folder), or the temp
/// folder when there is no cache folder.
pub fn downloads_dir() -> PathBuf {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let cache = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Caches"))
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))
    };
    match cache {
        Some(d) => d.join("Oxide Hub").join("downloads"),
        None => std::env::temp_dir(),
    }
}

/// Downloads the catalog's installer into the local cache, reusing a cached
/// copy whose size still matches what the host reports.
pub fn fetch_setup(app: &App, updated: &str) -> Result<PathBuf, String> {
    fetch_setup_in(&downloads_dir(), app, updated, remote::setup_length, remote::download)
}

/// [`fetch_setup`] with the folder and network calls injected.
pub fn fetch_setup_in(
    dir: &Path,
    app: &App,
    updated: &str,
    remote_len: impl Fn(&str) -> Option<i64>,
    download: impl Fn(&str, &Path) -> Result<(), String>,
) -> Result<PathBuf, String> {
    if !remote::is_https(&app.setup) {
        return Err(format!("{}'s setup is not hosted at an https URL.", app.name));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create the download folder: {e}"))?;
    let dest = dir.join(setup_cache_name(app, updated));
    if remote::setup_ok(&dest) {
        // A catalog can name the same version and file name while the asset
        // itself was replaced. Check the size the host reports first.
        let keep = match remote_len(&app.setup) {
            Some(n) => std::fs::metadata(&dest).map(|m| m.len() as i64 == n).unwrap_or(false),
            None => true,
        };
        if keep {
            return Ok(dest);
        }
    }
    let mut part = dest.clone().into_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    if let Err(e) = download(&app.setup, &part) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    let _ = std::fs::remove_file(&dest);
    if let Err(e) = std::fs::rename(&part, &dest) {
        let _ = std::fs::remove_file(&part);
        return Err(format!("Could not finish the download: {e}"));
    }
    Ok(dest)
}

/// Downloads the setup, runs it silently and waits until Windows lists the
/// app. `stage` is called with `Download`, then `Install`.
pub fn install_app(app: &App, updated: &str, mut stage: impl FnMut(Busy)) -> Result<Info, String> {
    stage(Busy::Download);
    let setup = fetch_setup(app, updated).map_err(|e| format!("Could not download {}: {e}", app.name))?;
    stage(Busy::Install);
    install::run_setup(&setup)?;
    install::wait_installed(&install::SystemRegistry, app, WAIT, install::POLL).ok_or_else(|| {
        format!("The setup finished, but Windows did not list {}. Run the install again, or check Windows' installed apps.", app.name)
    })
}

/// Runs the uninstaller and waits until the uninstall key is gone.
pub fn uninstall_app(app: &App, info: &Info) -> Result<(), String> {
    install::run_uninstaller(info)?;
    if !install::wait_gone(&install::SystemRegistry, app, WAIT, install::POLL) {
        return Err(format!("{} still appears in Windows' installed apps. Windows may still be removing it; refresh in a moment.", app.name));
    }
    Ok(())
}

/// Downloads the hub's own setup and starts it without waiting; the NSIS
/// installer closes this process before replacing the files.
pub fn self_update(hub: &HubUpdate, updated: &str, mut stage: impl FnMut(Busy)) -> Result<(), String> {
    let app = hub_app(hub);
    stage(Busy::Download);
    let setup = fetch_setup(&app, updated).map_err(|e| format!("Could not download the Oxide Hub update: {e}"))?;
    stage(Busy::Install);
    install::start_setup(&setup)
}

/// The installed state of every app, keyed by app id.
pub fn read_all_installed(apps: &[App]) -> HashMap<String, Info> {
    read_all_installed_with(&install::SystemRegistry, apps)
}

pub fn read_all_installed_with(reg: &dyn Registry, apps: &[App]) -> HashMap<String, Info> {
    apps.iter().filter_map(|a| install::read_installed_with(reg, a).map(|i| (a.id.clone(), i))).collect()
}

/// Downloaded picture bytes (undecoded) by URL, plus setup sizes by app id.
/// Both themes are loaded up front so switching theme never waits.
#[derive(Debug, Clone, Default)]
pub struct Assets {
    pub images: HashMap<String, Arc<Vec<u8>>>,
    pub sizes: HashMap<String, String>,
}

impl Assets {
    fn get(&self, r: &str) -> Option<Arc<Vec<u8>>> {
        self.images.get(r).cloned()
    }

    pub fn preview(&self, app: &App, dark: bool) -> Option<Arc<Vec<u8>>> {
        self.get(app.preview_ref(dark))
    }

    /// The hero image, falling back to the preview of the same theme.
    pub fn hero(&self, app: &App, dark: bool) -> Option<Arc<Vec<u8>>> {
        self.get(app.hero_ref(dark)).or_else(|| self.preview(app, dark))
    }

    pub fn icon(&self, app: &App) -> Option<Arc<Vec<u8>>> {
        self.get(&app.icon)
    }

    /// The gallery pictures that loaded, in order.
    pub fn shots(&self, app: &App, dark: bool) -> Vec<Arc<Vec<u8>>> {
        app.screenshot_refs(dark).iter().filter_map(|r| self.get(r)).collect()
    }

    pub fn size(&self, app: &App) -> &str {
        self.sizes.get(&app.id).map(String::as_str).unwrap_or("")
    }
}

/// Every picture URL an app uses, both themes, without duplicates.
pub fn asset_refs(app: &App) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |r: &str| {
        if !r.is_empty() && !out.iter().any(|o| o == r) {
            out.push(r.to_string());
        }
    };
    for dark in [true, false] {
        add(app.preview_ref(dark));
        add(app.hero_ref(dark));
        app.screenshot_refs(dark).iter().for_each(|r| add(r));
    }
    add(&app.icon);
    out
}

/// Downloads every picture and measures every setup. Blocks for a while.
pub fn fetch_assets(apps: &[App]) -> Assets {
    let mut assets = Assets::default();
    for app in apps {
        for r in asset_refs(app) {
            if assets.images.contains_key(&r) || !remote::is_https(&r) {
                continue;
            }
            if let Ok(b) = remote::get_bytes(Timeout::Asset, &r) {
                assets.images.insert(r, Arc::new(b));
            }
        }
        assets.sizes.insert(app.id.clone(), remote::setup_size(&app.setup));
    }
    assets
}

/// Moves through the lightbox gallery, wrapping at both ends.
pub fn step_shot(index: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return index;
    }
    let n = count as isize;
    (((index as isize + delta) % n + n) % n) as usize
}

/// The install state pill: `Installed`, `Update ready`, or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pill {
    Installed,
    UpdateReady,
}

impl Pill {
    pub fn of(app: &App, installed: Option<&Info>) -> Option<Pill> {
        installed.map(|i| if i.version != app.version { Pill::UpdateReady } else { Pill::Installed })
    }

    pub fn label(self) -> &'static str {
        match self {
            Pill::Installed => "Installed",
            Pill::UpdateReady => "Update ready",
        }
    }
}

/// The small print under an app: version, setup size, installed state.
pub fn meta_line(app: &App, installed: Option<&Info>, size: &str, full: bool) -> String {
    let mut parts = Vec::new();
    match installed {
        Some(info) => {
            parts.push(format!("Installed {}", info.version));
            if info.version != app.version {
                parts.push(format!("version {} available", app.version));
            }
        }
        None => {
            parts.push(format!("Version {}", app.version));
            if !size.is_empty() {
                parts.push(format!("{size} setup"));
            }
            if full {
                parts.push("installs for your user".into());
            }
        }
    }
    parts.join(" · ")
}

/// The line above the app list on the store page.
pub fn store_meta(app_count: usize, updated: &str) -> String {
    let mut meta = format!("{app_count} apps in the suite");
    if !updated.is_empty() {
        meta += &format!(" · updated {updated}");
    }
    meta
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::install::tests::{FakeRegistry, SAMPLE};

    #[test]
    fn setup_cache_name_includes_catalog_revision() {
        let app = App { id: "oxidepost".into(), version: "1.0.0".into(), setup: "https://example.com/oxide-post-setup-1.0.0-amd64.exe".into(), ..Default::default() };
        let old = setup_cache_name(&app, "2026-11-26");
        let current = setup_cache_name(&app, "2026-11-28");
        assert_ne!(old, current, "a new catalog revision must get a new cache name");
        assert!(current.contains("2026-11-28") && current.ends_with("oxide-post-setup-1.0.0-amd64.exe"), "{current}");
        let bare = App { setup: "https://example.com/".into(), ..app };
        assert_eq!(setup_cache_name(&bare, ""), "oxidepost-1.0.0-oxidepost.exe");
    }

    #[test]
    fn fetch_setup_reuses_or_replaces_the_cache() {
        let dir = std::env::temp_dir().join(format!("oxide-hub-test-{}", uuid::Uuid::new_v4()));
        let app = catalog::fallback().remove(0);
        let exe = |n: usize| {
            let mut b = vec![0u8; n];
            b[..2].copy_from_slice(b"MZ");
            b
        };
        let write = |len: usize| move |_: &str, p: &Path| std::fs::write(p, exe(len)).map_err(|e| e.to_string());
        let path = fetch_setup_in(&dir, &app, "rev", |_| None, write(2048)).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 2048);
        // Same size on the host: kept without downloading.
        let kept = fetch_setup_in(&dir, &app, "rev", |_| Some(2048), |_, _| Err("no download expected".into())).unwrap();
        assert_eq!(kept, path);
        // Host reports another size: downloaded again.
        fetch_setup_in(&dir, &app, "rev", |_| Some(4096), write(4096)).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 4096);
        // A failed download leaves no .part behind.
        let err = fetch_setup_in(&dir, &app, "rev2", |_| None, |_, p| {
            std::fs::write(p, b"x").unwrap();
            Err("boom".into())
        });
        assert_eq!(err.unwrap_err(), "boom");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let insecure = App { setup: "http://x/y.exe".into(), ..app };
        assert!(fetch_setup_in(&dir, &insecure, "", |_| None, write(2048)).unwrap_err().contains("https"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The lightbox wraps at both ends (Go's TestShotLightbox, minus the UI).
    #[test]
    fn step_shot_wraps() {
        assert_eq!(step_shot(0, 1, 3), 1);
        assert_eq!(step_shot(2, 1, 3), 0);
        assert_eq!(step_shot(0, -1, 3), 2);
        assert_eq!(step_shot(1, 0, 0), 1);
    }

    #[test]
    fn labels() {
        let app = catalog::fallback().remove(0);
        let mut info = install::parse_reg_output(SAMPLE).unwrap();
        assert_eq!(meta_line(&app, None, "12 MB", true), "Version 1.0.0 · 12 MB setup · installs for your user");
        assert_eq!(meta_line(&app, None, "", false), "Version 1.0.0");
        assert_eq!(meta_line(&app, Some(&info), "12 MB", true), "Installed 1.0.0");
        assert_eq!(Pill::of(&app, Some(&info)), Some(Pill::Installed));
        info.version = "0.9.0".into();
        assert_eq!(meta_line(&app, Some(&info), "", false), "Installed 0.9.0 · version 1.0.0 available");
        assert_eq!(Pill::of(&app, Some(&info)).map(Pill::label), Some("Update ready"));
        assert_eq!(Pill::of(&app, None), None);
        assert_eq!(Busy::Download.label("Oxide Post"), "Downloading Oxide Post…");
        assert_eq!(store_meta(3, "2026-11-28"), "3 apps in the suite · updated 2026-11-28");
    }

    #[test]
    fn hub_update_and_lookup() {
        assert!(!hub_update_available(&catalog::default_hub()));
        assert!(hub_update_available(&HubUpdate { version: "1.0.1".into(), setup: String::new() }));
        assert!(!hub_update_available(&HubUpdate::default()));
        let h = hub_app(&catalog::default_hub());
        assert_eq!((h.id.as_str(), h.name.as_str()), ("oxidehub", "Oxide Hub"));
        let apps = catalog::fallback();
        assert_eq!(app_by_id(&apps, "oxideboard").map(|a| a.name.as_str()), Some("Oxide Board"));
        assert!(app_by_id(&apps, "nope").is_none());
        let reg = FakeRegistry::default();
        reg.0.lock().unwrap().insert(install::uninstall_key(&apps[0]), SAMPLE.into());
        let found = read_all_installed_with(&reg, &apps);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["oxidepost"]);
        let refs = asset_refs(&apps[0]);
        assert_eq!(refs.len(), 7, "{refs:?}");
    }
}
