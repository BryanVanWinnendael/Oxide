//! Everything Oxide Post keeps between launches. The JSON layout matches the legacy Go
//! version field for field, so its `gopost.json` reads unchanged.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, HashSet};

/// Go writes a nil slice as `null`; read that back as an empty list.
fn nullable<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Writes whole floats without a fraction (`14`, not `14.0`), like Go.
fn go_f32<S: serde::Serializer>(v: &f32, s: S) -> Result<S::Ok, S::Error> {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        s.serialize_i64(*v as i64)
    } else {
        // Go prints the shortest float32 form; f32's Display does the same.
        let shortest: f64 = format!("{v}").parse().unwrap_or(*v as f64);
        s.serialize_f64(shortest)
    }
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

/// Environment values by name.
pub type Vars = HashMap<String, String>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Data {
    #[serde(default)]
    pub version: i32,
    #[serde(default, deserialize_with = "nullable")]
    pub workspaces: Vec<Workspace>,
    #[serde(rename = "activeWorkspace", default, deserialize_with = "nullable")]
    pub active_workspace: String,
    #[serde(default, deserialize_with = "nullable")]
    pub certificates: Vec<Certificate>,
    #[serde(rename = "customThemes", default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub custom_themes: Vec<CustomTheme>,
    #[serde(default, deserialize_with = "nullable")]
    pub settings: Settings,
}

/// A custom theme starts from a built-in palette, then tints the chrome and
/// optionally paints a soft gradient. Surface is the request panel's color.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomTheme {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub background: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub surface: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub accent: String,
    #[serde(default)]
    pub gradient: bool,
    #[serde(rename = "gradientPoints", default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub gradient_points: Vec<CustomGradientPoint>,
    #[serde(rename = "gradientOpacity", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub gradient_opacity: f32,
    #[serde(rename = "gradientGrain", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub gradient_grain: f32,
    /// "light", "dark" or "auto".
    #[serde(rename = "gradientMode", default, skip_serializing_if = "String::is_empty")]
    pub gradient_mode: String,
    /// "auto", "black" or "white".
    #[serde(rename = "textColor", default, skip_serializing_if = "String::is_empty")]
    pub text_color: String,
    /// The pre-mesh format, still written so older builds can open new themes.
    #[serde(rename = "gradientFrom", default, skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(rename = "gradientTo", default, skip_serializing_if = "String::is_empty")]
    pub to: String,
    #[serde(rename = "gradientAngle", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub angle: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomGradientPoint {
    #[serde(default)]
    pub color: String,
    #[serde(default, serialize_with = "go_f32")]
    pub x: f32,
    #[serde(default, serialize_with = "go_f32")]
    pub y: f32,
}

/// A separate set of collections, environments and history with its own look.
/// Theme and material of the active workspace are mirrored into Settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, deserialize_with = "nullable")]
    pub collections: Vec<Collection>,
    #[serde(default, deserialize_with = "nullable")]
    pub environments: Vec<Environment>,
    #[serde(rename = "activeEnv", default)]
    pub active_env: String,
    #[serde(rename = "openTabs", default, deserialize_with = "nullable")]
    pub open_tabs: Vec<String>,
    #[serde(rename = "activeTab", default)]
    pub active_tab: String,
    #[serde(default, deserialize_with = "nullable")]
    pub history: Vec<History>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub theme: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material: String,
}

/// A collection, or a folder when `parent_id` is set. Auth "" and "inherit"
/// use the parent's authorization.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "parentId", default, skip_serializing_if = "String::is_empty")]
    pub parent_id: String,
    #[serde(default, deserialize_with = "nullable")]
    pub requests: Vec<Request>,
    #[serde(rename = "authType", default, skip_serializing_if = "String::is_empty")]
    pub auth_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bearer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub username: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Request {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub query: Vec<KV>,
    #[serde(default, deserialize_with = "nullable")]
    pub headers: Vec<KV>,
    /// "none", "json", "text" or "xml".
    #[serde(rename = "bodyType", default)]
    pub body_type: String,
    #[serde(default)]
    pub body: String,
    /// "inherit", "none", "bearer" or "basic".
    #[serde(rename = "authType", default)]
    pub auth_type: String,
    #[serde(default)]
    pub bearer: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub description: String,
}

/// One row of headers, query parameters or environment variables.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KV {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub secret: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, deserialize_with = "nullable")]
    pub vars: Vec<KV>,
}

/// A sent request. `request` is the request as written (still inheriting),
/// so replaying it behaves like the original.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct History {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "requestId", default)]
    pub request_id: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub status: i32,
    #[serde(rename = "durationMs", default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub size: i64,
    /// RFC 3339.
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub headers: String,
    #[serde(default, deserialize_with = "nullable")]
    pub request: Request,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub accent: String,
    #[serde(rename = "timeoutMs", default)]
    pub timeout_ms: i64,
    #[serde(rename = "followRedirects", default)]
    pub follow_redirects: bool,
    #[serde(rename = "skipVerify", default)]
    pub skip_verify: bool,
    #[serde(default)]
    pub compact: bool,
    #[serde(rename = "fontSize", default, serialize_with = "go_f32")]
    pub font_size: f32,
    #[serde(rename = "persistBody", default)]
    pub persist_body: bool,
    #[serde(default)]
    pub acrylic: bool,
    /// "none", "acrylic" or "mica".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material: String,
}

/// An imported client certificate. The PFX lives in the store's
/// `certificates` folder as `file_name`; its password in the OS keychain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Certificate {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "fileName", default)]
    pub file_name: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub issuer: String,
    #[serde(rename = "notBefore", default)]
    pub not_before: String,
    #[serde(rename = "notAfter", default)]
    pub not_after: String,
    #[serde(default)]
    pub serial: String,
    #[serde(default)]
    pub fingerprint: String,
    /// Host pattern: exact, `*.suffix`, or empty for any host.
    #[serde(default)]
    pub host: String,
    #[serde(rename = "createdAt", default)]
    pub created_at: String,
    #[serde(rename = "hasPassword", default)]
    pub has_password: bool,
}

pub fn new_id(prefix: &str) -> String {
    let b = uuid::Uuid::new_v4();
    let hex: String = b.as_bytes()[..6].iter().map(|x| format!("{x:02x}")).collect();
    format!("{prefix}_{hex}")
}

/// The local time as RFC 3339, like Go's `time.Now().Format(time.RFC3339)`.
pub fn now_rfc3339() -> String {
    let z = jiff::ZonedDateTime::now();
    if z.offset().seconds() == 0 {
        z.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
    } else {
        z.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
    }
}

impl KV {
    pub fn new(prefix: &str, key: &str, value: &str) -> KV {
        KV { id: new_id(prefix), key: key.into(), value: value.into(), enabled: true, secret: false }
    }
}

impl Request {
    /// A new GET request that inherits its folder's authorization.
    pub fn blank(name: &str) -> Request {
        Request {
            id: new_id("req"),
            name: name.into(),
            method: "GET".into(),
            url: "https://httpbin.org/get".into(),
            body_type: "none".into(),
            auth_type: "inherit".into(),
            headers: vec![KV::new("h", "Accept", "application/json")],
            ..Default::default()
        }
    }
}

/// Replaces `{{name}}` and `{{ name }}` with their values. Unknown names stay.
pub fn interpolate(s: &str, vars: &Vars) -> String {
    if !s.contains("{{") {
        return s.to_string();
    }
    let mut keys: Vec<&String> = vars.keys().collect();
    keys.sort();
    let mut out = s.to_string();
    for k in keys {
        let v = &vars[k];
        out = out.replace(&format!("{{{{{k}}}}}"), v).replace(&format!("{{{{ {k} }}}}"), v);
    }
    out
}

impl Data {
    /// The workspace with this ID, falling back to the first one.
    pub fn workspace_index(&self, id: &str) -> Option<usize> {
        self.workspaces.iter().position(|w| w.id == id).or(if self.workspaces.is_empty() { None } else { Some(0) })
    }
    pub fn workspace(&self, id: &str) -> Option<&Workspace> {
        self.workspace_index(id).map(|i| &self.workspaces[i])
    }
    pub fn workspace_mut(&mut self, id: &str) -> Option<&mut Workspace> {
        self.workspace_index(id).map(|i| &mut self.workspaces[i])
    }
    /// The active workspace (or the first).
    pub fn ws(&self) -> Option<&Workspace> {
        self.workspace(&self.active_workspace)
    }
    pub fn ws_mut(&mut self) -> Option<&mut Workspace> {
        let id = self.active_workspace.clone();
        self.workspace_mut(&id)
    }
}

impl Workspace {
    pub fn collection(&self, id: &str) -> Option<&Collection> {
        self.collections.iter().find(|c| c.id == id)
    }
    pub fn collection_mut(&mut self, id: &str) -> Option<&mut Collection> {
        self.collections.iter_mut().find(|c| c.id == id)
    }

    /// The folders directly inside `parent_id`; "" is the top level.
    pub fn collection_children(&self, parent_id: &str) -> Vec<&Collection> {
        self.collections.iter().filter(|c| c.parent_id == parent_id).collect()
    }

    /// Whether `id` is `ancestor_id` or sits below it. Safe on damaged trees.
    pub fn in_subtree(&self, ancestor_id: &str, id: &str) -> bool {
        let mut seen = HashSet::new();
        let mut id = id.to_string();
        while !id.is_empty() && seen.insert(id.clone()) {
            if id == ancestor_id {
                return true;
            }
            match self.collection(&id) {
                Some(c) => id = c.parent_id.clone(),
                None => return false,
            }
        }
        false
    }

    /// "Parent / Child / Folder".
    pub fn collection_path(&self, id: &str) -> String {
        let mut names = vec![];
        let mut seen = HashSet::new();
        let mut id = id.to_string();
        while !id.is_empty() && seen.insert(id.clone()) {
            let Some(c) = self.collection(&id) else { break };
            names.push(c.name.clone());
            id = c.parent_id.clone();
        }
        names.reverse();
        names.join(" / ")
    }

    /// Requests in a collection and all its folders.
    pub fn collection_request_count(&self, id: &str) -> usize {
        fn count(w: &Workspace, cid: &str, seen: &mut HashSet<String>) -> usize {
            if !seen.insert(cid.to_string()) {
                return 0;
            }
            let Some(col) = w.collection(cid) else { return 0 };
            let mut n = col.requests.len();
            for child in w.collection_children(cid) {
                n += count(w, &child.id, seen);
            }
            n
        }
        count(self, id, &mut HashSet::new())
    }

    /// A request and the collection holding it.
    pub fn request(&self, id: &str) -> Option<(&Request, &Collection)> {
        self.collections.iter().find_map(|c| c.requests.iter().find(|r| r.id == id).map(|r| (r, c)))
    }
    pub fn request_mut(&mut self, id: &str) -> Option<&mut Request> {
        self.collections.iter_mut().find_map(|c| c.requests.iter_mut().find(|r| r.id == id))
    }

    pub fn environment(&self, id: &str) -> Option<&Environment> {
        self.environments.iter().find(|e| e.id == id)
    }
    pub fn environment_mut(&mut self, id: &str) -> Option<&mut Environment> {
        self.environments.iter_mut().find(|e| e.id == id)
    }

    /// The enabled variables of the active environment.
    pub fn active_vars(&self) -> Vars {
        let mut out = Vars::new();
        if let Some(e) = self.environment(&self.active_env) {
            for v in &e.vars {
                if v.enabled && !v.key.is_empty() {
                    out.insert(v.key.clone(), v.value.clone());
                }
            }
        }
        out
    }

    /// Drops tabs of missing or duplicate requests and fixes the active tab.
    pub fn ensure_tabs(&mut self) {
        let mut seen = HashSet::new();
        let tabs: Vec<String> = self
            .open_tabs
            .iter()
            .filter(|id| !seen.contains(*id) && self.request(id).is_some() && seen.insert((*id).clone()))
            .cloned()
            .collect();
        self.open_tabs = tabs;
        if !self.active_tab.is_empty() && !seen.contains(&self.active_tab) {
            self.active_tab.clear();
        }
        if self.active_tab.is_empty()
            && let Some(first) = self.open_tabs.first() {
                self.active_tab = first.clone();
            }
    }

    pub fn open_tab(&mut self, id: &str) {
        self.ensure_tabs();
        if !self.open_tabs.iter().any(|t| t == id) {
            self.open_tabs.push(id.to_string());
        }
        self.active_tab = id.to_string();
    }

    pub fn close_tab(&mut self, id: &str) {
        self.ensure_tabs();
        if let Some(i) = self.open_tabs.iter().position(|t| t == id) {
            self.open_tabs.remove(i);
        }
        if self.active_tab == id {
            self.active_tab = self.open_tabs.first().cloned().unwrap_or_default();
        }
    }
}

fn kv(id: &str, key: &str, value: &str, enabled: bool, secret: bool) -> KV {
    KV { id: id.into(), key: key.into(), value: value.into(), enabled, secret }
}

#[allow(clippy::too_many_arguments)]
fn req(id: &str, name: &str, method: &str, url: &str, body_type: &str, auth: &str, headers: Vec<KV>, body: &str) -> Request {
    Request {
        id: id.into(),
        name: name.into(),
        method: method.into(),
        url: url.into(),
        body_type: body_type.into(),
        auth_type: auth.into(),
        headers,
        body: body.into(),
        ..Default::default()
    }
}

pub fn default_data() -> Data {
    let mut get = req(
        "req_httpbin_get",
        "HTTPBin / Get",
        "GET",
        "{{baseUrl}}/get",
        "none",
        "inherit",
        vec![kv("h1", "Accept", "application/json", true, false)],
        "",
    );
    get.description = "A first request with an environment variable.".into();
    let personal = Workspace {
        id: "ws_personal".into(),
        name: "Personal".into(),
        collections: vec![Collection {
            id: "col_starter".into(),
            name: "Starter kit".into(),
            requests: vec![
                get,
                req(
                    "req_httpbin_post",
                    "HTTPBin / Post",
                    "POST",
                    "{{baseUrl}}/post",
                    "json",
                    "inherit",
                    vec![kv("h2", "Content-Type", "application/json", true, false)],
                    "{\n  \"hello\": \"world\",\n  \"from\": \"Oxide Post\"\n}",
                ),
                req(
                    "req_github_zen",
                    "GitHub / Zen",
                    "GET",
                    "https://api.github.com/zen",
                    "none",
                    "inherit",
                    vec![kv("h3", "Accept", "text/plain", true, false)],
                    "",
                ),
            ],
            ..Default::default()
        }],
        environments: vec![
            Environment {
                id: "env_dev".into(),
                name: "Development".into(),
                vars: vec![
                    kv("v1", "baseUrl", "https://httpbin.org", true, false),
                    kv("v2", "token", "paste-token-here", false, true),
                ],
            },
            Environment {
                id: "env_local".into(),
                name: "Local".into(),
                vars: vec![kv("v3", "baseUrl", "http://localhost:8080", true, false)],
            },
        ],
        active_env: "env_dev".into(),
        open_tabs: vec!["req_httpbin_get".into(), "req_github_zen".into()],
        active_tab: "req_httpbin_get".into(),
        history: vec![],
        theme: "nocturne".into(),
        material: "none".into(),
    };
    let mut list = req("req_acme_list", "List users", "GET", "{{baseUrl}}/users", "none", "bearer", vec![], "");
    list.bearer = "{{token}}".into();
    let mut create = req(
        "req_acme_create",
        "Create user",
        "POST",
        "{{baseUrl}}/users",
        "json",
        "bearer",
        vec![],
        "{\n  \"name\": \"Ada Lovelace\",\n  \"role\": \"admin\"\n}",
    );
    create.bearer = "{{token}}".into();
    let acme = Workspace {
        id: "ws_acme".into(),
        name: "Acme API".into(),
        collections: vec![Collection {
            id: "col_acme".into(),
            name: "Users".into(),
            requests: vec![list, create],
            ..Default::default()
        }],
        environments: vec![Environment {
            id: "env_acme_stage".into(),
            name: "Staging".into(),
            vars: vec![
                kv("v4", "baseUrl", "https://api.example.com", true, false),
                kv("v5", "token", "", true, true),
            ],
        }],
        active_env: "env_acme_stage".into(),
        open_tabs: vec!["req_acme_list".into()],
        active_tab: "req_acme_list".into(),
        history: vec![],
        theme: "nocturne".into(),
        material: "none".into(),
    };
    Data {
        version: 2,
        active_workspace: personal.id.clone(),
        workspaces: vec![personal, acme],
        certificates: vec![],
        custom_themes: vec![],
        settings: Settings {
            theme: "nocturne".into(),
            accent: "emerald".into(),
            timeout_ms: 30000,
            follow_redirects: true,
            skip_verify: false,
            compact: false,
            font_size: 14.0,
            persist_body: true,
            acrylic: false,
            material: "none".into(),
        },
    }
}

/// Built-in theme IDs; they mirror the palettes in the theme catalog.
pub const THEME_PRESET_IDS: [&str; 8] = ["nocturne", "daylight", "slate", "cocoa", "linen", "dusk", "tide", "bloom"];

pub fn is_preset_theme(id: &str) -> bool {
    THEME_PRESET_IDS.contains(&id)
}

pub fn custom_theme_by_id<'a>(themes: &'a [CustomTheme], id: &str) -> Option<&'a CustomTheme> {
    themes.iter().find(|t| t.id == id)
}

/// Whether id names System, a built-in theme, or an existing custom theme.
pub fn valid_theme(id: &str, customs: &[CustomTheme]) -> bool {
    id == "system" || is_preset_theme(id) || custom_theme_by_id(customs, id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolate_replaces_both_spellings() {
        let vars: Vars = [("baseUrl", "https://api.example.com"), ("id", "42")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(interpolate("{{baseUrl}}/users/{{id}}", &vars), "https://api.example.com/users/42");
        assert_eq!(interpolate("{{ id }}/{{nope}}", &vars), "42/{{nope}}");
    }

    #[test]
    fn default_data_has_starter_and_vars() {
        let d = default_data();
        let w = d.ws().expect("active workspace");
        assert!(!w.collections.is_empty());
        assert!(!w.active_vars()["baseUrl"].is_empty());
        assert!(!w.active_vars().contains_key("token"), "disabled variable leaked");
        assert_eq!(d.settings.accent, "emerald");
    }

    #[test]
    fn tabs_open_close_and_repair() {
        let mut d = default_data();
        let w = &mut d.workspaces[0];
        w.open_tabs = vec!["req_github_zen".into(), "gone".into(), "req_github_zen".into()];
        w.active_tab = "gone".into();
        w.ensure_tabs();
        assert_eq!(w.open_tabs, ["req_github_zen"]);
        assert_eq!(w.active_tab, "req_github_zen");
        w.open_tab("req_httpbin_post");
        assert_eq!(w.open_tabs, ["req_github_zen", "req_httpbin_post"]);
        assert_eq!(w.active_tab, "req_httpbin_post");
        w.close_tab("req_httpbin_post");
        assert_eq!(w.active_tab, "req_github_zen");
    }

    #[test]
    fn collection_tree_helpers() {
        let w = Workspace {
            collections: vec![
                Collection { id: "a".into(), name: "A".into(), requests: vec![Request::blank("r")], ..Default::default() },
                Collection { id: "b".into(), name: "B".into(), parent_id: "a".into(), requests: vec![Request::blank("r")], ..Default::default() },
                Collection { id: "c".into(), name: "C".into(), parent_id: "b".into(), ..Default::default() },
                // A loop must not hang the walkers.
                Collection { id: "x".into(), name: "X".into(), parent_id: "y".into(), ..Default::default() },
                Collection { id: "y".into(), name: "Y".into(), parent_id: "x".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        assert_eq!(w.collection_path("c"), "A / B / C");
        assert!(w.in_subtree("a", "c"));
        assert!(!w.in_subtree("c", "a"));
        assert!(!w.in_subtree("a", "x"));
        assert_eq!(w.collection_request_count("a"), 2);
        assert_eq!(w.collection_children("").len(), 1);
        assert_eq!(w.collection_request_count("x"), 0);
    }
}
