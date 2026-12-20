//! Request and folder authorization: a request's own choice wins, otherwise
//! the nearest folder with a concrete type does.

use super::model::*;
use std::collections::HashSet;

/// The authorization a request actually sends. When it is inherited,
/// `source` is the ID of the folder or collection that supplied it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedAuth {
    /// "none", "bearer" or "basic".
    pub kind: String,
    pub bearer: String,
    pub username: String,
    pub password: String,
    pub source: Option<String>,
}

/// The request and folder authorization choices, in menu order: (key, label).
pub const AUTH_OPTIONS: [(&str, &str); 4] =
    [("inherit", "Inherit from parent"), ("none", "No auth"), ("bearer", "Bearer token"), ("basic", "Basic auth")];

pub fn auth_option_index(key: &str) -> usize {
    AUTH_OPTIONS.iter().position(|(k, _)| *k == key).unwrap_or(0)
}

pub fn auth_label(kind: &str) -> &'static str {
    match kind {
        "bearer" => "Bearer token",
        "basic" => "Basic auth",
        _ => "No auth",
    }
}

impl Workspace {
    /// Walks from the request outwards; an explicit "No auth" on a folder
    /// stops the walk. `col` is the collection holding the request.
    pub fn resolve_auth(&self, r: &Request, col: Option<&Collection>) -> ResolvedAuth {
        if matches!(r.auth_type.as_str(), "none" | "bearer" | "basic") {
            return ResolvedAuth {
                kind: r.auth_type.clone(),
                bearer: r.bearer.clone(),
                username: r.username.clone(),
                password: r.password.clone(),
                source: None,
            };
        }
        let mut seen = HashSet::new();
        let mut cur = col;
        while let Some(c) = cur {
            if !seen.insert(c.id.clone()) {
                break;
            }
            match c.auth_type.as_str() {
                "bearer" | "basic" => {
                    return ResolvedAuth {
                        kind: c.auth_type.clone(),
                        bearer: c.bearer.clone(),
                        username: c.username.clone(),
                        password: c.password.clone(),
                        source: Some(c.id.clone()),
                    };
                }
                "none" => return ResolvedAuth { kind: "none".into(), source: Some(c.id.clone()), ..Default::default() },
                _ => {}
            }
            cur = self.collection(&c.parent_id);
        }
        ResolvedAuth { kind: "none".into(), ..Default::default() }
    }

    /// Writes the resolved authorization into a copy of the request, which is
    /// what the HTTP client sends. The stored request keeps "inherit".
    pub fn apply_auth(&self, r: &mut Request, col_id: &str) {
        let a = self.resolve_auth(r, self.collection(col_id));
        r.auth_type = a.kind;
        r.bearer = a.bearer;
        r.username = a.username;
        r.password = a.password;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(id: &str, parent: &str, auth: &str) -> Collection {
        Collection { id: id.into(), parent_id: parent.into(), auth_type: auth.into(), ..Default::default() }
    }

    #[test]
    fn resolve_auth_walks_folders() {
        let mut root = col("root", "", "bearer");
        root.bearer = "root-token".into();
        let mut basic = col("basic", "child", "basic");
        basic.username = "ada".into();
        basic.password = "secret".into();
        let w = Workspace {
            collections: vec![root, col("child", "root", ""), col("grandchild", "child", ""), col("closed", "root", "none"), basic],
            ..Default::default()
        };
        let inherit = Request { auth_type: "inherit".into(), ..Default::default() };

        let res = w.resolve_auth(&inherit, w.collection("grandchild"));
        assert_eq!((res.kind.as_str(), res.bearer.as_str(), res.source.as_deref()), ("bearer", "root-token", Some("root")));

        // An explicit "No auth" stops the walk.
        let res = w.resolve_auth(&inherit, w.collection("closed"));
        assert_eq!((res.kind.as_str(), res.source.as_deref()), ("none", Some("closed")));

        // The nearest folder wins.
        let res = w.resolve_auth(&inherit, w.collection("basic"));
        assert_eq!((res.kind.as_str(), res.username.as_str(), res.password.as_str()), ("basic", "ada", "secret"));
        assert_eq!(res.source.as_deref(), Some("basic"));

        // A request's own choice wins, even inside a protected folder.
        let own = Request { auth_type: "bearer".into(), bearer: "own-token".into(), ..Default::default() };
        let res = w.resolve_auth(&own, w.collection("basic"));
        assert_eq!((res.kind.as_str(), res.bearer.as_str(), res.source), ("bearer", "own-token", None));
        let none = Request { auth_type: "none".into(), ..Default::default() };
        let res = w.resolve_auth(&none, w.collection("root"));
        assert_eq!((res.kind.as_str(), res.source), ("none", None));

        // Nothing above the request means no auth.
        let res = w.resolve_auth(&inherit, None);
        assert_eq!((res.kind.as_str(), res.source), ("none", None));
        assert_eq!(Request::blank("x").auth_type, "inherit");
    }

    #[test]
    fn apply_auth_fills_the_copy() {
        let mut d = default_data();
        let w = &mut d.workspaces[0];
        let c = w.collection_mut("col_starter").unwrap();
        c.auth_type = "bearer".into();
        c.bearer = "folder-{{token}}".into();
        let mut send = w.request("req_httpbin_get").unwrap().0.clone();
        w.apply_auth(&mut send, "col_starter");
        assert_eq!((send.auth_type.as_str(), send.bearer.as_str()), ("bearer", "folder-{{token}}"));
        assert_eq!(w.request("req_httpbin_get").unwrap().0.auth_type, "inherit");
        assert_eq!(auth_option_index("basic"), 3);
        assert_eq!(auth_label("inherit"), "No auth");
    }
}
