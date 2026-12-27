//! Keeping the boards and their copy on GitHub the same. `sync` compares both
//! with the version they last agreed on: a change on one side is copied to
//! the other, and changes on both are handed back for the user to settle.

use super::github::{Error, Remote};
use super::model::*;
use super::store::{Store, parse_backup, to_json};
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
    /// `fingerprint` of the boards at that version.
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

/// Identifies what sync cares about: workspaces, boards and custom themes.
/// Which of them is open, and this device's settings, are not a change.
pub fn fingerprint(d: &Data) -> String {
    let mut ws = d.workspaces.clone();
    for w in &mut ws {
        w.active_board.clear();
    }
    let text = serde_json::to_string(&(ws, &d.custom_themes)).unwrap_or_default();
    // FNV-1a: stable between builds, which std's hasher does not promise.
    let hash = text.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    format!("{hash:016x}-{:x}", text.len())
}

pub enum Outcome {
    /// Both sides are the same; this is the version they agree on.
    Same(Base),
    /// Only GitHub changed: these boards should replace the local ones.
    Pull(Base, Data),
    /// Both changed. These are the boards on GitHub.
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
                .map_err(|_| Error::Other("The oxideboard.json in this repository is not an Oxide Board file.".into()))?;
            let theirs = Base { sha: sha.clone(), print: fingerprint(&data) };
            if theirs.print == print {
                return Ok(Outcome::Same(theirs));
            }
            // Untouched starter boards on a new device are nothing to keep.
            let unchanged = base.map_or_else(|| fingerprint(&default_data()), |b| b.print.clone()) == print;
            return Ok(if unchanged { Outcome::Pull(theirs, data) } else { Outcome::Conflict(theirs, data) });
        }
        let text = to_json(local).map_err(|e| Error::Other(e.to_string()))?;
        match remote.put(&text, head.as_deref()) {
            Ok(sha) => return Ok(Outcome::Same(Base { sha, print })),
            Err(Error::Stale) => last = Error::Stale,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

/// Replaces the synced part of `local`, keeping this device's settings and
/// the open workspace and boards where they still exist.
pub fn adopt(local: &mut Data, mut theirs: Data) {
    for w in &mut theirs.workspaces {
        if let Some(mine) = local.workspaces.iter().find(|m| m.id == w.id) {
            if w.board(&mine.active_board).is_some() {
                w.active_board = mine.active_board.clone();
            }
        }
    }
    if theirs.workspaces.iter().any(|w| w.id == local.active_workspace) {
        theirs.active_workspace = local.active_workspace.clone();
    }
    theirs.settings = local.settings.clone();
    *local = theirs;
    super::store::normalize(local);
}

/// Everything from both sides: GitHub's workspaces, plus each local one that
/// is missing there, or differs, as a copy.
pub fn keep_both(local: &Data, mut theirs: Data) -> Data {
    let same = |a: &Workspace, b: &Workspace| {
        Workspace { active_board: String::new(), ..a.clone() } == Workspace { active_board: String::new(), ..b.clone() }
    };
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
    for w in &local.workspaces {
        let mut copy = w.clone();
        if let Some(id) = moved.get(&w.theme) {
            copy.theme = id.clone();
        }
        match theirs.workspaces.iter().find(|x| x.id == w.id) {
            Some(x) if same(x, w) => continue,
            Some(_) => {
                copy.id = new_id("ws");
                copy.name = format!("{} (this device)", w.name);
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
        // Looking at another board or workspace is no change.
        d.active_workspace = d.workspaces[1].id.clone();
        d.workspaces[0].active_board = d.workspaces[0].boards[1].id.clone();
        d.settings.compact = !d.settings.compact;
        assert_eq!(same(sync(&gh, Some(&base), &d)), base);
        assert_eq!(*gh.puts.borrow(), 1);
        d.workspaces[0].boards[0].name = "New".into();
        let next = same(sync(&gh, Some(&base), &d));
        assert_ne!(next, base);
        assert_eq!(gh.data().workspaces[0].boards[0].name, "New");
    }

    #[test]
    fn pulls_when_only_github_changed() {
        let gh = Fake::default();
        let d = renamed("Mine");
        let base = same(sync(&gh, None, &d));
        gh.set(to_json(&renamed("Theirs")).unwrap());
        let Ok(Outcome::Pull(next, got)) = sync(&gh, Some(&base), &d) else { panic!() };
        assert_eq!(got.workspaces[0].name, "Theirs");
        assert_eq!(same(sync(&gh, Some(&next), &got)), next);
        // A new device still has the starter boards.
        assert!(matches!(sync(&gh, None, &default_data()), Ok(Outcome::Pull(..))));
    }

    #[test]
    fn both_changed_is_a_conflict_and_nothing_is_written() {
        let gh = Fake::default();
        let base = same(sync(&gh, None, &renamed("Old")));
        gh.set(to_json(&renamed("Theirs")).unwrap());
        assert!(matches!(sync(&gh, Some(&base), &renamed("Mine")), Ok(Outcome::Conflict(..))));
        assert!(matches!(sync(&gh, None, &renamed("Mine")), Ok(Outcome::Conflict(..))));
        assert_eq!(gh.data().workspaces[0].name, "Theirs");
        // Another device saving between the read and the write counts too.
        let base = same(sync(&gh, None, &renamed("Theirs")));
        *gh.race.borrow_mut() = Some(to_json(&renamed("Raced")).unwrap());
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
        d.active_workspace = "ws_studio".into();
        d.settings.compact = true;
        let mut theirs = renamed("Theirs");
        theirs.settings.accent = "blue".into();
        let accent = d.settings.accent.clone();
        adopt(&mut d, theirs);
        assert_eq!(d.workspaces[0].name, "Theirs");
        assert_eq!((d.active_workspace.as_str(), d.settings.compact), ("ws_studio", true));
        assert_eq!(d.settings.accent, accent);
    }

    #[test]
    fn keep_both_loses_nothing() {
        let mut local = renamed("Mine");
        local.workspaces.push(Workspace::new("Only here", "nocturne", "none"));
        let theme = |name: &str| CustomTheme { id: "theme_a".into(), name: name.into(), ..Default::default() };
        local.custom_themes.push(theme("Local"));
        local.workspaces[0].theme = "theme_a".into();
        let mut theirs = renamed("Theirs");
        theirs.custom_themes.push(theme("Remote"));
        let d = keep_both(&local, theirs);
        let names: Vec<_> = d.workspaces.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["Theirs", "Studio", "Mine (this device)", "Only here"]);
        let ids: std::collections::HashSet<_> = d.workspaces.iter().map(|w| &w.id).collect();
        assert_eq!(ids.len(), 4);
        let used = d.custom_themes.iter().find(|t| t.id == d.workspaces[2].theme).unwrap();
        assert_eq!(used.name, "Local (this device)");
    }

    #[cfg(windows)]
    #[test]
    fn link_file_hides_the_token() {
        let dir = std::env::temp_dir().join(format!("oxideboard-link-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let st = Store::new(&dir, dir.join("oxideboard.json"));
        assert!(Link::load(&st).is_none());
        let link = Link::new("me".into(), "me/boards".into(), " test-token\n").unwrap();
        link.save(&st).unwrap();
        assert!(!std::fs::read_to_string(dir.join(LINK_FILE)).unwrap().contains("test-token"));
        assert_eq!(Link::load(&st).unwrap().token().as_deref(), Some("test-token"));
        Link::delete(&st).unwrap();
        Link::delete(&st).unwrap();
        assert!(Link::load(&st).is_none());
        std::fs::remove_dir_all(dir).ok();
    }
}
