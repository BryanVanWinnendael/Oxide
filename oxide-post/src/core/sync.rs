//! Keeping the workspaces and their copy on GitHub the same. `sync` compares both
//! with the version they last agreed on: a change on one side is copied to
//! the other, and changes on both are handed back for the user to settle.
//! Tokens, passwords and other secrets are blanked in everything that leaves
//! this device (`shared`) and put back in what arrives (`adopt`).

use super::github::{Error, Remote};
use super::model::*;
use super::impexp::{backup_json, parse_backup};
use super::query::{query_params, query_string, split_url_query, sync_url_query};
use super::store::Store;
use super::{new_id, secret};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const LINK_FILE: &str = "github.json";

/// The connection, kept in `github.json` beside the data. It stays out of
/// `Data` so that no backup or upload ever carries the token.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub login: String,
    /// "owner/name".
    pub repo: String,
    /// DPAPI-protected.
    token: String,
    pub auto: bool,
    /// The user chose a public repository knowingly.
    #[serde(rename = "allowPublic")]
    pub allow_public: bool,
    pub base: Option<Base>,
}

/// The version both sides had after the last sync.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Base {
    /// Git's blob ID of the file on GitHub.
    pub sha: String,
    /// `fingerprint` of the workspaces at that version.
    pub print: String,
}

impl Link {
    pub fn new(login: String, repo: String, token: &str) -> Option<Link> {
        Some(Link { login, repo, token: secret::protect(token.trim())?, auto: true, allow_public: false, base: None })
    }

    pub fn token(&self) -> Option<String> {
        secret::unprotect(&self.token)
    }

    pub fn url(&self) -> String {
        format!("https://github.com/{}", self.repo)
    }

    fn path(store: &Store) -> PathBuf {
        store.dir().join(LINK_FILE)
    }

    pub fn load(store: &Store) -> Option<Link> {
        let link: Link = serde_json::from_slice(&std::fs::read(Self::path(store)).ok()?).ok()?;
        (!link.repo.is_empty() && !link.token.is_empty()).then_some(link)
    }

    pub fn save(&self, store: &Store) -> anyhow::Result<()> {
        let path = Self::path(store);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn delete(store: &Store) -> std::io::Result<()> {
        match std::fs::remove_file(Self::path(store)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// Names of headers, parameters and variables whose value is taken for a
/// secret even when it is not marked as one. Compared without punctuation.
const SECRET_NAMES: [&str; 13] = [
    "authorization", "token", "secret", "password", "passwd", "passphrase", "apikey", "accesskey", "privatekey", "cookie",
    "credential", "session", "signature",
];

fn secret_name(name: &str) -> bool {
    let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
    matches!(name.as_str(), "auth" | "xauth" | "pwd" | "jwt" | "sig") || SECRET_NAMES.iter().any(|s| name.contains(s))
}

/// Whether a secret field's value must stay here. One that only points at
/// variables, like `Bearer {{token}}`, gives nothing away.
fn withheld(value: &str) -> bool {
    let (mut rest, mut plain) = (value, String::new());
    while let Some((before, after)) = rest.split_once("{{") {
        let Some((_, after)) = after.split_once("}}") else { break };
        plain.push_str(before);
        plain.push(' ');
        rest = after;
    }
    plain.push_str(rest);
    plain.split_whitespace().any(|w| !["bearer", "basic", "token"].contains(&w.to_lowercase().as_str()))
}

fn row_withheld(row: &KV) -> bool {
    (row.secret || secret_name(&row.key)) && withheld(&row.value)
}

fn strip(value: &mut String) {
    if withheld(value) {
        value.clear();
    }
}

/// Blanks the secret rows and returns whether there were any.
fn strip_rows(rows: &mut [KV]) -> bool {
    let mut any = false;
    for r in rows.iter_mut().filter(|r| row_withheld(r)) {
        r.value.clear();
        any = true;
    }
    any
}

/// Where the password of `https://user:password@host` is.
fn url_password(url: &str) -> Option<std::ops::Range<usize>> {
    let start = url.find("://")? + 3;
    let end = url[start..].find(['/', '?', '#']).map_or(url.len(), |i| start + i);
    let at = start + url[start..end].rfind('@')?;
    let colon = start + url[start..at].find(':')?;
    Some(colon + 1..at)
}

fn strip_request(r: &mut Request) {
    strip(&mut r.bearer);
    strip(&mut r.password);
    strip_rows(&mut r.headers);
    strip_rows(&mut r.query);
    // The URL repeats the enabled parameters.
    let (base, query, fragment) = split_url_query(&r.url);
    let mut params = query_params(query);
    if strip_rows(&mut params) {
        r.url = format!("{base}?{}{fragment}", query_string(&params));
    }
    if let Some(at) = url_password(&r.url).filter(|at| withheld(&r.url[at.clone()])) {
        r.url.replace_range(at, "");
    }
}

/// What leaves this device: everything except secrets, the history with its
/// responses, and certificates.
pub fn shared(d: &Data) -> Data {
    let workspaces = d.workspaces.iter().map(|w| {
        let mut w = without_history(w);
        for c in &mut w.collections {
            strip(&mut c.bearer);
            strip(&mut c.password);
            c.requests.iter_mut().for_each(strip_request);
        }
        w.environments.iter_mut().for_each(|e| {
            strip_rows(&mut e.vars);
        });
        w
    });
    Data {
        version: d.version,
        workspaces: workspaces.collect(),
        active_workspace: d.active_workspace.clone(),
        certificates: vec![],
        custom_themes: d.custom_themes.clone(),
        settings: d.settings.clone(),
    }
}

/// A copy of a workspace that never copies its responses, which can be large.
fn without_history(w: &Workspace) -> Workspace {
    Workspace {
        id: w.id.clone(),
        name: w.name.clone(),
        collections: w.collections.clone(),
        environments: w.environments.clone(),
        active_env: w.active_env.clone(),
        open_tabs: w.open_tabs.clone(),
        active_tab: w.active_tab.clone(),
        history: vec![],
        theme: w.theme.clone(),
        material: w.material.clone(),
    }
}

/// Puts this device's secret back where the other side has a blank.
fn fill(theirs: &mut String, mine: &str) {
    if theirs.is_empty() && withheld(mine) {
        *theirs = mine.into();
    }
}

fn fill_rows(theirs: &mut [KV], mine: &[KV]) -> bool {
    let mut any = false;
    for r in theirs.iter_mut().filter(|r| r.value.is_empty()) {
        let Some(m) = mine.iter().find(|m| m.id == r.id && (!m.id.is_empty() || m.key == r.key)) else { continue };
        let full = KV { value: m.value.clone(), ..r.clone() };
        // Only what `shared` blanks again, or it would count as an edit here.
        if row_withheld(&full) {
            *r = full;
            any = true;
        }
    }
    any
}

fn fill_request(r: &mut Request, mine: &Request) {
    fill(&mut r.bearer, &mine.bearer);
    fill(&mut r.password, &mine.password);
    fill_rows(&mut r.headers, &mine.headers);
    if fill_rows(&mut r.query, &mine.query) {
        sync_url_query(r);
    }
    if let (Some(at), Some(m)) = (url_password(&r.url), url_password(&mine.url)) {
        if at.is_empty() && withheld(&mine.url[m.clone()]) {
            r.url.replace_range(at, &mine.url[m]);
        }
    }
}

/// Gives a workspace from GitHub this device's secrets, history and tabs.
fn fill_workspace(w: &mut Workspace, mine: &Workspace) {
    for c in &mut w.collections {
        if let Some(m) = mine.collection(&c.id) {
            fill(&mut c.bearer, &m.bearer);
            fill(&mut c.password, &m.password);
        }
        for r in &mut c.requests {
            // Looked up in the whole workspace: it may be in another folder.
            if let Some((m, _)) = mine.request(&r.id) {
                fill_request(r, m);
            }
        }
    }
    for e in &mut w.environments {
        if let Some(m) = mine.environment(&e.id) {
            fill_rows(&mut e.vars, &m.vars);
        }
    }
    w.history = mine.history.clone();
    w.open_tabs = mine.open_tabs.clone();
    w.active_tab = mine.active_tab.clone();
    if mine.active_env.is_empty() || w.environment(&mine.active_env).is_some() {
        w.active_env = mine.active_env.clone();
    }
}

/// Clears what only says where the user is looking.
fn without_view(mut w: Workspace) -> Workspace {
    w.active_env.clear();
    w.open_tabs.clear();
    w.active_tab.clear();
    w
}

/// Identifies what sync cares about: workspaces and custom themes, as far as
/// they are shared. Open tabs, secrets and settings are not a change.
pub fn fingerprint(d: &Data) -> String {
    let d = shared(d);
    let ws: Vec<Workspace> = d.workspaces.into_iter().map(without_view).collect();
    let text = serde_json::to_string(&(ws, &d.custom_themes)).unwrap_or_default();
    // FNV-1a: stable between builds, which std's hasher does not promise.
    let hash = text.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    format!("{hash:016x}-{:x}", text.len())
}

pub enum Outcome {
    /// Both sides are the same; this is the version they agree on.
    Same(Base),
    /// Only GitHub changed: these workspaces should replace the local ones.
    Pull(Base, Data),
    /// Both changed. These are the workspaces on GitHub.
    Conflict(Base, Data),
}

pub fn sync(remote: &dyn Remote, base: Option<&Base>, local: &Data) -> Result<Outcome, Error> {
    let print = fingerprint(local);
    let mut last = Error::Stale;
    for _ in 0..2 {
        let head = remote.head()?;
        let known = head.is_some() && head.as_deref() == base.map(|b| b.sha.as_str());
        if let (true, Some(b)) = (known, base) {
            if b.print == print {
                return Ok(Outcome::Same(b.clone()));
            }
        } else if let Some(sha) = &head {
            let data = parse_backup(&remote.blob(sha)?)
                .map_err(|_| Error::Other("The oxidepost.json in this repository is not an Oxide Post file.".into()))?;
            let theirs = Base { sha: sha.clone(), print: fingerprint(&data) };
            if theirs.print == print {
                return Ok(Outcome::Same(theirs));
            }
            // Untouched starter workspaces on a new device are nothing to keep.
            let unchanged = base.map_or_else(|| fingerprint(&default_data()), |b| b.print.clone()) == print;
            return Ok(if unchanged { Outcome::Pull(theirs, data) } else { Outcome::Conflict(theirs, data) });
        }
        let text = backup_json(&shared(local)).map_err(|e| Error::Other(e.to_string()))?;
        match remote.put(&text, head.as_deref()) {
            Ok(sha) => return Ok(Outcome::Same(Base { sha, print })),
            Err(Error::Stale) => last = Error::Stale,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

/// Replaces the synced part of `local`, keeping this device's secrets,
/// history, certificates, settings and view where they still apply.
pub fn adopt(local: &mut Data, mut theirs: Data) {
    for w in &mut theirs.workspaces {
        if let Some(mine) = local.workspaces.iter().find(|m| m.id == w.id) {
            fill_workspace(w, mine);
        }
    }
    if theirs.workspaces.iter().any(|w| w.id == local.active_workspace) {
        theirs.active_workspace = local.active_workspace.clone();
    }
    theirs.settings = local.settings.clone();
    theirs.certificates = std::mem::take(&mut local.certificates);
    *local = theirs;
    super::store::normalize(local);
}

/// Everything from both sides: GitHub's workspaces, plus each local one that
/// is missing there, or differs, as a copy.
pub fn keep_both(local: &Data, mut theirs: Data) -> Data {
    // Compared as GitHub sees them: a secret kept here is no difference.
    let seen = |d: &Data| shared(d).workspaces.into_iter().map(without_view).collect::<Vec<_>>();
    let (ours, others) = (seen(local), seen(&theirs));
    let mut moved = std::collections::HashMap::new();
    for t in &local.custom_themes {
        match theirs.custom_themes.iter().find(|x| x.id == t.id) {
            None => theirs.custom_themes.push(t.clone()),
            Some(x) if x == t => {}
            Some(_) => {
                // Local workspaces that use it follow it to its new ID below.
                let id = new_id("theme");
                moved.insert(t.id.clone(), id.clone());
                theirs.custom_themes.push(CustomTheme { id, name: format!("{} (this device)", t.name), ..t.clone() });
            }
        }
    }
    for (i, w) in local.workspaces.iter().enumerate() {
        let mut copy = w.clone();
        if let Some(id) = moved.get(&w.theme) {
            copy.theme = id.clone();
        }
        match others.iter().find(|x| x.id == w.id) {
            Some(x) if *x == ours[i] => continue,
            Some(_) => {
                copy.id = new_id("ws");
                copy.name = format!("{} (this device)", w.name);
                // It stays with the one that keeps the ID.
                copy.history.clear();
            }
            None => {}
        }
        theirs.workspaces.push(copy);
    }
    theirs
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::RefCell;

    /// GitHub, as far as sync can tell.
    #[derive(Default)]
    pub struct Fake {
        pub file: RefCell<Option<(String, String)>>,
        pub puts: RefCell<usize>,
        /// Content another device saves just before the next put.
        pub race: RefCell<Option<String>>,
    }

    impl Fake {
        pub fn set(&self, text: String) {
            *self.file.borrow_mut() = Some((new_id("sha"), text));
        }
        fn data(&self) -> Data {
            parse_backup(self.file.borrow().as_ref().unwrap().1.as_bytes()).unwrap()
        }
    }

    impl Remote for Fake {
        fn head(&self) -> Result<Option<String>, Error> {
            Ok(self.file.borrow().as_ref().map(|f| f.0.clone()))
        }
        fn blob(&self, _: &str) -> Result<Vec<u8>, Error> {
            Ok(self.file.borrow().as_ref().unwrap().1.clone().into_bytes())
        }
        fn put(&self, text: &str, over: Option<&str>) -> Result<String, Error> {
            if let Some(t) = self.race.borrow_mut().take() {
                self.set(t);
            }
            if self.head()?.as_deref() != over {
                return Err(Error::Stale);
            }
            *self.puts.borrow_mut() += 1;
            self.set(text.into());
            Ok(self.head()?.unwrap())
        }
    }

    fn renamed(name: &str) -> Data {
        let mut d = default_data();
        d.workspaces[0].name = name.into();
        d
    }

    fn same(o: Result<Outcome, Error>) -> Base {
        match o {
            Ok(Outcome::Same(b)) => b,
            Ok(Outcome::Pull(..)) => panic!("pulled"),
            Ok(Outcome::Conflict(..)) => panic!("conflict"),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn first_save_then_only_real_changes() {
        let gh = Fake::default();
        let mut d = renamed("Mine");
        let base = same(sync(&gh, None, &d));
        assert_eq!(gh.data().workspaces[0].name, "Mine");
        // Looking at another request or workspace is no change.
        d.active_workspace = d.workspaces[1].id.clone();
        d.workspaces[0].active_tab = "req_github_zen".into();
        d.workspaces[0].active_env = "env_local".into();
        d.settings.compact = !d.settings.compact;
        assert_eq!(same(sync(&gh, Some(&base), &d)), base);
        assert_eq!(*gh.puts.borrow(), 1);
        d.workspaces[0].collections[0].name = "New".into();
        let next = same(sync(&gh, Some(&base), &d));
        assert_ne!(next, base);
        assert_eq!(gh.data().workspaces[0].collections[0].name, "New");
    }

    #[test]
    fn pulls_when_only_github_changed() {
        let gh = Fake::default();
        let d = renamed("Mine");
        let base = same(sync(&gh, None, &d));
        gh.set(backup_json(&renamed("Theirs")).unwrap());
        let Ok(Outcome::Pull(next, got)) = sync(&gh, Some(&base), &d) else { panic!() };
        assert_eq!(got.workspaces[0].name, "Theirs");
        assert_eq!(same(sync(&gh, Some(&next), &got)), next);
        // A new device still has the starter workspaces.
        assert!(matches!(sync(&gh, None, &default_data()), Ok(Outcome::Pull(..))));
    }

    #[test]
    fn both_changed_is_a_conflict_and_nothing_is_written() {
        let gh = Fake::default();
        let base = same(sync(&gh, None, &renamed("Old")));
        gh.set(backup_json(&renamed("Theirs")).unwrap());
        assert!(matches!(sync(&gh, Some(&base), &renamed("Mine")), Ok(Outcome::Conflict(..))));
        assert!(matches!(sync(&gh, None, &renamed("Mine")), Ok(Outcome::Conflict(..))));
        assert_eq!(gh.data().workspaces[0].name, "Theirs");
        // Another device saving between the read and the write counts too.
        let base = same(sync(&gh, None, &renamed("Theirs")));
        *gh.race.borrow_mut() = Some(backup_json(&renamed("Raced")).unwrap());
        assert!(matches!(sync(&gh, Some(&base), &renamed("Mine")), Ok(Outcome::Conflict(..))));
        assert_eq!(gh.data().workspaces[0].name, "Raced");
    }

    #[test]
    fn foreign_file_is_left_alone() {
        let gh = Fake::default();
        gh.set("{}".into());
        assert!(sync(&gh, None, &default_data()).is_err());
        assert_eq!(*gh.puts.borrow(), 0);
    }

    #[test]
    fn adopt_keeps_this_devices_view() {
        let mut d = default_data();
        d.active_workspace = "ws_acme".into();
        d.settings.compact = true;
        let mut theirs = renamed("Theirs");
        theirs.settings.accent = "blue".into();
        let accent = d.settings.accent.clone();
        adopt(&mut d, theirs);
        assert_eq!(d.workspaces[0].name, "Theirs");
        assert_eq!((d.active_workspace.as_str(), d.settings.compact), ("ws_acme", true));
        assert_eq!(d.settings.accent, accent);
    }

    /// The starter data with a secret ("hush...") in every place for one.
    fn with_secrets() -> Data {
        let mut d = default_data();
        let w = &mut d.workspaces[0];
        w.environments[0].vars[1].value = "hush-var".into();
        w.environments[0].vars.push(KV::new("v", "API_KEY", "hush-unmarked"));
        w.collections[0].bearer = "hush-folder".into();
        w.collections[0].password = "hush-folder-password".into();
        let r = &mut w.collections[0].requests[0];
        r.url = "https://ada:hush-url@example.com/a?q=1#top".into();
        r.bearer = "hush-bearer".into();
        r.password = "hush-password".into();
        r.headers.push(KV::new("h", "Authorization", "Bearer hush-header"));
        r.headers.push(KV::new("h", "X-Api-Key", "{{apiKey}}"));
        r.query = vec![KV::new("q", "q", "1"), KV::new("q", "access_token", "hush-param")];
        sync_url_query(r);
        let mut off = KV::new("q", "api_key", "hush-off");
        off.enabled = false;
        r.query.push(off);
        w.history.push(History { id: "hist".into(), body: "hush-response".into(), ..Default::default() });
        d.certificates.push(Certificate { id: "cert".into(), name: "hush-cert".into(), ..Default::default() });
        d
    }

    #[test]
    fn secrets_never_leave_the_device() {
        let (gh, d) = (Fake::default(), with_secrets());
        assert!(d.workspaces[0].collections[0].requests[0].url.contains("hush-param"));
        same(sync(&gh, None, &d));
        let text = gh.file.borrow().as_ref().unwrap().1.clone();
        assert!(!text.contains("hush"), "{text}");
        // The rest is there, references to variables included.
        let sent = gh.data();
        let r = &sent.workspaces[0].collections[0].requests[0];
        assert_eq!(r.url, "https://ada:@example.com/a?q=1&access_token=#top");
        assert_eq!(r.headers[2].value, "{{apiKey}}");
        assert_eq!(sent.workspaces[1].collections[0].requests[0].bearer, "{{token}}");
    }

    #[test]
    fn secrets_survive_a_pull() {
        let mut d = with_secrets();
        let mut theirs = shared(&d);
        theirs.workspaces[0].collections[0].requests[0].name = "Renamed".into();
        // Moved to another folder, which is new here.
        let moved = theirs.workspaces[0].collections[0].requests.remove(0);
        theirs.workspaces[0].collections.push(Collection { id: "col_new".into(), requests: vec![moved], ..Default::default() });
        let (print, old) = (fingerprint(&theirs), d.clone());
        adopt(&mut d, theirs);
        assert_eq!(fingerprint(&d), print, "putting secrets back must not look like an edit");
        let (w, was) = (&d.workspaces[0], &old.workspaces[0]);
        let mut want = was.collections[0].requests[0].clone();
        want.name = "Renamed".into();
        assert_eq!(w.collections[1].requests[0], want);
        assert_eq!(w.collections[0].bearer, "hush-folder");
        assert_eq!((&w.environments, &w.history, &w.open_tabs), (&was.environments, &was.history, &was.open_tabs));
        assert_eq!(d.certificates, old.certificates);
    }

    #[test]
    fn changes_to_a_secret_field_follow_the_other_side() {
        let mut d = default_data();
        let vars = |d: &mut Data, a: &str, b: &str| {
            let v = &mut d.workspaces[0].environments[0].vars;
            v[1].value = a.into();
            v[0].value = b.into();
        };
        vars(&mut d, "{{other}}", "plain");
        // They typed a secret over a reference, and cleared an open value.
        let mut theirs = d.clone();
        vars(&mut theirs, "hush", "");
        let theirs = shared(&theirs);
        let print = fingerprint(&theirs);
        adopt(&mut d, theirs);
        let v = &d.workspaces[0].environments[0].vars;
        assert_eq!((v[0].value.as_str(), v[1].value.as_str()), ("", ""));
        assert_eq!(fingerprint(&d), print);
        // A reference from there replaces a secret here.
        vars(&mut d, "hush", "x");
        let mut theirs = shared(&d);
        vars(&mut theirs, "{{other}}", "x");
        adopt(&mut d, theirs);
        assert_eq!(d.workspaces[0].environments[0].vars[1].value, "{{other}}");
    }

    #[test]
    fn what_counts_as_a_secret() {
        for v in ["abc", "Bearer abc", "{{a}}b", "{{broken"] {
            assert!(withheld(v), "{v}");
        }
        for v in ["", "{{a}}", "Bearer {{a}}", "{{user}} {{pass}}"] {
            assert!(!withheld(v), "{v}");
        }
        for n in ["Authorization", "X-API-Key", "Set-Cookie", "client_secret", "JWT"] {
            assert!(secret_name(n), "{n}");
        }
        for n in ["Accept", "author", "page", "baseUrl", "Content-Type"] {
            assert!(!secret_name(n), "{n}");
        }
        assert_eq!(url_password("https://a.b/x:y@z"), None);
        assert_eq!(url_password("{{baseUrl}}/get"), None);
    }

    #[test]
    fn keep_both_loses_nothing() {
        let mut local = renamed("Mine");
        local.workspaces.push(Workspace { id: "ws_new".into(), name: "Only here".into(), ..Default::default() });
        let theme = |name: &str| CustomTheme { id: "theme_a".into(), name: name.into(), ..Default::default() };
        local.custom_themes.push(theme("Local"));
        local.workspaces[0].theme = "theme_a".into();
        let mut theirs = renamed("Theirs");
        theirs.custom_themes.push(theme("Remote"));
        let d = keep_both(&local, theirs);
        let names: Vec<_> = d.workspaces.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["Theirs", "Acme API", "Mine (this device)", "Only here"]);
        // The copy still has the secrets it was made from.
        assert_eq!(d.workspaces[2].environments[0].vars[1].value, "paste-token-here");
        let ids: std::collections::HashSet<_> = d.workspaces.iter().map(|w| &w.id).collect();
        assert_eq!(ids.len(), 4);
        let used = d.custom_themes.iter().find(|t| t.id == d.workspaces[2].theme).unwrap();
        assert_eq!(used.name, "Local (this device)");
    }

    #[cfg(windows)]
    #[test]
    fn link_file_hides_the_token() {
        let dir = std::env::temp_dir().join(format!("oxidepost-link-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let st = Store::new(&dir, dir.join("oxidepost.json"));
        assert!(Link::load(&st).is_none());
        let link = Link::new("me".into(), "me/workspaces".into(), " test-token\n").unwrap();
        link.save(&st).unwrap();
        assert!(!std::fs::read_to_string(dir.join(LINK_FILE)).unwrap().contains("test-token"));
        assert_eq!(Link::load(&st).unwrap().token().as_deref(), Some("test-token"));
        Link::delete(&st).unwrap();
        Link::delete(&st).unwrap();
        assert!(Link::load(&st).is_none());
        std::fs::remove_dir_all(dir).ok();
    }
}
