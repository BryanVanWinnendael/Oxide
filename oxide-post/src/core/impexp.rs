//! Import from Postman, Yaak, Insomnia, Hoppscotch and cURL, export as a Go
//! Post backup or a Postman v2.1 collection. Parsing only; file dialogs and
//! confirmations live in the UI.

use super::model::*;
use super::query::{parse_query, sync_url_query};
use super::store::{go_json, normalize};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// The common shape every importer produces. A collection's `parent` is an
/// index into `collections`, or -1 for a root.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exchange {
    pub collections: Vec<ExchangeCollection>,
    pub environments: Vec<ExchangeEnvironment>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExchangeCollection {
    pub name: String,
    pub parent: i64,
    pub requests: Vec<ExchangeRequest>,
    /// Empty means inherit.
    pub auth_type: String,
    pub bearer: String,
    pub username: String,
    pub password: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExchangeEnvironment {
    pub name: String,
    pub vars: Vec<ExchangeKV>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExchangeRequest {
    pub name: String,
    pub method: String,
    pub url: String,
    pub description: String,
    pub headers: Vec<ExchangeKV>,
    pub query: Vec<ExchangeKV>,
    pub body: String,
    pub body_type: String,
    pub auth_type: String,
    pub bearer: String,
    pub username: String,
    pub password: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExchangeKV {
    pub key: String,
    pub value: String,
    pub enabled: bool,
    pub secret: bool,
}

fn ekv(key: &str, value: &str, enabled: bool) -> ExchangeKV {
    ExchangeKV { key: key.into(), value: value.into(), enabled, secret: false }
}

impl Exchange {
    /// (requests, environments).
    pub fn counts(&self) -> (usize, usize) {
        (self.collections.iter().map(|c| c.requests.len()).sum(), self.environments.len())
    }
}

// Loose readers: absent or oddly typed fields read as empty.
fn jstr(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}
fn jmap(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v.and_then(Value::as_object)
}
fn jarr(v: Option<&Value>) -> &[Value] {
    v.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}
fn jbool(v: Option<&Value>) -> bool {
    v.and_then(Value::as_bool).unwrap_or(false)
}
static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);
fn jmap_or_empty(v: Option<&Value>) -> &Map<String, Value> {
    jmap(v).unwrap_or(&EMPTY)
}

pub fn looks_like_json(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with('{') || s.starts_with('[')) && serde_json::from_str::<serde::de::IgnoredAny>(s).is_ok()
}

/// Names the format of a file well enough to pick a parser: "oxidepost",
/// "postman", "postman-env", "yaak", "insomnia", "hoppscotch", "curl" or "".
pub fn import_format(data: &[u8]) -> &'static str {
    let t = data.trim_ascii();
    if t.is_empty() {
        return "";
    }
    if t[0] == b'[' {
        if let Ok(Value::Array(arr)) = serde_json::from_slice::<Value>(t)
            && arr.first().and_then(Value::as_object).is_some_and(|m| m.contains_key("_type"))
                && arr.iter().all(Value::is_object)
            {
                return "insomnia";
            }
        return "";
    }
    let root = match serde_json::from_slice::<Value>(t) {
        Ok(Value::Object(m)) => m,
        _ => {
            if t.windows(5).any(|w| w == b"curl ") {
                return "curl";
            }
            return "";
        }
    };
    // "go-post" marks backups written before the rename.
    if matches!(jstr(root.get("format")), "oxide-post" | "go-post") {
        return "oxidepost";
    }
    if let Some(res) = root.get("resources") {
        if jmap(Some(res)).is_some_and(|m| m.contains_key("httpRequests")) {
            return "yaak";
        }
        if res.is_array() {
            return "insomnia";
        }
    }
    if root.contains_key("item") {
        return "postman";
    }
    if root.contains_key("values") {
        return "postman-env";
    }
    if root.contains_key("requests") {
        return "hoppscotch";
    }
    ""
}

/// What a toast calls the file it just read.
pub fn import_format_label(format: &str) -> &'static str {
    match format {
        "oxidepost" => "Oxide Post backup",
        "postman" => "Postman collection",
        "postman-env" => "Postman environment",
        "yaak" => "Yaak workspace",
        "insomnia" => "Insomnia collection",
        "hoppscotch" => "Hoppscotch collection",
        "curl" => "cURL commands",
        _ => "file",
    }
}

/// Parses any supported file. An Oxide Post backup returns an empty exchange:
/// restore it with `parse_backup` instead.
pub fn parse_import(data: &[u8]) -> anyhow::Result<(Exchange, &'static str)> {
    let data = data.trim_ascii();
    let format = import_format(data);
    match format {
        "" => anyhow::bail!("this does not look like a supported HTTP client export"),
        "oxidepost" => {
            parse_backup(data)?;
            return Ok((Exchange::default(), format));
        }
        "curl" => return Ok((parse_curl(&String::from_utf8_lossy(data)), format)),
        _ => {}
    }
    let root: Map<String, Value> = if data[0] == b'[' {
        let arr: Value = serde_json::from_slice(data)?;
        Map::from_iter([("resources".to_string(), arr)])
    } else {
        serde_json::from_slice(data)?
    };
    let x = match format {
        "postman" => parse_postman(&root),
        "postman-env" => parse_postman_environment(&root),
        "yaak" => parse_yaak(&root),
        "insomnia" => parse_insomnia(jarr(root.get("resources"))),
        _ => parse_hoppscotch(&root),
    };
    Ok((x, format))
}

/// Postman collection v2.1: folders are items with their own `item` array.
fn parse_postman(root: &Map<String, Value>) -> Exchange {
    let mut name = jstr(jmap_or_empty(root.get("info")).get("name")).to_string();
    if name.is_empty() {
        name = "Imported collection".into();
    }
    let (auth_type, bearer, username, password) = parse_generic_auth(jmap_or_empty(root.get("auth")));
    let mut x = Exchange {
        collections: vec![ExchangeCollection { name: name.clone(), parent: -1, auth_type, bearer, username, password, ..Default::default() }],
        ..Default::default()
    };
    for item in jarr(root.get("item")) {
        parse_postman_item(item, &mut x, 0);
    }
    let vars = parse_kvs(jarr(root.get("variable")), "key", "value", "disabled");
    if !vars.is_empty() {
        x.environments.push(ExchangeEnvironment { name: format!("{name} variables"), vars });
    }
    x
}

fn parse_postman_item(item: &Value, x: &mut Exchange, parent: usize) {
    let Some(m) = item.as_object() else { return };
    if !jarr(m.get("item")).is_empty() {
        let idx = x.collections.len();
        let mut name = jstr(m.get("name")).to_string();
        if name.is_empty() {
            name = "Folder".into();
        }
        let (auth_type, bearer, username, password) = parse_generic_auth(jmap_or_empty(m.get("auth")));
        x.collections.push(ExchangeCollection {
            name,
            parent: parent as i64,
            auth_type,
            bearer,
            username,
            password,
            ..Default::default()
        });
        for child in jarr(m.get("item")) {
            parse_postman_item(child, x, idx);
        }
        return;
    }
    let req = jmap_or_empty(m.get("request"));
    if req.is_empty() {
        return;
    }
    let mut r = ExchangeRequest {
        name: jstr(m.get("name")).into(),
        method: jstr(req.get("method")).to_uppercase(),
        description: jstr(req.get("description")).into(),
        ..Default::default()
    };
    match req.get("url") {
        Some(Value::String(u)) => r.url = u.clone(),
        Some(Value::Object(u)) => {
            r.url = jstr(u.get("raw")).into();
            for q in jarr(u.get("query")).iter().filter_map(Value::as_object) {
                if jstr(q.get("key")).is_empty() {
                    continue;
                }
                r.query.push(ekv(jstr(q.get("key")), jstr(q.get("value")), !jbool(q.get("disabled"))));
            }
        }
        _ => {}
    }
    r.headers = parse_kvs(jarr(req.get("header")), "key", "value", "disabled");
    let body = jmap_or_empty(req.get("body"));
    match jstr(body.get("mode")) {
        "raw" => r.body = jstr(body.get("raw")).into(),
        "urlencoded" => r.body = encode_kvs(&parse_kvs(jarr(body.get("urlencoded")), "key", "value", "disabled")),
        "formdata" => r.body = encode_kvs(&parse_kvs(jarr(body.get("formdata")), "key", "value", "disabled")),
        _ => {}
    }
    let language = jstr(jmap_or_empty(jmap_or_empty(body.get("options")).get("raw")).get("language"));
    if language == "json" || language == "graphql" || looks_like_json(&r.body) {
        r.body_type = "json".into();
    }
    (r.auth_type, r.bearer, r.username, r.password) = parse_generic_auth(jmap_or_empty(req.get("auth")));
    if r.name.is_empty() {
        r.name = format!("{} {}", r.method, r.url);
    }
    x.collections[parent].requests.push(r);
}

fn parse_postman_environment(root: &Map<String, Value>) -> Exchange {
    let mut name = jstr(root.get("name")).to_string();
    if name.is_empty() {
        name = "Imported variables".into();
    }
    let vars = parse_kvs(jarr(root.get("values")), "key", "value", "disabled");
    Exchange { environments: vec![ExchangeEnvironment { name, vars }], ..Default::default() }
}

/// Yaak's workspace export. Resources come newest first, so every folder gets
/// an index before parents are resolved.
fn parse_yaak(root: &Map<String, Value>) -> Exchange {
    let res = jmap_or_empty(root.get("resources"));
    let mut x = Exchange::default();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    for m in jarr(res.get("workspaces")).iter().filter_map(Value::as_object) {
        let mut name = jstr(m.get("name")).to_string();
        if name.is_empty() {
            name = "Imported workspace".into();
        }
        by_id.insert(jstr(m.get("id")).into(), x.collections.len());
        x.collections.push(ExchangeCollection { name, parent: -1, ..Default::default() });
    }
    let mut folder_maps: Vec<&Map<String, Value>> = jarr(res.get("folders")).iter().filter_map(Value::as_object).collect();
    // Sidebar order: sortPriority, then creation date.
    folder_maps.sort_by(|a, b| yaak_order(a, b));
    let mut folders = vec![];
    for m in folder_maps {
        let mut name = jstr(m.get("name")).to_string();
        if name.is_empty() {
            name = "Folder".into();
        }
        let idx = x.collections.len();
        by_id.insert(jstr(m.get("id")).into(), idx);
        x.collections.push(ExchangeCollection { name, parent: -1, ..Default::default() });
        let workspace = by_id.get(jstr(m.get("workspaceId"))).copied().unwrap_or(0);
        folders.push((idx, workspace, m));
    }
    for (idx, workspace, m) in folders {
        let parent = match by_id.get(jstr(m.get("folderId"))) {
            Some(&p) if p != idx => p,
            _ => workspace,
        };
        x.collections[idx].parent = parent as i64;
    }
    let mut requests: Vec<(usize, &Map<String, Value>)> = jarr(res.get("httpRequests"))
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|m| {
            let idx = by_id.get(jstr(m.get("folderId"))).or_else(|| by_id.get(jstr(m.get("workspaceId"))))?;
            Some((*idx, m))
        })
        .collect();
    requests.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| yaak_order(a.1, b.1)));
    for (idx, m) in requests {
        let body = jmap_or_empty(m.get("body"));
        let mut req = ExchangeRequest {
            name: jstr(m.get("name")).into(),
            method: jstr(m.get("method")).to_uppercase(),
            url: jstr(m.get("url")).into(),
            description: jstr(m.get("description")).into(),
            body: jstr(body.get("text")).into(),
            headers: parse_kvs(jarr(m.get("headers")), "name", "value", "disabled"),
            ..Default::default()
        };
        for p in jarr(m.get("urlParameters")).iter().filter_map(Value::as_object) {
            if jstr(p.get("name")).is_empty() {
                continue;
            }
            let enabled = p.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            req.query.push(ekv(jstr(p.get("name")), jstr(p.get("value")), enabled));
        }
        if jstr(m.get("bodyType")) == "application/json" || looks_like_json(&req.body) {
            req.body_type = "json".into();
        }
        (req.auth_type, req.bearer, req.username, req.password) = parse_generic_auth(jmap_or_empty(m.get("authentication")));
        if req.auth_type.is_empty() {
            req.auth_type = normalize_auth(jstr(m.get("authenticationType"))).into();
        }
        if req.name.is_empty() {
            req.name = format!("{} {}", req.method, req.url);
        }
        x.collections[idx].requests.push(req);
    }
    for m in jarr(res.get("environments")).iter().filter_map(Value::as_object) {
        let vars = parse_enabled_kvs(jarr(m.get("variables")), "name", "value");
        let mut name = jstr(m.get("name")).to_string();
        if name.is_empty() {
            name = "Imported environment".into();
        }
        x.environments.push(ExchangeEnvironment { name, vars });
    }
    x
}

fn yaak_order(a: &Map<String, Value>, b: &Map<String, Value>) -> std::cmp::Ordering {
    let ap = a.get("sortPriority").and_then(Value::as_f64).unwrap_or(0.0);
    let bp = b.get("sortPriority").and_then(Value::as_f64).unwrap_or(0.0);
    ap.partial_cmp(&bp)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then_with(|| jstr(a.get("createdAt")).cmp(jstr(b.get("createdAt"))))
}

/// Insomnia's flat resource list: workspaces and request groups become
/// collections, requests are placed by parentId.
fn parse_insomnia(resources: &[Value]) -> Exchange {
    let mut x = Exchange::default();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let of_type = |t: &'static str| resources.iter().filter_map(Value::as_object).filter(move |m| jstr(m.get("_type")) == t);
    for m in of_type("workspace") {
        by_id.insert(jstr(m.get("_id")).into(), x.collections.len());
        x.collections.push(ExchangeCollection { name: insomnia_name(m), parent: -1, ..Default::default() });
    }
    for m in of_type("request_group") {
        let parent = by_id.get(jstr(m.get("parentId"))).copied().unwrap_or(0);
        by_id.insert(jstr(m.get("_id")).into(), x.collections.len());
        x.collections.push(ExchangeCollection { name: insomnia_name(m), parent: parent as i64, ..Default::default() });
    }
    if x.collections.is_empty() {
        x.collections.push(ExchangeCollection { name: "Imported collection".into(), parent: -1, ..Default::default() });
    }
    for m in of_type("request") {
        let idx = by_id.get(jstr(m.get("parentId"))).copied().unwrap_or(0);
        let body = jmap_or_empty(m.get("body"));
        let mut req = ExchangeRequest {
            name: insomnia_name(m),
            method: jstr(m.get("method")).to_uppercase(),
            url: jstr(m.get("url")).into(),
            description: jstr(m.get("description")).into(),
            body: jstr(body.get("text")).into(),
            headers: parse_kvs(jarr(m.get("headers")), "name", "value", "disabled"),
            ..Default::default()
        };
        if jstr(body.get("mimeType")).contains("json") || looks_like_json(&req.body) {
            req.body_type = "json".into();
        }
        let auth = jmap_or_empty(m.get("authentication"));
        (req.auth_type, req.bearer, req.username, req.password) = parse_generic_auth(auth);
        if req.auth_type.is_empty() {
            req.auth_type = normalize_auth(jstr(auth.get("type"))).into();
        }
        x.collections[idx].requests.push(req);
    }
    for m in of_type("environment") {
        let data = jmap_or_empty(m.get("data"));
        let mut keys: Vec<&String> = data.keys().collect();
        keys.sort();
        let mut vars: Vec<ExchangeKV> = keys.into_iter().map(|k| ekv(k, jstr(data.get(k)), true)).collect();
        for v in jarr(m.get("variables")).iter().filter_map(Value::as_object) {
            vars.push(ekv(jstr(v.get("name")), jstr(v.get("value")), jbool(v.get("enabled"))));
        }
        x.environments.push(ExchangeEnvironment { name: insomnia_name(m), vars });
    }
    x
}

fn insomnia_name(m: &Map<String, Value>) -> String {
    match jstr(m.get("name")) {
        "" => "Imported item".into(),
        n => n.into(),
    }
}

/// Hoppscotch's simple collection export with a `requests` array.
fn parse_hoppscotch(root: &Map<String, Value>) -> Exchange {
    let mut name = jstr(jmap_or_empty(root.get("info")).get("name")).to_string();
    if name.is_empty() {
        name = jstr(root.get("name")).into();
    }
    if name.is_empty() {
        name = "Imported collection".into();
    }
    let mut col = ExchangeCollection { name, parent: -1, ..Default::default() };
    for m in jarr(root.get("requests")).iter().filter_map(Value::as_object) {
        let mut url = jstr(m.get("endpoint")).to_string();
        if url.is_empty() {
            url = jstr(m.get("url")).into();
        }
        let mut req = ExchangeRequest {
            name: jstr(m.get("name")).into(),
            method: jstr(m.get("method")).to_uppercase(),
            url,
            headers: parse_kvs(jarr(m.get("headers")), "key", "value", "disabled"),
            body: jstr(jmap_or_empty(m.get("body")).get("raw")).into(),
            ..Default::default()
        };
        if looks_like_json(&req.body) {
            req.body_type = "json".into();
        }
        if req.name.is_empty() {
            req.name = format!("{} {}", req.method, req.url);
        }
        col.requests.push(req);
    }
    Exchange { collections: vec![col], ..Default::default() }
}

/// Rows whose flag field means "disabled" (a non-bool flag is ignored).
fn parse_kvs(rows: &[Value], key_field: &str, value_field: &str, flag_field: &str) -> Vec<ExchangeKV> {
    rows.iter()
        .filter_map(Value::as_object)
        .filter(|m| !jstr(m.get(key_field)).is_empty())
        .map(|m| {
            let enabled = !m.get(flag_field).and_then(Value::as_bool).unwrap_or(false);
            ekv(jstr(m.get(key_field)), jstr(m.get(value_field)), enabled)
        })
        .collect()
}

/// Rows whose `enabled` flag means enabled, defaulting to true.
fn parse_enabled_kvs(rows: &[Value], key_field: &str, value_field: &str) -> Vec<ExchangeKV> {
    rows.iter()
        .filter_map(Value::as_object)
        .filter(|m| !jstr(m.get(key_field)).is_empty())
        .map(|m| ekv(jstr(m.get(key_field)), jstr(m.get(value_field)), m.get("enabled").and_then(Value::as_bool).unwrap_or(true)))
        .collect()
}

fn encode_kvs(rows: &[ExchangeKV]) -> String {
    rows.iter().filter(|r| r.enabled).map(|r| format!("{}={}", r.key, r.value)).collect::<Vec<_>>().join("&")
}

fn normalize_auth(t: &str) -> &'static str {
    match t.trim().to_lowercase().as_str() {
        "bearer" | "oauth2" => "bearer",
        "basic" => "basic",
        "none" | "noauth" | "no_auth" => "none",
        _ => "",
    }
}

/// (type, bearer, username, password) from Postman's `{type, bearer: [{key, value}]}`
/// or a flat `{type, token, username, password}` object.
fn parse_generic_auth(auth: &Map<String, Value>) -> (String, String, String, String) {
    let auth_type = normalize_auth(jstr(auth.get("type")));
    let (mut bearer, mut username, mut password) = (String::new(), String::new(), String::new());
    for m in jarr(auth.get(auth_type)).iter().filter_map(Value::as_object) {
        let v = jstr(m.get("value")).to_string();
        match jstr(m.get("key")) {
            "token" => bearer = v,
            "username" => username = v,
            "password" => password = v,
            _ => {}
        }
    }
    for (k, v) in auth {
        let slot = match k.to_lowercase().as_str() {
            "token" => &mut bearer,
            "username" | "user" => &mut username,
            "password" => &mut password,
            _ => continue,
        };
        if slot.is_empty() {
            *slot = jstr(Some(v)).into();
        }
    }
    (auth_type.into(), bearer, username, password)
}

impl Workspace {
    /// Adds imported collections and environments. Existing requests are
    /// never touched, so an import is safe to run twice. Returns
    /// (collections, requests, environments) added.
    pub fn apply_import(&mut self, x: &Exchange) -> (usize, usize, usize) {
        // Reserve every ID first: a nested folder may come before its parent.
        let ids: Vec<String> = x.collections.iter().map(|_| new_id("col")).collect();
        let mut requests = 0;
        for (i, col) in x.collections.iter().enumerate() {
            let name = match col.name.trim() {
                "" => "Imported collection".to_string(),
                n => n.to_string(),
            };
            let parent = usize::try_from(col.parent).ok().and_then(|p| ids.get(p)).cloned().unwrap_or_default();
            requests += col.requests.len();
            self.collections.push(Collection {
                id: ids[i].clone(),
                name,
                parent_id: parent,
                requests: col.requests.iter().map(import_request).collect(),
                auth_type: col.auth_type.clone(),
                bearer: col.bearer.clone(),
                username: col.username.clone(),
                password: col.password.clone(),
            });
        }
        for e in &x.environments {
            let name = match e.name.trim() {
                "" => "Imported environment".to_string(),
                n => n.to_string(),
            };
            let vars = e
                .vars
                .iter()
                .filter(|v| !v.key.trim().is_empty())
                .map(|v| KV { id: new_id("v"), key: v.key.clone(), value: v.value.clone(), enabled: v.enabled, secret: v.secret })
                .collect();
            self.environments.push(Environment { id: new_id("env"), name, vars });
        }
        (x.collections.len(), requests, x.environments.len())
    }
}

fn import_request(r: &ExchangeRequest) -> Request {
    let mut name = r.name.trim().to_string();
    if name.is_empty() {
        name = format!("{} {}", r.method, r.url).trim().to_string();
    }
    if name.is_empty() {
        name = "Imported request".into();
    }
    let method = match r.method.trim().to_uppercase() {
        m if m.is_empty() => "GET".to_string(),
        m => m,
    };
    let query = if r.query.is_empty() { query_from_url(&r.url) } else { r.query.clone() };
    let body_type = if !r.body_type.is_empty() {
        r.body_type.clone()
    } else if looks_like_json(&r.body) {
        "json".into()
    } else if !r.body.trim().is_empty() {
        "text".into()
    } else {
        "none".into()
    };
    // No auth in the file means "inherit from the folder", as in Postman.
    let auth_type = if r.auth_type.is_empty() { "inherit".to_string() } else { r.auth_type.clone() };
    let mut req = Request {
        id: new_id("req"),
        name,
        method,
        url: r.url.clone(),
        body_type,
        body: r.body.clone(),
        auth_type,
        bearer: r.bearer.clone(),
        username: r.username.clone(),
        password: r.password.clone(),
        description: r.description.clone(),
        headers: r
            .headers
            .iter()
            .map(|h| KV { id: new_id("h"), key: h.key.clone(), value: h.value.clone(), enabled: h.enabled, secret: h.secret })
            .collect(),
        query: query
            .iter()
            .map(|q| KV { id: new_id("q"), key: q.key.clone(), value: q.value.clone(), enabled: q.enabled, secret: false })
            .collect(),
    };
    // Show the rows in the URL too, so both sides match from the first frame.
    sync_url_query(&mut req);
    req
}

/// The inline query of a URL as rows, sorted by key; none on a bad query.
fn query_from_url(raw: &str) -> Vec<ExchangeKV> {
    let Some(i) = raw.find('?') else { return vec![] };
    let Ok(pairs) = parse_query(&raw[i + 1..]) else { return vec![] };
    let mut out: Vec<ExchangeKV> = pairs.iter().map(|(k, v)| ekv(k, v, true)).collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// The Oxide Post exchange format: the persisted Data with a marker.
#[derive(serde::Serialize, serde::Deserialize)]
struct BackupFile {
    #[serde(default)]
    format: String,
    #[serde(default)]
    version: i32,
    #[serde(default)]
    data: Data,
}

pub fn backup_json(d: &Data) -> anyhow::Result<String> {
    go_json(&BackupFile { format: "oxide-post".into(), version: 1, data: d.clone() })
}

/// Reads an Oxide Post backup for a full restore (after the user confirms).
pub fn parse_backup(bytes: &[u8]) -> anyhow::Result<Data> {
    let b: BackupFile = serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("This Oxide Post backup is not valid."))?;
    let mut d = b.data;
    if d.workspaces.is_empty() || d.active_workspace.is_empty() {
        anyhow::bail!("the backup has no workspaces");
    }
    normalize(&mut d);
    Ok(d)
}

/// An object with keys in sorted order, as Go writes maps.
fn obj<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    let mut pairs: Vec<(&str, Value)> = pairs.into();
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// Inserts keeping the sorted order even with serde_json's preserve_order.
fn insert_sorted(v: &mut Value, key: &str, value: Value) {
    if let Value::Object(m) = v {
        let mut all: Vec<(String, Value)> = std::mem::take(m).into_iter().collect();
        all.push((key.into(), value));
        all.sort_by(|a, b| a.0.cmp(&b.0));
        *m = all.into_iter().collect();
    }
}

/// The active workspace as a Postman v2.1 collection; the active
/// environment's enabled values become collection variables.
pub fn postman_collection(d: &Data) -> anyhow::Result<String> {
    let w = d.ws().ok_or_else(|| anyhow::anyhow!("no active workspace to export"))?;
    let info = obj([
        ("name", Value::from(format!("{} (Oxide Post)", w.name))),
        ("schema", Value::from("https://schema.getpostman.com/json/collection/v2.1.0/collection.json")),
    ]);
    let items: Vec<Value> = w.collections.iter().filter(|c| c.parent_id.is_empty()).map(|c| postman_item(c, &w.collections)).collect();
    let mut root = obj([("info", info), ("item", Value::Array(items))]);
    if let Some(env) = w.environment(&w.active_env) {
        let vars: Vec<Value> = env
            .vars
            .iter()
            .filter(|v| v.enabled && !v.key.is_empty())
            .map(|v| obj([("key", v.key.clone().into()), ("value", v.value.clone().into()), ("type", "string".into())]))
            .collect();
        if !vars.is_empty() {
            insert_sorted(&mut root, "variable", Value::Array(vars));
        }
    }
    go_json(&root)
}

fn postman_item(c: &Collection, all: &[Collection]) -> Value {
    let mut items: Vec<Value> = all.iter().filter(|x| x.parent_id == c.id).map(|x| postman_item(x, all)).collect();
    items.extend(c.requests.iter().map(|r| obj([("name", r.name.clone().into()), ("request", postman_request(r))])));
    let mut item = obj([("name", c.name.clone().into()), ("item", Value::Array(items))]);
    if let Some(auth) = postman_auth(&c.auth_type, &c.bearer, &c.username, &c.password) {
        insert_sorted(&mut item, "auth", auth);
    }
    item
}

fn postman_request(r: &Request) -> Value {
    let mut url = obj([("raw", r.url.clone().into())]);
    let query: Vec<Value> = r
        .query
        .iter()
        .filter(|p| !p.key.is_empty())
        .map(|p| obj([("key", p.key.clone().into()), ("value", p.value.clone().into()), ("disabled", (!p.enabled).into())]))
        .collect();
    if !query.is_empty() {
        insert_sorted(&mut url, "query", Value::Array(query));
    }
    let headers: Vec<Value> = r
        .headers
        .iter()
        .filter(|h| !h.key.is_empty())
        .map(|h| obj([("key", h.key.clone().into()), ("value", h.value.clone().into()), ("disabled", (!h.enabled).into())]))
        .collect();
    let mut req = obj([
        ("method", r.method.clone().into()),
        ("header", Value::Array(headers)),
        ("url", url),
        ("description", r.description.clone().into()),
    ]);
    if !r.body.is_empty() {
        let body = obj([
            ("mode", "raw".into()),
            ("raw", r.body.clone().into()),
            ("options", obj([("raw", obj([("language", r.body_type.clone().into())]))])),
        ]);
        insert_sorted(&mut req, "body", body);
    }
    if let Some(auth) = postman_auth(&r.auth_type, &r.bearer, &r.username, &r.password) {
        insert_sorted(&mut req, "auth", auth);
    }
    req
}

/// One authorization block; inheriting requests and folders have none.
fn postman_auth(auth_type: &str, bearer: &str, username: &str, password: &str) -> Option<Value> {
    let entry = |k: &str, v: &str| obj([("key", k.into()), ("value", v.into()), ("type", "string".into())]);
    match auth_type {
        "none" => Some(obj([("type", "noauth".into())])),
        "bearer" => Some(obj([("type", "bearer".into()), ("bearer", Value::Array(vec![entry("token", bearer)]))])),
        "basic" => Some(obj([
            ("type", "basic".into()),
            ("basic", Value::Array(vec![entry("username", username), entry("password", password)])),
        ])),
        _ => None,
    }
}

/// One or more curl commands, with backslash line continuations.
pub fn parse_curl(data: &str) -> Exchange {
    let data = data.replace("\\\r\n", " ").replace("\\\n", " ");
    let mut col = ExchangeCollection { name: "cURL import".into(), parent: -1, ..Default::default() };
    for line in data.lines().map(str::trim).filter(|l| l.starts_with("curl ")) {
        let r = parse_curl_command(&shell_tokens(line));
        if !r.url.is_empty() {
            col.requests.push(r);
        }
    }
    if col.requests.is_empty() {
        return Exchange::default();
    }
    Exchange { collections: vec![col], ..Default::default() }
}

fn shell_tokens(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in s.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    started = true;
                }
                '\\' => {} // Skip the escape; the next char is read as usual.
                ' ' | '\t' => {
                    if started {
                        out.push(std::mem::take(&mut cur));
                        started = false;
                    }
                }
                c => {
                    cur.push(c);
                    started = true;
                }
            },
        }
    }
    if started {
        out.push(cur);
    }
    out
}

fn parse_curl_command(tokens: &[String]) -> ExchangeRequest {
    let mut r = ExchangeRequest { method: "GET".into(), ..Default::default() };
    let mut i = 1;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        let next = tokens.get(i + 1);
        match tok {
            "-X" | "--request" => {
                i += 1;
                if let Some(m) = next {
                    r.method = m.to_uppercase();
                }
            }
            "-H" | "--header" => {
                i += 1;
                if let Some((k, v)) = next.and_then(|h| h.split_once(':')) {
                    r.headers.push(ekv(k.trim(), v.trim(), true));
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" => {
                i += 1;
                if let Some(body) = next {
                    r.body = body.clone();
                    if r.method == "GET" {
                        r.method = "POST".into();
                    }
                }
            }
            "-u" | "--user" => {
                i += 1;
                if let Some((u, p)) = next.and_then(|v| v.split_once(':')) {
                    (r.username, r.password, r.auth_type) = (u.into(), p.into(), "basic".into());
                }
            }
            _ => {
                if !tok.starts_with('-') && r.url.is_empty() {
                    r.url = tok.into();
                }
            }
        }
        i += 1;
    }
    if looks_like_json(&r.body) {
        r.body_type = "json".into();
    }
    r.name = format!("{} {}", r.method, r.url);
    r
}

/// "Imported 2 collections, 5 requests, 1 environments from Postman collection".
pub fn import_summary(format: &str, collections: usize, requests: usize, envs: usize) -> String {
    let mut parts = vec![];
    if collections > 0 {
        parts.push(format!("{collections} collections"));
    }
    if requests > 0 {
        parts.push(format!("{requests} requests"));
    }
    if envs > 0 {
        parts.push(format!("{envs} environments"));
    }
    if parts.is_empty() {
        return "Nothing to import".into();
    }
    format!("Imported {} from {}", parts.join(", "), import_format_label(format))
}

#[cfg(test)]
mod tests {
    use super::*;

    const POSTMAN: &str = r#"{
  "info": {"name": "Docs API", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
  "item": [
    {"name": "Users", "item": [
      {"name": "List users", "request": {
        "method": "GET",
        "header": [{"key": "Accept", "value": "application/json"}],
        "url": {"raw": "{{baseUrl}}/users"}
      }},
      {"name": "Create user", "request": {
        "method": "POST",
        "header": [{"key": "Content-Type", "value": "application/json"}, {"key": "X-Off", "value": "no", "disabled": true}],
        "body": {"mode": "raw", "raw": "{\"name\":\"Ada\"}", "options": {"raw": {"language": "json"}}},
        "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "secret", "type": "string"}]},
        "url": "{{baseUrl}}/users"
      }}
    ]},
    {"name": "Ping", "request": {"method": "GET", "url": "https://example.test/ping"}}
  ],
  "variable": [{"key": "baseUrl", "value": "https://api.test"}]
}"#;

    const YAAK: &str = r#"{
  "yaakSchema": 4,
  "resources": {
    "workspaces": [{"id": "wk_1", "name": "Yaak API"}],
    "folders": [{"id": "fl_1", "workspaceId": "wk_1", "folderId": null, "name": "Orders"}],
    "httpRequests": [
      {"id": "rq_1", "workspaceId": "wk_1", "folderId": null, "name": "Health", "method": "GET", "url": "https://api.test/health", "headers": [{"name": "Accept", "value": "text/plain", "enabled": true}]},
      {"id": "rq_2", "workspaceId": "wk_1", "folderId": "fl_1", "name": "Place order", "method": "POST", "url": "https://api.test/orders", "bodyType": "application/json", "body": {"text": "{\"sku\":1}"}, "authenticationType": "bearer", "authentication": {"token": "abc"}}
    ],
    "environments": [{"id": "ev_1", "name": "Staging", "variables": [{"name": "baseUrl", "value": "https://stage.test", "enabled": true}, {"name": "off", "value": "x", "enabled": false}]}]
  }
}"#;

    const INSOMNIA: &str = r#"[
  {"_type": "export", "__export_format": 4},
  {"_type": "workspace", "_id": "wrk_1", "name": "Insomnia API"},
  {"_type": "request_group", "_id": "fld_1", "parentId": "wrk_1", "name": "Auth"},
  {"_type": "request", "_id": "req_1", "parentId": "fld_1", "name": "Login", "method": "POST", "url": "https://api.test/login", "headers": [{"name": "Accept", "value": "application/json"}], "body": {"mimeType": "application/json", "text": "{\"ok\":true}"}, "authentication": {"type": "bearer", "token": "insomnia-token"}},
  {"_type": "environment", "_id": "env_1", "name": "Local", "data": {"baseUrl": "https://local.test"}}
]"#;

    fn ws() -> Workspace {
        default_data().workspaces.remove(0)
    }

    #[test]
    fn detects_formats() {
        for (data, want) in [
            (POSTMAN, "postman"),
            (r#"{"name":"Env","values":[{"key":"a","value":"b"}]}"#, "postman-env"),
            (YAAK, "yaak"),
            (INSOMNIA, "insomnia"),
            (r#"{"info":{"name":"H"},"requests":[{"name":"R","method":"GET","endpoint":"https://x.test"}]}"#, "hoppscotch"),
            ("curl 'https://api.test/x' -H 'Accept: text/plain'", "curl"),
            ("not data", ""),
        ] {
            assert_eq!(import_format(data.as_bytes()), want, "{data:.30}");
        }
    }

    #[test]
    fn postman_keeps_folders_headers_and_auth() {
        let (x, format) = parse_import(POSTMAN.as_bytes()).unwrap();
        assert_eq!(format, "postman");
        assert_eq!(x.collections.len(), 2);
        assert_eq!(x.collections[1].parent, 0);
        assert_eq!(x.collections[1].requests.len(), 2);
        let create = &x.collections[1].requests[1];
        assert_eq!((create.body_type.as_str(), create.body.as_str()), ("json", r#"{"name":"Ada"}"#));
        assert_eq!((create.auth_type.as_str(), create.bearer.as_str()), ("bearer", "secret"));
        assert_eq!(create.headers.len(), 2);
        assert!(!create.headers[1].enabled);

        let mut w = ws();
        let before = w.collections[0].requests.len();
        assert_eq!(w.apply_import(&x), (2, 3, 1));
        assert_eq!(w.collections.len(), 3);
        assert_eq!(w.collections.iter().filter(|c| !c.parent_id.is_empty()).count(), 1);
        assert_eq!(w.collections[0].requests.len(), before);
        assert_eq!(w.environments.last().unwrap().vars.len(), 1);
        assert_eq!(import_summary(format, 2, 3, 1), "Imported 2 collections, 3 requests, 1 environments from Postman collection");
        assert_eq!(import_summary(format, 0, 0, 0), "Nothing to import");
    }

    #[test]
    fn yaak_and_insomnia() {
        let mut w = ws();
        let (x, format) = parse_import(YAAK.as_bytes()).unwrap();
        assert_eq!(format, "yaak");
        assert_eq!((x.collections.len(), x.collections[1].requests.len()), (2, 1));
        let order = &x.collections[1].requests[0];
        assert_eq!((order.body_type.as_str(), order.auth_type.as_str(), order.bearer.as_str()), ("json", "bearer", "abc"));
        assert_eq!(x.environments.len(), 1);
        assert_eq!(x.environments[0].vars.len(), 2);
        assert!(!x.environments[0].vars[1].enabled);
        assert_eq!(w.apply_import(&x), (2, 2, 1));

        let (x, format) = parse_import(INSOMNIA.as_bytes()).unwrap();
        assert_eq!(format, "insomnia");
        assert_eq!((x.collections.len(), x.collections[1].requests.len()), (2, 1));
        let login = &x.collections[1].requests[0];
        assert_eq!((login.body_type.as_str(), login.bearer.as_str()), ("json", "insomnia-token"));
        assert_eq!(x.environments[0].vars[0].key, "baseUrl");
        assert_eq!(w.apply_import(&x), (2, 1, 1));
    }

    #[test]
    fn yaak_keeps_nested_folders_and_order() {
        let src = r#"{"yaakSchema": 4, "resources": {
            "workspaces": [{"id": "wk_1", "name": "Yaak API"}],
            "folders": [
              {"id": "fl_deep", "workspaceId": "wk_1", "folderId": "fl_child", "name": "Deep", "sortPriority": 2000, "createdAt": "2024-03-01T10:00:00"},
              {"id": "fl_zed", "workspaceId": "wk_1", "folderId": "fl_child", "name": "Zed", "sortPriority": 500, "createdAt": "2024-02-15T10:00:00"},
              {"id": "fl_child", "workspaceId": "wk_1", "folderId": "fl_root", "name": "Child", "sortPriority": 2000, "createdAt": "2024-02-01T10:00:00"},
              {"id": "fl_second", "workspaceId": "wk_1", "folderId": null, "name": "Second root", "sortPriority": 3000, "createdAt": "2024-01-20T10:00:00"},
              {"id": "fl_root", "workspaceId": "wk_1", "folderId": null, "name": "Root", "sortPriority": 1000, "createdAt": "2024-01-01T10:00:00"}
            ],
            "httpRequests": [
              {"id": "rq_late", "workspaceId": "wk_1", "folderId": "fl_deep", "name": "Late", "method": "GET", "url": "https://api.test/late", "sortPriority": 200},
              {"id": "rq_early", "workspaceId": "wk_1", "folderId": "fl_deep", "name": "Early", "method": "GET", "url": "https://api.test/early", "sortPriority": 100},
              {"id": "rq_root", "workspaceId": "wk_1", "folderId": null, "name": "Root request", "method": "GET", "url": "https://api.test/root"}
            ]}}"#;
        let (x, _) = parse_import(src.as_bytes()).unwrap();
        let index = |name: &str| x.collections.iter().position(|c| c.name == name).unwrap() as i64;
        let parent = |name: &str| x.collections[index(name) as usize].parent;
        let workspace = index("Yaak API");
        assert_eq!(parent("Root"), workspace);
        assert_eq!(parent("Child"), index("Root"));
        assert_eq!(parent("Deep"), index("Child"));
        assert_eq!(parent("Second root"), workspace);
        assert!(index("Zed") < index("Deep") && index("Root") < index("Second root"));
        let deep = &x.collections[index("Deep") as usize].requests;
        assert_eq!(deep.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Early", "Late"]);

        let mut w = ws();
        w.apply_import(&x);
        let find = |name: &str| w.collections.iter().find(|c| c.name == name).unwrap();
        assert_eq!(find("Root").parent_id, find("Yaak API").id);
        assert_eq!(find("Child").parent_id, find("Root").id);
        assert_eq!(find("Deep").parent_id, find("Child").id);
        assert_eq!(find("Second root").parent_id, find("Yaak API").id);
        assert_eq!(find("Deep").requests[0].name, "Early");
    }

    #[test]
    fn curl_commands() {
        let src = "curl 'https://api.test/users' -H 'Accept: application/json'\r\n\
                   curl -X POST 'https://api.test/users' \\\r\n  -H 'Content-Type: application/json' -d '{\"name\":\"Ada\"}' -u ada:pw";
        let (x, format) = parse_import(src.as_bytes()).unwrap();
        assert_eq!(format, "curl");
        assert_eq!(x.collections.len(), 1);
        assert_eq!(x.collections[0].requests.len(), 2);
        let post = &x.collections[0].requests[1];
        assert_eq!((post.method.as_str(), post.body_type.as_str(), post.headers.len()), ("POST", "json", 1));
        assert_eq!((post.auth_type.as_str(), post.username.as_str(), post.password.as_str()), ("basic", "ada", "pw"));
        assert_eq!(post.name, "POST https://api.test/users");
        assert_eq!(shell_tokens(r#"a "b c" d\ e"#), ["a", "b c", "d", "e"]);
    }

    #[test]
    fn query_params_survive_import_and_export() {
        let src = r#"{"info":{"name":"Q"},"item":[{"name":"Search","request":{
            "method":"GET","url":{"raw":"https://api.test/search?q=hello&page=2","query":[
              {"key":"q","value":"hello"},{"key":"page","value":"2"},{"key":"off","value":"x","disabled":true}]}}}]}"#;
        let (x, _) = parse_import(src.as_bytes()).unwrap();
        let r = &x.collections[0].requests[0];
        assert_eq!(r.query.len(), 3);
        assert!(!r.query[2].enabled);

        let mut d = default_data();
        d.workspaces[0].apply_import(&x);
        let got = &d.workspaces[0].collections.last().unwrap().requests[0];
        assert_eq!(got.url, "https://api.test/search?q=hello&page=2");
        assert_eq!(got.query.len(), 3);
        assert_eq!(got.query[0].value, "hello");

        let pm = postman_collection(&d).unwrap();
        let (x2, _) = parse_import(pm.as_bytes()).unwrap();
        assert!(x2.collections.iter().flat_map(|c| &c.requests).any(|r| r.query.len() == 3), "export lost the query");

        // An inline query without rows becomes sorted rows.
        let mut w = ws();
        w.apply_import(&parse_curl("curl 'https://x.test/a?b=2&a=1'"));
        let r = &w.collections.last().unwrap().requests[0];
        assert_eq!(r.query.iter().map(|q| q.key.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(r.url, "https://x.test/a?a=1&b=2");
    }

    #[test]
    fn postman_folder_auth_round_trip() {
        let src = r#"{"info": {"name": "Admin API"}, "item": [
            {"name": "Admin", "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "{{adminToken}}", "type": "string"}]},
             "item": [
               {"name": "Inherits", "request": {"method": "GET", "url": "https://api.test/a"}},
               {"name": "No auth", "request": {"method": "GET", "url": "https://api.test/b", "auth": {"type": "noauth"}}}
             ]}]}"#;
        let (x, _) = parse_import(src.as_bytes()).unwrap();
        let folder = &x.collections[1];
        assert_eq!((folder.auth_type.as_str(), folder.bearer.as_str()), ("bearer", "{{adminToken}}"));
        assert_eq!((folder.requests[0].auth_type.as_str(), folder.requests[1].auth_type.as_str()), ("", "none"));

        let mut d = default_data();
        d.workspaces[0].apply_import(&x);
        let w = &d.workspaces[0];
        let imported = w.collections.iter().find(|c| c.name == "Admin").unwrap();
        assert_eq!(imported.auth_type, "bearer");
        assert_eq!((imported.requests[0].auth_type.as_str(), imported.requests[1].auth_type.as_str()), ("inherit", "none"));
        let res = w.resolve_auth(&imported.requests[0], Some(imported));
        assert!(res.kind == "bearer" && res.source.is_some());

        let pm = postman_collection(&d).unwrap();
        let (x2, _) = parse_import(pm.as_bytes()).unwrap();
        let exported = x2.collections.iter().find(|c| c.name == "Admin").unwrap();
        assert_eq!((exported.auth_type.as_str(), exported.bearer.as_str()), ("bearer", "{{adminToken}}"));
        assert_eq!((exported.requests[0].auth_type.as_str(), exported.requests[1].auth_type.as_str()), ("", "none"));
    }

    #[test]
    fn export_formats_round_trip() {
        let mut d = default_data();
        let r = d.workspaces[0].request_mut("req_httpbin_get").unwrap();
        r.auth_type = "bearer".into();
        r.bearer = "token".into();
        let url = r.url.clone();

        let backup = backup_json(&d).unwrap();
        assert!(backup.starts_with("{\n  \"format\": \"oxide-post\",\n  \"version\": 1,\n  \"data\": {"));
        let (x, format) = parse_import(backup.as_bytes()).unwrap();
        assert_eq!((format, x.collections.len()), ("oxidepost", 0));
        assert_eq!(parse_backup(backup.as_bytes()).unwrap(), d);
        let legacy = backup.replacen("\"oxide-post\"", "\"go-post\"", 1);
        assert_eq!(import_format(legacy.as_bytes()), "oxidepost", "pre-rename backups still import");
        assert!(parse_backup(br#"{"format":"oxide-post","data":{"workspaces":[]}}"#).is_err());

        let pm = postman_collection(&d).unwrap();
        assert!(pm.contains("\"name\": \"Personal (Oxide Post)\""));
        let (x, format) = parse_import(pm.as_bytes()).unwrap();
        assert_eq!(format, "postman");
        assert!(x.counts().0 > 0);
        assert!(x.collections.iter().flat_map(|c| &c.requests).any(|r| r.url == url && r.auth_type == "bearer" && r.bearer == "token"));
        assert_eq!(x.environments[0].vars[0].key, "baseUrl");
    }
}
