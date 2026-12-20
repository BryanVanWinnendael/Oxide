//! Talking to GitHub: the catalog document, installer sizes and downloads.
//! Port of `internal/catalog/remote.go`. Every call here blocks; run it on a
//! background thread.

use super::catalog::{App, HubUpdate, VERSION, format_size, nullable};
use reqwest::blocking::{Client, Response};
use reqwest::header;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

/// The JSON file published in each GitHub release. The order of `apps` is
/// meaningful: the first featured one is the hero on the store page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Doc {
    #[serde(rename = "schemaVersion", deserialize_with = "nullable")]
    pub schema_version: i64,
    #[serde(deserialize_with = "nullable")]
    pub updated: String,
    #[serde(deserialize_with = "nullable")]
    pub apps: Vec<App>,
    #[serde(deserialize_with = "nullable")]
    pub hub: HubUpdate,
}

/// Which HTTP client (and so which timeout) a request uses, as in Go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timeout {
    /// 25 s, the catalog document.
    Catalog,
    /// 3 min, pictures.
    Asset,
    /// 15 s, HEAD requests for setup sizes.
    Head,
    /// 15 min, installer downloads.
    Setup,
}

fn client(t: Timeout) -> &'static Client {
    static CLIENTS: [OnceLock<Client>; 4] = [OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let (i, secs) = match t {
        Timeout::Catalog => (0, 25),
        Timeout::Asset => (1, 180),
        Timeout::Head => (2, 15),
        Timeout::Setup => (3, 900),
    };
    CLIENTS[i].get_or_init(|| Client::builder().timeout(Duration::from_secs(secs)).build().unwrap_or_else(|_| Client::new()))
}

fn user_agent() -> String {
    format!("OxideHub/{VERSION}")
}

/// Fetches and validates the catalog from the latest GitHub release.
pub fn fetch() -> Result<Doc, String> {
    // The timestamp keeps GitHub's CDN from replaying yesterday's catalog.
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let raw = format!("{}?t={nanos}", super::catalog::URL);
    let b = get_bytes(Timeout::Catalog, &raw).map_err(|e| format!("Could not read the app catalog from GitHub: {e}"))?;
    let mut doc: Doc = serde_json::from_slice(&b).map_err(|e| format!("The app catalog from GitHub is not valid JSON: {e}"))?;
    validate(&mut doc).map_err(|e| format!("The app catalog from GitHub is not valid: {e}"))?;
    Ok(doc)
}

fn valid_app_id(id: &str) -> bool {
    let b = id.as_bytes();
    let ok = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    !b.is_empty() && ok(&b[0]) && b.iter().all(|c| ok(c) || *c == b'-')
}

fn valid_accent(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
}

/// Checks a catalog before the store trusts it. Trims app ids, names and
/// versions in place, as the Go build does.
pub fn validate(doc: &mut Doc) -> Result<(), String> {
    if doc.schema_version != 1 {
        return Err(format!("it uses schema {}, but this Oxide Hub understands schema 1", doc.schema_version));
    }
    if doc.apps.is_empty() {
        return Err("it contains no apps".into());
    }
    if !doc.hub.version.is_empty() || !doc.hub.setup.is_empty() {
        if doc.hub.version.is_empty() {
            return Err("the hub update needs a version".into());
        }
        if !is_https(&doc.hub.setup) {
            return Err("the hub update needs an https setup URL".into());
        }
    }
    let mut seen = std::collections::HashSet::new();
    for (i, app) in doc.apps.iter_mut().enumerate() {
        app.id = app.id.trim().to_string();
        app.name = app.name.trim().to_string();
        app.version = app.version.trim().to_string();
        if !valid_app_id(&app.id) {
            return Err(format!("app {} has an id that is not lowercase letters, digits or hyphens", i + 1));
        }
        if !seen.insert(app.id.clone()) {
            return Err(format!("app {:?} appears more than once", app.id));
        }
        if app.name.is_empty() || app.version.is_empty() {
            return Err(format!("app {:?} needs a name and a version", app.id));
        }
        if app.identifier.is_empty() || app.exe_name.is_empty() {
            return Err(format!("app {:?} needs an identifier and an exe name", app.id));
        }
        if !is_https(&app.setup) {
            return Err(format!("app {:?} needs an https setup URL", app.id));
        }
        for (label, r) in [
            ("preview", &app.preview),
            ("hero", &app.hero),
            ("icon", &app.icon),
            ("preview light", &app.preview_light),
            ("hero light", &app.hero_light),
        ] {
            if !r.is_empty() && !is_https(r) {
                return Err(format!("app {:?} has a {label} that is not an https URL", app.id));
            }
        }
        if app.screenshots.iter().any(|r| !is_https(r)) {
            return Err(format!("app {:?} has a screenshot that is not an https URL", app.id));
        }
        if app.screenshots_light.iter().any(|r| !is_https(r)) {
            return Err(format!("app {:?} has a light screenshot that is not an https URL", app.id));
        }
        if !app.accent.is_empty() && !valid_accent(&app.accent) {
            return Err(format!("app {:?} has an accent that is not a #rrggbb colour", app.id));
        }
    }
    Ok(())
}

/// The installer size shown in the store, or "" when the host won't say.
pub fn setup_size(r: &str) -> String {
    setup_length(r).map(format_size).unwrap_or_default()
}

/// Asks the host how large the installer is (HEAD, 200 and a positive
/// Content-Length), so a cached copy can be checked against it.
pub fn setup_length(r: &str) -> Option<i64> {
    if !is_https(r) {
        return None;
    }
    let resp = client(Timeout::Head).head(r).header(header::USER_AGENT, user_agent()).send().ok()?;
    if resp.status() != reqwest::StatusCode::OK {
        return None;
    }
    let n: i64 = resp.headers().get(header::CONTENT_LENGTH)?.to_str().ok()?.trim().parse().ok()?;
    (n > 0).then_some(n)
}

/// The decoded path of a URL, or "" when it does not parse.
pub fn url_path(raw: &str) -> String {
    match reqwest::Url::parse(raw) {
        Ok(u) => percent_decode(u.path()),
        Err(_) => String::new(),
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn status_text(resp: &Response) -> String {
    resp.status().to_string()
}

/// Downloads an installer to `dest` and checks it looks like a Windows exe.
pub fn download(raw: &str, dest: &Path) -> Result<(), String> {
    let mut resp = client(Timeout::Setup)
        .get(raw)
        .header(header::USER_AGENT, user_agent())
        .header(header::ACCEPT, "application/octet-stream")
        .send()
        .map_err(|e| format!("GitHub did not answer: {e}"))?;
    if resp.status() != reqwest::StatusCode::OK {
        return Err(format!("GitHub returned {}", status_text(&resp)));
    }
    let ct = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if ct.contains("text/html") {
        return Err("GitHub returned a web page instead of the installer".into());
    }
    let mut f = std::fs::File::create(dest).map_err(|e| format!("Could not save the installer: {e}"))?;
    let n = std::io::copy(&mut resp, &mut f).map_err(|e| format!("The download stopped early: {e}"))?;
    f.sync_all().map_err(|e| format!("Could not save the installer: {e}"))?;
    drop(f);
    if n < 1024 {
        return Err("the downloaded file is too small to be an installer".into());
    }
    if !setup_ok(dest) {
        return Err("GitHub did not return a Windows installer".into());
    }
    Ok(())
}

/// Accepts an existing download only when it still looks like the NSIS
/// executable a release carries: at least 1 KiB, starting with `MZ`.
pub fn setup_ok(file: &Path) -> bool {
    let Ok(st) = std::fs::metadata(file) else { return false };
    if st.is_dir() || st.len() < 1024 {
        return false;
    }
    let mut head = [0u8; 2];
    match std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut head)) {
        Ok(()) => head == *b"MZ",
        Err(_) => false,
    }
}

/// GETs a URL with the hub's user agent and no caching; non-200 is an error.
pub fn get_bytes(t: Timeout, raw: &str) -> Result<Vec<u8>, String> {
    let mut resp = client(t)
        .get(raw)
        .header(header::USER_AGENT, user_agent())
        .header(header::CACHE_CONTROL, "no-cache, no-store")
        .header(header::PRAGMA, "no-cache")
        .send()
        .map_err(|e| e.to_string())?;
    if resp.status() != reqwest::StatusCode::OK {
        return Err(format!("GitHub returned {}", status_text(&resp)));
    }
    let mut out = Vec::new();
    resp.read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// True for an absolute `https://host/...` URL.
pub fn is_https(r: &str) -> bool {
    matches!(reqwest::Url::parse(r), Ok(u) if u.scheme() == "https" && u.host_str().is_some_and(|h| !h.is_empty()))
}

/// Replaces every run of characters outside `[A-Za-z0-9._-]` with `with`
/// (Go's `CacheClean.ReplaceAllString`).
pub fn cache_clean(s: &str, with: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_run = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push_str(with);
            in_run = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::catalog::{default_hub, fallback};

    fn doc() -> Doc {
        Doc { schema_version: 1, apps: fallback(), hub: default_hub(), updated: "2026-11-28".into() }
    }

    #[test]
    fn validate_rejects_bad_catalogs() {
        let mut d = doc();
        d.schema_version = 2;
        assert!(validate(&mut d).unwrap_err().contains("schema 2"));
        let mut d = doc();
        d.apps.clear();
        assert_eq!(validate(&mut d).unwrap_err(), "it contains no apps");
        let mut d = doc();
        d.hub.setup = "http://x/y.exe".into();
        assert_eq!(validate(&mut d).unwrap_err(), "the hub update needs an https setup URL");
        let mut d = doc();
        d.apps[1].id = "OxideMail".into();
        assert!(validate(&mut d).unwrap_err().starts_with("app 2 has an id"));
        let mut d = doc();
        d.apps[1].id = "oxidepost".into();
        assert_eq!(validate(&mut d).unwrap_err(), "app \"oxidepost\" appears more than once");
        let mut d = doc();
        d.apps[0].accent = "#12345".into();
        assert!(validate(&mut d).unwrap_err().contains("accent"));
        let mut d = doc();
        d.apps[0].screenshots_light.push("preview.png".into());
        assert!(validate(&mut d).unwrap_err().contains("light screenshot"));
        let mut d = doc();
        d.hub = HubUpdate::default();
        d.apps[0].id = "  oxidepost ".into();
        validate(&mut d).unwrap();
        assert_eq!(d.apps[0].id, "oxidepost");
    }

    #[test]
    fn https_and_paths() {
        assert!(is_https("https://example.com/a.exe"));
        assert!(is_https("HTTPS://example.com"));
        assert!(!is_https("http://example.com/a.exe"));
        assert!(!is_https("preview.png"));
        assert!(!is_https(""));
        assert_eq!(url_path("https://e.com/dl/oxide%20post.exe?x=1"), "/dl/oxide post.exe");
        assert_eq!(url_path("::"), "");
        assert_eq!(cache_clean("2026-11-28T10:00:00Z", "-"), "2026-11-28T10-00-00Z");
        assert_eq!(cache_clean("a b//c", "-"), "a-b-c");
    }

    #[test]
    fn setup_ok_checks_size_and_magic() {
        let dir = std::env::temp_dir().join(format!("oxide-hub-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("a.exe");
        let mut b = vec![0u8; 2048];
        b[0] = b'M';
        b[1] = b'Z';
        std::fs::write(&exe, &b).unwrap();
        assert!(setup_ok(&exe));
        b[0] = b'<';
        std::fs::write(&exe, &b).unwrap();
        assert!(!setup_ok(&exe));
        std::fs::write(&exe, b"MZ").unwrap();
        assert!(!setup_ok(&exe));
        assert!(!setup_ok(&dir));
        assert!(!setup_ok(&dir.join("missing.exe")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
