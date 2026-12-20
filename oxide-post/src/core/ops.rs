//! Edits the app makes to the data: requests, folders, environments,
//! workspaces and history (app.go without the UI state). Callers save after.

use super::certs::certificate_for_url;
use super::http::{SendResult, headers_text};
use super::model::*;
use std::collections::HashSet;

/// Most history entries kept per workspace.
pub const MAX_HISTORY: usize = 80;
/// Longest response body kept in a history entry, in bytes.
pub const MAX_HISTORY_BODY: usize = 200_000;

/// Everything a background send needs, cloned out of the data.
#[derive(Clone, Debug)]
pub struct SendJob {
    /// The request as written; this is what history keeps.
    pub record: Request,
    /// The copy with authorization resolved; this is what is sent.
    pub send: Request,
    pub vars: Vars,
    pub settings: Settings,
    pub cert: Option<Certificate>,
}

impl Data {
    /// Prepares sending a request of the active workspace.
    pub fn prepare_send(&self, request_id: &str) -> Option<SendJob> {
        let w = self.ws()?;
        let (r, col) = w.request(request_id)?;
        let record = r.clone();
        let mut send = record.clone();
        w.apply_auth(&mut send, &col.id);
        let vars = w.active_vars();
        let cert = certificate_for_url(&self.certificates, &interpolate(&send.url, &vars)).cloned();
        Some(SendJob { record, send, vars, settings: self.settings.clone(), cert })
    }

    /// Records a finished send in the active workspace's history.
    pub fn add_history(&mut self, req: &Request, res: &SendResult) {
        let persist = self.settings.persist_body;
        if let Some(w) = self.ws_mut() {
            w.add_history(req, res, persist);
        }
    }

    /// A new workspace with the current look; it becomes active.
    pub fn new_workspace(&mut self, name: &str) -> String {
        let name = match name.trim() {
            "" => "Untitled workspace",
            n => n,
        };
        let w = Workspace {
            id: new_id("ws"),
            name: name.into(),
            theme: self.settings.theme.clone(),
            material: self.settings.material.clone(),
            ..Default::default()
        };
        let id = w.id.clone();
        self.workspaces.push(w);
        self.active_workspace = id.clone();
        id
    }

    pub fn switch_workspace(&mut self, id: &str) -> bool {
        if !self.workspaces.iter().any(|w| w.id == id) {
            return false;
        }
        self.active_workspace = id.into();
        self.sync_settings_from_workspace();
        true
    }

    pub fn delete_workspace(&mut self, id: &str) -> bool {
        let Some(i) = self.workspaces.iter().position(|w| w.id == id) else { return false };
        self.workspaces.remove(i);
        if self.active_workspace == id && !self.workspaces.is_empty() {
            self.active_workspace = self.workspaces[0].id.clone();
            self.sync_settings_from_workspace();
        }
        true
    }

    /// Sets the theme for the active workspace and the effective settings.
    pub fn set_theme(&mut self, id: &str) {
        self.settings.theme = id.into();
        if let Some(w) = self.ws_mut() {
            w.theme = id.into();
        }
    }

    /// Sets the window material ("none", "acrylic", "mica") likewise.
    pub fn set_material(&mut self, material: &str) {
        self.settings.material = material.into();
        self.settings.acrylic = material == "acrylic";
        if let Some(w) = self.ws_mut() {
            w.material = material.into();
        }
    }
}

impl Workspace {
    /// The top-level "Scratch" collection, created when missing.
    pub fn scratch_collection(&mut self) -> &mut Collection {
        let i = match self.collections.iter().rposition(|c| c.name == "Scratch" && c.parent_id.is_empty()) {
            Some(i) => i,
            None => {
                self.collections.push(Collection { id: new_id("col"), name: "Scratch".into(), ..Default::default() });
                self.collections.len() - 1
            }
        };
        &mut self.collections[i]
    }

    /// A blank request in Scratch, opened in a tab. Returns its ID.
    pub fn new_request(&mut self) -> String {
        let r = Request::blank("Untitled request");
        let id = r.id.clone();
        self.scratch_collection().requests.push(r);
        self.open_tab(&id);
        id
    }

    /// A blank request at the end of a collection, opened in a tab.
    pub fn add_request_to(&mut self, col_id: &str) -> Option<String> {
        let r = Request::blank("Untitled request");
        let id = r.id.clone();
        self.collection_mut(col_id)?.requests.push(r);
        self.open_tab(&id);
        Some(id)
    }

    /// A new environment with a `baseUrl` row; it becomes active.
    pub fn new_environment(&mut self, name: &str) -> String {
        let name = match name.trim() {
            "" => "New environment",
            n => n,
        };
        let e = Environment { id: new_id("env"), name: name.into(), vars: vec![KV::new("v", "baseUrl", "https://")] };
        let id = e.id.clone();
        self.environments.push(e);
        self.active_env = id.clone();
        id
    }

    /// A collection, or a folder inside `parent_id` when it exists.
    pub fn new_collection(&mut self, name: &str, parent_id: &str) -> String {
        let parent_id = if self.collection(parent_id).is_some() { parent_id } else { "" };
        let name = match name.trim() {
            "" if parent_id.is_empty() => "New collection",
            "" => "New folder",
            n => n,
        };
        let id = new_id("col");
        self.collections.push(Collection { id: id.clone(), name: name.into(), parent_id: parent_id.into(), ..Default::default() });
        id
    }

    /// Moves a request to index `before` of the target collection (`None`
    /// or past the end appends). Within one collection the index is taken
    /// before removal, so dropping below a row lands below it.
    pub fn reorder_request(&mut self, source_id: &str, request_id: &str, target_id: &str, before: Option<usize>) -> bool {
        if self.collection(target_id).is_none() {
            return false;
        }
        let Some(source) = self.collection_mut(source_id) else { return false };
        let Some(from) = source.requests.iter().position(|r| r.id == request_id) else { return false };
        let r = source.requests.remove(from);
        let mut before = before;
        if source_id == target_id {
            before = before.map(|b| if b > from { b - 1 } else { b });
        }
        let target = self.collection_mut(target_id).unwrap();
        let at = before.filter(|&b| b <= target.requests.len()).unwrap_or(target.requests.len());
        target.requests.insert(at, r);
        true
    }

    pub fn move_request(&mut self, source_id: &str, request_id: &str, target_id: &str) -> bool {
        self.reorder_request(source_id, request_id, target_id, None)
    }

    /// Whether a folder can move under `parent_id` ("" is the top level).
    pub fn can_move_collection(&self, id: &str, parent_id: &str) -> bool {
        let Some(col) = self.collection(id) else { return false };
        if col.parent_id == parent_id {
            return false;
        }
        if parent_id.is_empty() {
            return true;
        }
        parent_id != id && self.collection(parent_id).is_some() && !self.in_subtree(id, parent_id)
    }

    pub fn move_collection(&mut self, id: &str, parent_id: &str) -> bool {
        if !self.can_move_collection(id, parent_id) {
            return false;
        }
        self.collection_mut(id).unwrap().parent_id = parent_id.into();
        true
    }

    /// Removes a request and its tab.
    pub fn delete_request(&mut self, id: &str) -> bool {
        for c in &mut self.collections {
            if let Some(i) = c.requests.iter().position(|r| r.id == id) {
                c.requests.remove(i);
                self.close_tab(id);
                return true;
            }
        }
        false
    }

    /// Copies a request right after the original and opens it.
    pub fn duplicate_request(&mut self, id: &str) -> Option<String> {
        let col_id = self.request(id)?.1.id.clone();
        let col = self.collection_mut(&col_id)?;
        let at = col.requests.iter().position(|r| r.id == id)?;
        let mut cp = col.requests[at].clone();
        cp.id = new_id("req");
        cp.name = format!("{} copy", cp.name);
        for h in &mut cp.headers {
            h.id = new_id("h");
        }
        let new = cp.id.clone();
        col.requests.insert(at + 1, cp);
        self.open_tab(&new);
        Some(new)
    }

    /// Removes a collection with all its folders. Returns the IDs of the
    /// requests that went with them, whose tabs are closed.
    pub fn delete_collection(&mut self, id: &str) -> Vec<String> {
        let mut remove = HashSet::new();
        let mut stack = vec![id.to_string()];
        while let Some(cid) = stack.pop() {
            if remove.insert(cid.clone()) {
                stack.extend(self.collection_children(&cid).iter().map(|c| c.id.clone()));
            }
        }
        let mut gone = vec![];
        self.collections.retain(|c| {
            if remove.contains(&c.id) {
                gone.extend(c.requests.iter().map(|r| r.id.clone()));
                false
            } else {
                true
            }
        });
        for r in &gone {
            self.close_tab(r);
        }
        gone
    }

    /// Adds a history entry at the front, keeping at most `MAX_HISTORY`.
    pub fn add_history(&mut self, req: &Request, res: &SendResult, persist_body: bool) {
        let body = if !persist_body {
            String::new()
        } else if res.body.len() > MAX_HISTORY_BODY {
            let mut cut = MAX_HISTORY_BODY;
            while !res.body.is_char_boundary(cut) {
                cut -= 1;
            }
            format!("{}\n\u{2026}", &res.body[..cut])
        } else {
            res.body.clone()
        };
        let h = History {
            id: new_id("hist"),
            request_id: req.id.clone(),
            method: req.method.clone(),
            url: if res.final_url.is_empty() { req.url.clone() } else { res.final_url.clone() },
            status: res.status_code,
            duration_ms: res.duration_ms,
            size: res.size,
            at: now_rfc3339(),
            body,
            headers: headers_text(&res.headers),
            request: req.clone(),
        };
        self.history.insert(0, h);
        self.history.truncate(MAX_HISTORY);
    }

    /// Opens a history entry: its request when it still exists, otherwise a
    /// copy in the starter collection or Scratch. Returns the request ID.
    pub fn replay_history(&mut self, h: &History) -> String {
        if self.request(&h.request_id).is_some() {
            self.open_tab(&h.request_id);
            return h.request_id.clone();
        }
        let mut r = h.request.clone();
        r.id = new_id("req");
        if r.name.is_empty() {
            r.name = "History replay".into();
        }
        for hd in &mut r.headers {
            hd.id = new_id("h");
        }
        let id = r.id.clone();
        match self.collection_mut("col_starter") {
            Some(c) => c.requests.push(r),
            None => self.scratch_collection().requests.push(r),
        }
        self.open_tab(&id);
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(c: &Collection) -> Vec<&str> {
        c.requests.iter().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn reorder_and_move_requests() {
        let mut d = default_data();
        let w = &mut d.workspaces[0];
        // Dropping below the next row lands below it.
        assert!(w.reorder_request("col_starter", "req_httpbin_get", "col_starter", Some(2)));
        assert_eq!(ids(&w.collections[0]), ["req_httpbin_post", "req_httpbin_get", "req_github_zen"]);
        assert!(w.reorder_request("col_starter", "req_github_zen", "col_starter", Some(0)));
        assert_eq!(ids(&w.collections[0]), ["req_github_zen", "req_httpbin_post", "req_httpbin_get"]);
        let folder = w.new_collection("", "col_starter");
        assert_eq!(w.collection(&folder).unwrap().name, "New folder");
        assert!(w.move_request("col_starter", "req_github_zen", &folder));
        assert_eq!(w.collection_request_count("col_starter"), 3);
        assert_eq!(w.request("req_github_zen").unwrap().1.id, folder);
        assert!(!w.move_request("col_starter", "missing", &folder));
    }

    #[test]
    fn move_collections_without_cycles() {
        let mut d = default_data();
        let w = &mut d.workspaces[0];
        let a = w.new_collection("A", "col_starter");
        let b = w.new_collection("B", &a);
        assert!(!w.can_move_collection("col_starter", &b), "moved into its own subtree");
        assert!(!w.can_move_collection(&a, &a));
        assert!(!w.can_move_collection(&a, "col_starter"), "already there");
        assert!(w.move_collection(&b, ""));
        assert_eq!(w.collection_path(&b), "B");
        assert_eq!(w.new_collection("x", "missing"), w.collections.last().unwrap().id);
        assert_eq!(w.collections.last().unwrap().parent_id, "");
    }

    #[test]
    fn new_duplicate_and_delete() {
        let mut d = default_data();
        let w = &mut d.workspaces[0];
        let id = w.new_request();
        assert_eq!(w.active_tab, id);
        assert_eq!(w.request(&id).unwrap().1.name, "Scratch");
        let id2 = w.new_request();
        assert_eq!(w.collections.iter().filter(|c| c.name == "Scratch").count(), 1);

        let dup = w.duplicate_request("req_httpbin_get").unwrap();
        assert_eq!(ids(&w.collections[0])[1], dup);
        assert_eq!(w.request(&dup).unwrap().0.name, "HTTPBin / Get copy");
        assert_ne!(w.request(&dup).unwrap().0.headers[0].id, "h1");

        assert!(w.delete_request(&id2));
        assert!(!w.open_tabs.contains(&id2));
        let sub = w.new_collection("Sub", "col_starter");
        w.add_request_to(&sub).unwrap();
        let gone = w.delete_collection("col_starter");
        assert_eq!(gone.len(), 5);
        assert!(w.collection(&sub).is_none());
        assert!(w.open_tabs.iter().all(|t| !gone.contains(t)));

        let env = w.new_environment(" ");
        assert_eq!((w.active_env.as_str(), w.environment(&env).unwrap().name.as_str()), (env.as_str(), "New environment"));
    }

    #[test]
    fn workspaces_switch_and_delete() {
        let mut d = default_data();
        d.set_theme("dusk");
        let id = d.new_workspace("  ");
        assert_eq!(d.ws().unwrap().name, "Untitled workspace");
        assert_eq!(d.ws().unwrap().theme, "dusk");
        assert!(d.switch_workspace("ws_acme"));
        assert_eq!(d.settings.theme, "nocturne");
        assert!(!d.switch_workspace("nope"));
        assert!(d.delete_workspace("ws_acme"));
        assert_eq!(d.active_workspace, "ws_personal");
        assert_eq!(d.settings.theme, "dusk");
        assert!(d.delete_workspace(&id));
        d.set_material("acrylic");
        assert!(d.settings.acrylic && d.ws().unwrap().material == "acrylic");
    }

    #[test]
    fn prepare_send_and_history() {
        let mut d = default_data();
        let w = &mut d.workspaces[0];
        let c = w.collection_mut("col_starter").unwrap();
        c.auth_type = "bearer".into();
        c.bearer = "{{token}}".into();
        d.certificates.push(Certificate { id: "c".into(), host: "httpbin.org".into(), ..Default::default() });
        let job = d.prepare_send("req_httpbin_get").unwrap();
        assert_eq!(job.record.auth_type, "inherit");
        assert_eq!(job.send.auth_type, "bearer");
        assert_eq!(job.vars["baseUrl"], "https://httpbin.org");
        assert_eq!(job.cert.unwrap().id, "c");

        let res = SendResult { status_code: 200, final_url: "https://httpbin.org/get".into(), body: "é".repeat(MAX_HISTORY_BODY), ..Default::default() };
        for _ in 0..MAX_HISTORY + 3 {
            d.add_history(&job.record, &res);
        }
        let w = d.ws().unwrap();
        assert_eq!(w.history.len(), MAX_HISTORY);
        assert!(w.history[0].body.ends_with("\n\u{2026}"));
        assert_eq!(w.history[0].request.auth_type, "inherit");

        let mut h = w.history[0].clone();
        let w = d.ws_mut().unwrap();
        assert_eq!(w.replay_history(&h), "req_httpbin_get");
        h.request_id = "gone".into();
        h.request.name.clear();
        let id = w.replay_history(&h);
        assert_eq!(w.request(&id).unwrap().0.name, "History replay");
        assert_eq!(w.active_tab, id);
    }
}
