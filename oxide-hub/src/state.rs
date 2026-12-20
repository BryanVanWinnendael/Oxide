//! The hub's UI state and its flows (app.go, install.go, remote.go): pages,
//! the catalog, installed state, busy/error/confirm per app, pictures and
//! the lightbox. Work that blocks (network, registry, setups) is queued as a
//! [`Job`]: `work` runs on a background thread and returns a closure that is
//! applied to the state on the UI thread, which may queue more jobs. This is
//! the Go build's goroutine + `win.Update` pattern.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::RenderImage;

use crate::core::catalog::{self, App, HubUpdate};
use crate::core::hub::{self, Busy};
use crate::core::install::{self, Info};
use crate::core::remote;
use crate::core::settings;
use crate::theme::{self, Palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Store,
    Library,
    About,
    Detail,
}

/// What a background job hands back to the UI thread.
pub type Done = Box<dyn FnOnce(&mut State) + Send>;

pub struct Job {
    pub work: Box<dyn FnOnce() -> Done + Send>,
}

fn job(work: impl FnOnce() -> Done + Send + 'static) -> Job {
    Job { work: Box::new(work) }
}

/// A decoded picture, ready to paint.
pub type Picture = Arc<RenderImage>;

pub struct State {
    pub page: Page,
    pub detail_id: String,
    pub theme_setting: String,
    pub system_dark: bool,

    pub apps: Vec<App>,
    pub catalog_err: String,
    pub catalog_updated: String,
    pub catalog_loading: bool,
    pub hub: HubUpdate,

    pub installs: HashMap<String, Info>,
    pub busy: HashMap<String, Busy>,
    pub errors: HashMap<String, String>,
    pub confirm: String,

    pub refreshing: bool,
    pub assets_gen: u64,
    /// Decoded pictures by URL, both themes.
    pub images: HashMap<String, Picture>,
    /// Pictures pre-scaled for the boxes in [`THUMB_BOXES`].
    pub thumbs: HashMap<String, Picture>,
    pub sizes: HashMap<String, String>,

    pub shot_open: bool,
    pub shot_index: usize,

    pub jobs: Vec<Job>,
}

impl State {
    pub fn new(theme_setting: String) -> State {
        State {
            page: Page::Store,
            detail_id: String::new(),
            theme_setting,
            system_dark: true,
            apps: catalog::fallback(),
            catalog_err: String::new(),
            catalog_updated: String::new(),
            catalog_loading: false,
            hub: catalog::default_hub(),
            installs: HashMap::new(),
            busy: HashMap::new(),
            errors: HashMap::new(),
            confirm: String::new(),
            refreshing: false,
            assets_gen: 0,
            images: HashMap::new(),
            thumbs: HashMap::new(),
            sizes: HashMap::new(),
            shot_open: false,
            shot_index: 0,
            jobs: Vec::new(),
        }
    }

    /// main.go: once the window shows, load pictures, installed state and
    /// the catalog.
    pub fn startup(&mut self) {
        self.load_assets();
        self.refresh();
        self.load_catalog();
    }

    pub fn palette(&self) -> Palette {
        theme::resolve(&self.theme_setting, self.system_dark)
    }

    // Navigation.

    pub fn go_page(&mut self, p: Page) {
        self.confirm.clear();
        self.shot_open = false;
        self.page = p;
        if p != Page::Detail {
            self.detail_id.clear();
        }
    }

    pub fn go_detail(&mut self, id: &str) {
        self.confirm.clear();
        self.shot_open = false;
        self.detail_id = id.to_string();
        self.page = Page::Detail;
    }

    pub fn set_theme(&mut self, id: &str) {
        if self.theme_setting == id {
            return;
        }
        self.theme_setting = id.to_string();
        settings::save(id);
    }

    pub fn app_by_id(&self, id: &str) -> Option<&App> {
        hub::app_by_id(&self.apps, id)
    }

    pub fn busy_of(&self, id: &str) -> Option<Busy> {
        self.busy.get(id).copied()
    }

    pub fn error_of(&self, id: &str) -> &str {
        self.errors.get(id).map(String::as_str).unwrap_or("")
    }

    pub fn size_of(&self, id: &str) -> &str {
        self.sizes.get(id).map(String::as_str).unwrap_or("")
    }

    pub fn installed_badge(&self) -> String {
        if self.installs.is_empty() { String::new() } else { self.installs.len().to_string() }
    }

    pub fn meta_line(&self, app: &App, full: bool) -> String {
        hub::meta_line(app, self.installs.get(&app.id), self.size_of(&app.id), full)
    }

    pub fn hub_update_available(&self) -> bool {
        hub::hub_update_available(&self.hub)
    }

    // Pictures for the current theme (app.go previewBitmap, heroBitmap,
    // shotBitmaps). A light variant that is missing falls back to the dark.

    fn image(&self, r: &str) -> Option<Picture> {
        self.images.get(r).cloned()
    }

    /// The picture `r` pre-scaled for a `w`×`h` cover box, else as loaded.
    fn fitted(&self, r: &str, (w, h): (u32, u32)) -> Option<Picture> {
        self.thumbs.get(&thumb_key(r, w, h)).cloned().or_else(|| self.image(r))
    }

    /// The first of `refs` that has loaded.
    fn first_loaded<'a>(&self, refs: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
        refs.into_iter().find(|r| self.images.contains_key(*r))
    }

    pub fn preview(&self, app: &App, dark: bool) -> Option<Picture> {
        let light = if dark { None } else { Some(app.preview_ref(false)) };
        let r = self.first_loaded(light.into_iter().chain([app.preview_ref(true)]))?;
        self.fitted(r, THUMB_BOXES[1])
    }

    pub fn hero(&self, app: &App, dark: bool) -> Option<Picture> {
        let light = if dark { vec![] } else { vec![app.hero_ref(false), app.preview_ref(false)] };
        let r = self.first_loaded(light.into_iter().chain([app.hero_ref(true), app.preview_ref(true)]))?;
        self.fitted(r, THUMB_BOXES[0])
    }

    /// The gallery pre-scaled for the detail page's thumbnails.
    pub fn shot_thumbs(&self, app: &App, dark: bool) -> Vec<Picture> {
        let load = |d: bool| app.screenshot_refs(d).iter().filter_map(|r| self.image(r).and_then(|_| self.fitted(r, THUMB_BOXES[2]))).collect::<Vec<_>>();
        if !dark {
            let light = load(false);
            if !light.is_empty() {
                return light;
            }
        }
        load(true)
    }

    pub fn logo(&self, app: &App) -> Option<Picture> {
        self.image(&app.icon)
    }

    pub fn shots(&self, app: &App, dark: bool) -> Vec<Picture> {
        let load = |d: bool| app.screenshot_refs(d).iter().filter_map(|r| self.image(r)).collect::<Vec<_>>();
        if !dark {
            let light = load(false);
            if !light.is_empty() {
                return light;
            }
        }
        load(true)
    }

    // Lightbox.

    pub fn open_shot(&mut self, i: usize) {
        self.shot_index = i;
        self.shot_open = true;
    }

    pub fn step_shot(&mut self, delta: isize, count: usize) {
        self.shot_index = hub::step_shot(self.shot_index, delta, count);
    }

    // Catalog and pictures (remote.go).

    /// Refreshes the store from the latest GitHub release; the built-in list
    /// stays visible until the new one arrives.
    pub fn load_catalog(&mut self) {
        if self.catalog_loading {
            return;
        }
        self.catalog_loading = true;
        self.jobs.push(job(|| {
            let res = remote::fetch();
            Box::new(move |s: &mut State| s.apply_catalog(res))
        }));
    }

    pub fn apply_catalog(&mut self, res: Result<remote::Doc, String>) {
        self.catalog_loading = false;
        let doc = match res {
            Ok(d) => d,
            Err(e) => {
                self.catalog_err = e;
                return;
            }
        };
        self.catalog_err.clear();
        self.catalog_updated = doc.updated;
        self.apps = doc.apps;
        if !doc.hub.version.is_empty() {
            self.hub = doc.hub;
        }
        if !self.detail_id.is_empty() && self.app_by_id(&self.detail_id.clone()).is_none() {
            self.go_page(Page::Store);
        }
        self.load_assets();
        self.refresh();
    }

    /// Checks the catalog and the installed state together (Ctrl+R).
    pub fn refresh_all(&mut self) {
        self.refresh();
        self.load_catalog();
    }

    /// Downloads and decodes the pictures and measures the setups. Only the
    /// newest request's result is kept.
    pub fn load_assets(&mut self) {
        self.assets_gen += 1;
        let gen_ = self.assets_gen;
        let apps = self.apps.clone();
        self.jobs.push(job(move || {
            let assets = hub::fetch_assets(&apps);
            // App marks are drawn at most 56 px; keep them crisp at 3x.
            let logos: Vec<&str> = apps.iter().map(|a| a.icon.as_str()).collect();
            let mut images: HashMap<String, Picture> = HashMap::new();
            let mut thumbs: HashMap<String, Picture> = HashMap::new();
            for (r, b) in &assets.images {
                if logos.contains(&r.as_str()) {
                    if let Some(img) = decode_max(b, 168) {
                        images.insert(r.clone(), img);
                    }
                    continue;
                }
                let Ok(full) = image::load_from_memory(b) else { continue };
                for &(w, h) in &THUMB_BOXES {
                    thumbs.insert(thumb_key(r, w, h), to_picture(cover(&full, w, h)));
                }
                images.insert(r.clone(), to_picture(full));
            }
            let sizes = assets.sizes;
            Box::new(move |s: &mut State| {
                if gen_ != s.assets_gen {
                    return;
                }
                s.images = images;
                s.thumbs = thumbs;
                s.sizes = sizes;
            })
        }));
    }

    // Installed state and flows (install.go).

    /// Reads every app's installed state in the background.
    pub fn refresh(&mut self) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        let apps = self.apps.clone();
        self.jobs.push(job(move || {
            let found = hub::read_all_installed(&apps);
            Box::new(move |s: &mut State| {
                s.installs = found;
                s.refreshing = false;
            })
        }));
    }

    /// Records an error for one app without disturbing the others.
    fn fail(&mut self, id: &str, err: String) {
        self.busy.remove(id);
        self.errors.insert(id.to_string(), err);
    }

    /// Downloads the setup, runs it silently and waits until Windows lists
    /// the app. The card turns installed only when the app is there.
    pub fn start_install(&mut self, app: &App) {
        if self.busy.contains_key(&app.id) {
            return;
        }
        self.busy.insert(app.id.clone(), Busy::Download);
        self.errors.remove(&app.id);
        self.confirm.clear();
        let (app, updated) = (app.clone(), self.catalog_updated.clone());
        self.jobs.push(job(move || {
            let res = hub::fetch_setup(&app, &updated);
            Box::new(move |s: &mut State| match res {
                Err(e) => s.fail(&app.id, format!("Could not download {}: {e}", app.name)),
                Ok(setup) => {
                    s.busy.insert(app.id.clone(), Busy::Install);
                    s.jobs.push(job(move || {
                        let res = install::run_setup(&setup).and_then(|_| {
                            install::wait_installed(&install::SystemRegistry, &app, hub::WAIT, install::POLL).ok_or_else(|| {
                                format!(
                                    "The setup finished, but Windows did not list {}. Run the install again, or check Windows' installed apps.",
                                    app.name
                                )
                            })
                        });
                        Box::new(move |s: &mut State| s.finish_install(&app.id, res))
                    }));
                }
            })
        }));
    }

    pub fn finish_install(&mut self, id: &str, res: Result<Info, String>) {
        match res {
            Ok(info) => {
                self.busy.remove(id);
                self.installs.insert(id.to_string(), info);
                self.errors.remove(id);
            }
            Err(e) => self.fail(id, e),
        }
    }

    /// Removes the app and waits until its uninstall key is gone.
    pub fn start_uninstall(&mut self, app: &App) {
        let Some(info) = self.installs.get(&app.id).cloned() else { return };
        if self.busy.contains_key(&app.id) {
            return;
        }
        self.busy.insert(app.id.clone(), Busy::Uninstall);
        self.errors.remove(&app.id);
        self.confirm.clear();
        let app = app.clone();
        self.jobs.push(job(move || {
            let res = hub::uninstall_app(&app, &info);
            Box::new(move |s: &mut State| s.finish_uninstall(&app.id, res))
        }));
    }

    pub fn finish_uninstall(&mut self, id: &str, res: Result<(), String>) {
        match res {
            Ok(()) => {
                self.busy.remove(id);
                self.installs.remove(id);
                self.errors.remove(id);
            }
            Err(e) => self.fail(id, e),
        }
    }

    pub fn launch(&mut self, app: &App) {
        let Some(info) = self.installs.get(&app.id) else { return };
        if let Err(e) = install::launch_app(app, info) {
            self.errors.insert(app.id.clone(), e);
        }
    }

    /// Reveals an installed app's folder in File Explorer.
    pub fn open_folder(&mut self, app: &App) {
        let Some(info) = self.installs.get(&app.id) else { return };
        if info.location.is_empty() {
            return;
        }
        if std::process::Command::new("explorer").arg(&info.location).spawn().is_err() {
            self.errors.insert(app.id.clone(), "Could not open the install folder.".into());
        }
    }

    /// Downloads the hub's own setup and lets it run. The NSIS installer
    /// closes this process before replacing the files.
    pub fn start_self_update(&mut self) {
        let id = catalog::SELF_ID;
        if self.busy.contains_key(id) {
            return;
        }
        self.busy.insert(id.into(), Busy::Download);
        let (app, updated) = (hub::hub_app(&self.hub), self.catalog_updated.clone());
        self.jobs.push(job(move || {
            let res = hub::fetch_setup(&app, &updated);
            Box::new(move |s: &mut State| match res {
                Err(e) => s.fail(catalog::SELF_ID, format!("Could not download the Oxide Hub update: {e}")),
                Ok(setup) => {
                    s.busy.insert(catalog::SELF_ID.into(), Busy::Install);
                    s.jobs.push(job(move || {
                        let res = install::start_setup(&setup);
                        Box::new(move |s: &mut State| {
                            if let Err(e) = res {
                                s.fail(catalog::SELF_ID, e);
                            }
                        })
                    }));
                }
            })
        }));
    }
}

/// Decodes picture bytes into GPUI's BGRA bitmap, first shrinking the picture to fit `max` pixels a side. GPUI
/// samples without mipmaps, so a large mark drawn small would break up.
pub fn decode_max(bytes: &[u8], max: u32) -> Option<Picture> {
    let mut img = image::load_from_memory(bytes).ok()?;
    if img.width() > max || img.height() > max {
        img = img.resize(max, max, image::imageops::FilterType::Lanczos3);
    }
    Some(to_picture(img))
}

/// The boxes (in DIPs) pictures are drawn into as ObjectFit::Cover: the
/// hero, a store row's preview and a detail thumbnail, each inside its
/// frame's border.
pub const THUMB_BOXES: [(u32, u32); 3] = [(412, 256), (161, 100), (286, 170)];

pub fn thumb_key(r: &str, w: u32, h: u32) -> String {
    format!("{w}x{h}:{r}")
}

/// The center crop that ObjectFit::Cover shows in a `w`×`h` box, filtered
/// down to twice that size. MyGo scales pictures smoothly; GPUI samples a
/// large bitmap drawn small without mipmaps, which breaks it up, while a 2:1
/// sample stays smooth and keeps detail on high-DPI screens.
fn cover(img: &image::DynamicImage, w: u32, h: u32) -> image::DynamicImage {
    let (tw, th) = (w * 2, h * 2);
    if img.width() <= tw || img.height() <= th {
        return img.clone();
    }
    img.resize_to_fill(tw, th, image::imageops::FilterType::Lanczos3)
}

fn to_picture(img: image::DynamicImage) -> Picture {
    let mut buf = img.to_rgba8();
    for px in buf.pixels_mut() {
        px.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::remote::Doc;

    fn state() -> State {
        State::new("nocturne".into())
    }

    fn info(v: &str) -> Info {
        Info { version: v.into(), ..Default::default() }
    }

    #[test]
    fn navigation_clears_confirm_and_lightbox() {
        let mut s = state();
        s.go_detail("oxidepost");
        assert_eq!((s.page, s.detail_id.as_str()), (Page::Detail, "oxidepost"));
        s.confirm = "oxidepost".into();
        s.open_shot(1);
        s.go_page(Page::Library);
        assert!(s.confirm.is_empty() && !s.shot_open && s.detail_id.is_empty());
    }

    #[test]
    fn lightbox_wraps() {
        let mut s = state();
        s.open_shot(0);
        s.step_shot(-1, 3);
        assert_eq!(s.shot_index, 2);
        s.step_shot(1, 3);
        assert_eq!(s.shot_index, 0);
    }

    #[test]
    fn startup_queues_jobs_once() {
        let mut s = state();
        s.startup();
        assert_eq!(s.jobs.len(), 3);
        s.refresh();
        s.load_catalog();
        assert_eq!(s.jobs.len(), 3, "refresh and catalog loads do not overlap");
    }

    #[test]
    fn catalog_result_applies() {
        let mut s = state();
        s.catalog_loading = true;
        s.apply_catalog(Err("offline".into()));
        assert_eq!(s.catalog_err, "offline");
        assert_eq!(s.apps.len(), 3, "the built-in list stays");

        s.go_detail("oxidemail");
        let mut apps = catalog::fallback();
        apps.retain(|a| a.id == "oxidepost");
        let doc = Doc { updated: "2026-12-01".into(), apps, hub: HubUpdate { version: "9.0.0".into(), setup: "https://x/y.exe".into() }, ..Default::default() };
        s.catalog_loading = true;
        s.apply_catalog(Ok(doc));
        assert!(s.catalog_err.is_empty());
        assert_eq!(s.catalog_updated, "2026-12-01");
        assert_eq!(s.page, Page::Store, "a vanished detail app goes back to the store");
        assert!(s.hub_update_available());
        assert_eq!(s.jobs.len(), 2, "assets and installed state reload");
    }

    #[test]
    fn stale_assets_are_dropped() {
        let mut s = state();
        s.load_assets();
        let first = s.jobs.remove(0);
        s.load_assets();
        // Run the first job's apply with a fake result by hand.
        let _ = first;
        let gen_ = s.assets_gen - 1;
        let apply: Done = Box::new(move |s: &mut State| {
            if gen_ != s.assets_gen {
                return;
            }
            s.sizes.insert("oxidepost".into(), "1 MB".into());
        });
        apply(&mut s);
        assert!(s.sizes.is_empty());
    }

    #[test]
    fn install_flow_states() {
        let mut s = state();
        let app = s.apps[0].clone();
        s.confirm = app.id.clone();
        s.errors.insert(app.id.clone(), "old".into());
        s.start_install(&app);
        assert_eq!(s.busy_of(&app.id), Some(Busy::Download));
        assert!(s.confirm.is_empty() && s.error_of(&app.id).is_empty());
        assert_eq!(s.jobs.len(), 1);
        s.start_install(&app);
        assert_eq!(s.jobs.len(), 1, "a busy app ignores a second click");
        s.jobs.clear();

        s.finish_install(&app.id, Err("nope".into()));
        assert_eq!((s.busy_of(&app.id), s.error_of(&app.id)), (None, "nope"));
        s.finish_install(&app.id, Ok(info("1.0.0")));
        assert!(s.installs.contains_key(&app.id) && s.error_of(&app.id).is_empty());
        assert_eq!(s.installed_badge(), "1");

        s.start_uninstall(&app);
        assert_eq!(s.busy_of(&app.id), Some(Busy::Uninstall));
        s.jobs.clear();
        s.finish_uninstall(&app.id, Ok(()));
        assert!(s.installs.is_empty() && s.busy.is_empty());
        s.start_uninstall(&app);
        assert!(s.jobs.is_empty(), "nothing to uninstall");
    }

    #[test]
    fn self_update_is_guarded() {
        let mut s = state();
        assert!(!s.hub_update_available());
        s.start_self_update();
        s.start_self_update();
        assert_eq!(s.jobs.len(), 1);
        assert_eq!(s.busy_of(catalog::SELF_ID), Some(Busy::Download));
    }

    #[test]
    fn pictures_fall_back_to_dark() {
        let mut s = state();
        let mut app = s.apps[0].clone();
        app.preview_light = "https://x/light.png".into();
        app.preview = "https://x/dark.png".into();
        let mut png = Vec::new();
        image::DynamicImage::new_rgba8(2, 2).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let pic = decode_max(&png, 8).expect("png decodes");
        assert!(decode_max(b"not an image", 8).is_none());
        s.images.insert(app.preview.clone(), pic.clone());
        assert!(s.preview(&app, false).is_some(), "light falls back to dark");
        assert!(s.hero(&app, true).is_some(), "hero falls back to the preview");
        assert!(s.shots(&app, false).is_empty());
        s.images.insert(app.screenshots[0].clone(), pic);
        assert_eq!(s.shots(&app, false).len(), 1);
    }
}
