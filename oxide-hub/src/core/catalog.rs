//! The app catalog: what the store lists, the built-in fallback, and the
//! small pure helpers around versions and sizes. Port of `internal/catalog/catalog.go`.

use serde::{Deserialize, Deserializer, Serialize};

/// The Oxide Hub running now. When the catalog lists a newer version for
/// itself, the store offers to update the hub.
pub const VERSION: &str = "1.0.0";

/// Names Oxide Hub when a synthetic app is needed to download its setup.
pub const SELF_ID: &str = "oxidehub";

const REPO_URL: &str = "https://github.com/BryanVanWinnendael/Oxide";
/// The stable address of the newest published release.
const RELEASE_BASE: &str = "https://github.com/BryanVanWinnendael/Oxide/releases/latest/download/";
/// Where the catalog lives: `catalog.json` in the latest release.
pub const URL: &str = "https://github.com/BryanVanWinnendael/Oxide/releases/latest/download/catalog.json";
/// Pictures are read from the repository, not attached to a release.
const RAW_BASE: &str = "https://raw.githubusercontent.com/BryanVanWinnendael/Oxide/main/";

/// The project's GitHub page.
pub fn repo_url() -> &'static str {
    REPO_URL
}

/// Go's JSON decoder turns `null` into the zero value; serde would fail.
pub(crate) fn nullable<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// The only information the catalog carries about Oxide Hub itself: the version
/// to compare with the running one, and its installer URL.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubUpdate {
    #[serde(deserialize_with = "nullable")]
    pub version: String,
    #[serde(deserialize_with = "nullable")]
    pub setup: String,
}

/// Used before the first catalog arrives and when GitHub cannot be reached.
pub fn default_hub() -> HubUpdate {
    HubUpdate { version: VERSION.into(), setup: release_asset("oxide-hub-setup-1.0.0-amd64.exe") }
}

pub fn release_asset(name: &str) -> String {
    format!("{RELEASE_BASE}{name}")
}

/// Points at an app's own `resources/` folder in the repository.
pub fn app_asset(id: &str, name: &str) -> String {
    let folder = match id {
        "oxidepost" => "oxide-post",
        "oxidemail" => "oxide-mail",
        "oxideboard" => "oxide-board",
        "oxidehub" => "oxide-hub",
        other => other,
    };
    format!("{RAW_BASE}{folder}/resources/{name}")
}

/// One product the hub can install. The published catalog uses absolute
/// https URLs for the setup and every picture.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    #[serde(deserialize_with = "nullable")]
    pub short: String,
    #[serde(deserialize_with = "nullable")]
    pub tagline: String,
    #[serde(deserialize_with = "nullable")]
    pub facts: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub features: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub version: String,
    #[serde(deserialize_with = "nullable")]
    pub identifier: String,
    #[serde(rename = "exe", deserialize_with = "nullable")]
    pub exe_name: String,
    #[serde(deserialize_with = "nullable")]
    pub setup: String,
    #[serde(deserialize_with = "nullable")]
    pub preview: String,
    #[serde(deserialize_with = "nullable")]
    pub hero: String,
    #[serde(deserialize_with = "nullable")]
    pub screenshots: Vec<String>,
    /// Light variants of the same pictures; optional.
    #[serde(rename = "previewLight", deserialize_with = "nullable", skip_serializing_if = "String::is_empty")]
    pub preview_light: String,
    #[serde(rename = "heroLight", deserialize_with = "nullable", skip_serializing_if = "String::is_empty")]
    pub hero_light: String,
    #[serde(rename = "screenshotsLight", deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub screenshots_light: Vec<String>,
    /// Puts the app in the large hero slot at the top of the store.
    #[serde(deserialize_with = "nullable")]
    pub featured: bool,
    /// The app's mark, shown on its tile when available.
    #[serde(deserialize_with = "nullable")]
    pub icon: String,
    /// The app's own `#rrggbb` accent colour.
    #[serde(deserialize_with = "nullable")]
    pub accent: String,
}

impl App {
    /// The preview for the active theme; falls back to the dark one.
    pub fn preview_ref(&self, dark: bool) -> &str {
        if !dark && !self.preview_light.is_empty() { &self.preview_light } else { &self.preview }
    }

    /// The hero image for the active theme.
    pub fn hero_ref(&self, dark: bool) -> &str {
        if !dark && !self.hero_light.is_empty() { &self.hero_light } else { &self.hero }
    }

    /// The gallery for the active theme.
    pub fn screenshot_refs(&self, dark: bool) -> &[String] {
        if !dark && !self.screenshots_light.is_empty() { &self.screenshots_light } else { &self.screenshots }
    }
}

/// Compares two dotted version numbers, so 1.10.0 beats 1.9.0. Missing or
/// non-numeric parts count as zero.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (l, c) = (version_parts(latest), version_parts(current));
    for i in 0..l.len().max(c.len()) {
        let x = l.get(i).copied().unwrap_or(0);
        let y = c.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn version_parts(v: &str) -> Vec<i64> {
    v.trim().split('.').map(|p| p.trim().parse::<i64>().unwrap_or(0)).collect()
}

fn fallback_app(id: &str, name: &str, short: &str, featured: bool, tagline: &str, facts: [&str; 3], features: &[&str], exe: &str, setup: &str, accent: &str) -> App {
    let a = |n: &str| app_asset(id, n);
    App {
        id: id.into(),
        name: name.into(),
        short: short.into(),
        featured,
        tagline: tagline.into(),
        facts: facts.iter().map(|s| s.to_string()).collect(),
        features: features.iter().map(|s| s.to_string()).collect(),
        version: "1.0.0".into(),
        identifier: format!("com.bryanvanwinnendael.{id}"),
        exe_name: exe.into(),
        setup: release_asset(setup),
        preview: a("preview1.png"),
        hero: a("preview1.png"),
        screenshots: vec![a("preview1.png"), a("preview2.png"), a("preview3.png")],
        preview_light: a("preview-light1.png"),
        hero_light: a("preview-light1.png"),
        screenshots_light: vec![a("preview-light1.png"), a("preview-light2.png"), a("preview-light3.png")],
        icon: a("icon.png"),
        accent: accent.into(),
    }
}

/// Keeps the store useful before the first catalog arrives and when GitHub
/// cannot be reached. Points at the same release URLs as a published catalog.
pub fn fallback() -> Vec<App> {
    vec![
        fallback_app(
            "oxidepost",
            "Oxide Post",
            "HTTP workspace",
            true,
            "Send requests, keep them in collections, and switch environments without leaving the desk.",
            ["Requests & collections", "Environments", "Local-first"],
            &[
                "Send HTTP requests: GET, POST, PUT, PATCH, DELETE and more",
                "Organise requests in collections and folders",
                "Switch between environments with variables",
                "Headers, params, body and auth per request",
                "Request history",
                "Import and export workspaces",
                "Customise the theme and look: palettes, your own themes, workspace colour and window material",
                "Local-first: no account, no cloud",
            ],
            "oxide-post.exe",
            "oxide-post-setup-1.0.0-amd64.exe",
            "#10b981",
        ),
        fallback_app(
            "oxidemail",
            "Oxide Mail",
            "Mail client",
            false,
            "A focused IMAP and SMTP client with several accounts and provider presets that set themselves up.",
            ["IMAP & SMTP", "Multiple accounts", "Provider presets"],
            &[
                "IMAP and SMTP mail",
                "Several accounts at once",
                "Provider presets that set themselves up",
                "Folders, search and attachments",
                "Customise the theme and look: palettes, your own themes, stage colour and window material",
                "Local-first: no account, no cloud",
            ],
            "oxide-mail.exe",
            "oxide-mail-setup-1.0.0-amd64.exe",
            "#2b3b79",
        ),
        fallback_app(
            "oxideboard",
            "Oxide Board",
            "Kanban boards",
            false,
            "Plan work on kanban boards, with a separate set of boards for every workspace.",
            ["Kanban boards", "Workspaces", "Local-first"],
            &[
                "Boards with lanes and cards you drag between them",
                "A separate set of boards for every workspace",
                "Labels, due dates, descriptions and checklists on cards",
                "Card limits per lane",
                "Filter cards by text or label",
                "Customise the theme and look: palettes, your own themes, workspace colour and window material",
                "Local-first: no account, no cloud",
            ],
            "oxide-board.exe",
            "oxide-board-setup-1.0.0-amd64.exe",
            "#ff7058",
        ),
    ]
}

/// The catalog's featured section, in catalog order.
pub fn featured(apps: &[App]) -> Vec<&App> {
    apps.iter().filter(|a| a.featured).collect()
}

/// The size of a setup the way a store lists a download: one decimal below
/// ten megabytes.
pub fn format_size(n: i64) -> String {
    let mb = n as f64 / (1024.0 * 1024.0);
    if mb >= 9.95 { format!("{mb:.0} MB") } else { format!("{mb:.1} MB") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::remote::{Doc, is_https, validate};

    /// The catalog checked here is the exact file that gets attached to a release.
    #[test]
    fn published_catalog_is_valid() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("catalog.json");
        let b = std::fs::read(&path).expect("read catalog.json");
        let mut doc: Doc = serde_json::from_slice(&b).expect("decode catalog.json");
        validate(&mut doc).expect("catalog.json is not publishable");
        assert!(!doc.apps.is_empty(), "catalog.json contains no apps");
        let feat = featured(&doc.apps);
        assert!(!feat.is_empty(), "catalog.json should mark at least one app as featured");
        assert_eq!(feat[0].id, "oxidepost", "expected Oxide Post to be featured");
        for app in &doc.apps {
            assert!(
                !app.preview_light.is_empty() && !app.hero_light.is_empty() && !app.screenshots_light.is_empty(),
                "app {:?} has no light-mode pictures",
                app.id
            );
            assert_eq!(app.preview_ref(false), app.preview_light);
            assert_eq!(app.preview_ref(true), app.preview);
            assert_eq!(app.screenshot_refs(false).len(), app.screenshots_light.len());
        }
        assert!(!doc.hub.version.is_empty() && is_https(&doc.hub.setup), "catalog.json needs a hub version and an https setup URL");
    }

    #[test]
    fn is_newer_cases() {
        let cases = [
            ("1.1.0", "1.0.0", true),
            ("1.0.1", "1.0.0", true),
            ("1.10.0", "1.9.0", true),
            ("1.0.0", "1.0.0", false),
            ("1.0.0", "1.1.0", false),
            ("", "1.0.0", false),
        ];
        for (latest, current, want) in cases {
            assert_eq!(is_newer(latest, current), want, "is_newer({latest:?}, {current:?})");
        }
    }

    /// An older catalog without light fields keeps its single picture in both modes.
    #[test]
    fn theme_refs_fall_back_to_dark() {
        let app = App { id: "demo".into(), preview: "dark.png".into(), hero: "hero.png".into(), screenshots: vec!["one.png".into()], ..Default::default() };
        assert_eq!(app.preview_ref(false), "dark.png");
        assert_eq!(app.hero_ref(false), "hero.png");
        assert_eq!(app.screenshot_refs(false), ["one.png".to_string()]);
    }

    #[test]
    fn fallback_is_valid() {
        let mut doc = Doc { schema_version: 1, apps: fallback(), hub: default_hub(), ..Default::default() };
        validate(&mut doc).unwrap();
        assert_eq!(featured(&doc.apps).len(), 1);
        assert_eq!(app_asset("oxidemail", "icon.png"), "https://raw.githubusercontent.com/BryanVanWinnendael/Oxide/main/oxide-mail/resources/icon.png");
        assert_eq!(app_asset("other", "x"), "https://raw.githubusercontent.com/BryanVanWinnendael/Oxide/main/other/resources/x");
    }

    #[test]
    fn format_size_cases() {
        assert_eq!(format_size(1024 * 1024 * 3 / 2), "1.5 MB");
        assert_eq!(format_size(1024 * 1024 * 12), "12 MB");
        assert_eq!(format_size((9.96 * 1024.0 * 1024.0) as i64), "10 MB");
    }

    #[test]
    fn decodes_nulls_and_missing_fields() {
        let app: App = serde_json::from_str(r#"{"id":"x","facts":null,"exe":"x.exe","unknown":1}"#).unwrap();
        assert!(app.facts.is_empty());
        assert_eq!(app.exe_name, "x.exe");
    }
}
