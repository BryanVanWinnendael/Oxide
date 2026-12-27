//! The state side of GitHub sync: what is connected, when a sync is due and
//! what its result does to the data. The requests themselves run elsewhere:
//! the UI takes a `Job`, runs it on a background thread and hands it back.

use std::time::{Duration, Instant};

use crate::core::{Data, Store};
use crate::core::github::{Client, DeviceCode, Error, RepoInfo};
use crate::core::sync::{self, Base, Link, Outcome};
use crate::state::{Modal, State};

/// How long the boards must rest before a change is sent.
const SETTLE: Duration = Duration::from_secs(5);
/// How often to look for changes made on another device.
const POLL: Duration = Duration::from_secs(300);
const RETRY: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    Both,
    ThisDevice,
    GitHub,
}

/// What the sidebar and settings say about sync.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Off,
    Working,
    Saved,
    /// Changes wait for the next sync.
    Pending,
    Conflict,
    Failed(String),
}

/// Where the user is on the way to a connection.
#[derive(Clone, Default, PartialEq)]
pub enum Step {
    #[default]
    Start,
    /// Waiting for GitHub.
    Busy,
    /// Waiting for the user to approve this code in the browser.
    Code(DeviceCode),
    Pick(Session),
}

/// A sign-in that has no repository yet. The token is only in memory.
#[derive(Clone, PartialEq)]
pub struct Session {
    token: String,
    pub login: String,
    pub repos: Vec<RepoInfo>,
    /// A public repository was picked and waits for a second yes.
    pub public: Option<String>,
    pub creating: bool,
}

#[derive(Default)]
pub struct Connection {
    pub link: Option<Link>,
    pub step: Step,
    pub connect_error: String,
    /// The start page shows the token field instead of the sign-in button.
    pub token_form: bool,
    /// Counts sign-ins, so the answer to a cancelled one is ignored.
    attempt: u64,
    working: bool,
    error: Option<Error>,
    conflict: Option<(Base, Data)>,
    /// Counts connections, so a result of an earlier one is ignored.
    epoch: u64,
    synced_at: Option<Instant>,
    retry_at: Option<Instant>,
    seen: String,
    changed_at: Option<Instant>,
}

/// One sync, with everything it needs away from the UI thread.
pub struct Job {
    link: Link,
    data: Data,
    print: String,
    epoch: u64,
}

impl Job {
    pub fn run(&self) -> Result<Outcome, Error> {
        let token = self.link.token().ok_or(Error::Auth)?;
        let repo = Client::new(&token)?.repo(&self.link.repo, self.link.allow_public);
        sync::sync(&repo, self.link.base.as_ref(), &self.data)
    }
}

/// Finds out whose token it is and what it can write to. Blocks.
pub fn open_session(token: String) -> Result<Session, Error> {
    let client = Client::new(&token)?;
    Ok(Session { login: client.login()?, repos: client.repos()?, token, public: None, creating: false })
}

/// Creates a private repository. Blocks.
pub fn create_repo(session: &Session, name: &str) -> Result<RepoInfo, Error> {
    Client::new(&session.token)?.create_repo(name)
}

impl Connection {
    pub fn load(store: &Store) -> Connection {
        Connection { link: Link::load(store), ..Default::default() }
    }
}

impl State {
    pub fn sync_status(&self) -> Status {
        let c = &self.github;
        let Some(link) = &c.link else { return Status::Off };
        if c.working {
            Status::Working
        } else if c.conflict.is_some() {
            Status::Conflict
        } else if let Some(e) = &c.error {
            Status::Failed(e.to_string())
        } else if link.base.as_ref().is_some_and(|b| b.print == c.seen) {
            Status::Saved
        } else {
            Status::Pending
        }
    }

    /// The token no longer works and a new one is needed.
    pub fn needs_token(&self) -> bool {
        self.github.link.is_some() && self.github.error == Some(Error::Auth)
    }

    fn save_link(&mut self) {
        if let Some(l) = &self.github.link {
            if let Err(e) = l.save(&self.store) {
                eprintln!("cannot save the GitHub connection: {e}");
            }
        }
    }

    /// Starts a new sign-in and returns its number.
    pub fn begin_connect(&mut self) -> u64 {
        self.github.attempt += 1;
        self.github.step = Step::Busy;
        self.github.connect_error.clear();
        self.github.attempt
    }

    pub fn cancel_connect(&mut self) {
        self.github.attempt += 1;
        self.github.step = Step::Start;
        self.github.connect_error.clear();
    }

    pub fn is_connecting(&self, attempt: u64) -> bool {
        self.github.attempt == attempt && self.github.step != Step::Start
    }

    pub fn fail_connect(&mut self, attempt: u64, e: Error) {
        if self.is_connecting(attempt) {
            self.github.step = Step::Start;
            self.github.connect_error = e.to_string();
        }
    }

    pub fn show_code(&mut self, attempt: u64, code: DeviceCode) {
        if self.is_connecting(attempt) {
            self.github.step = Step::Code(code);
        }
    }

    /// Signed in: offers the repositories. After an expired sign-in the one
    /// in use is taken up again without asking. Returns whether it was.
    pub fn finish_sign_in(&mut self, attempt: u64, result: Result<Session, Error>) -> bool {
        if !self.is_connecting(attempt) {
            return false;
        }
        match result {
            Err(e) => {
                self.fail_connect(attempt, e);
                false
            }
            Ok(session) => {
                let old = self.github.link.as_ref().filter(|_| self.needs_token()).map(|l| (l.repo.clone(), l.allow_public));
                let again = old.filter(|(r, _)| session.repos.iter().any(|x| x.full_name == *r));
                self.github.step = Step::Pick(session);
                again.is_some_and(|(repo, public)| self.use_repo(&repo, public))
            }
        }
    }

    /// Takes a repository from the list. A public one asks once more first.
    /// Returns whether it is connected now.
    pub fn pick_repo(&mut self, full_name: &str) -> bool {
        let Step::Pick(s) = &mut self.github.step else { return false };
        let Some(repo) = s.repos.iter().find(|r| r.full_name == full_name) else { return false };
        let public = !repo.private;
        if public && s.public.as_deref() != Some(full_name) {
            s.public = Some(full_name.into());
            return false;
        }
        self.use_repo(full_name, public)
    }

    pub fn begin_create(&mut self) -> Option<(u64, Session)> {
        self.github.connect_error.clear();
        let Step::Pick(s) = &mut self.github.step else { return None };
        if s.creating {
            return None;
        }
        s.creating = true;
        Some((self.github.attempt, s.clone()))
    }

    pub fn finish_create(&mut self, attempt: u64, result: Result<RepoInfo, Error>) -> bool {
        if !self.is_connecting(attempt) {
            return false;
        }
        if let Step::Pick(s) = &mut self.github.step {
            s.creating = false;
        }
        match result {
            Ok(repo) => self.use_repo(&repo.full_name, false),
            Err(e) => {
                self.github.connect_error = e.to_string();
                false
            }
        }
    }

    fn use_repo(&mut self, full_name: &str, allow_public: bool) -> bool {
        let Step::Pick(s) = &self.github.step else { return false };
        let Some(mut link) = Link::new(s.login.clone(), full_name.into(), &s.token) else {
            self.github.connect_error = "Windows could not encrypt the sign-in, so it was not saved.".into();
            return false;
        };
        link.allow_public = allow_public;
        self.connect(link);
        true
    }

    fn connect(&mut self, mut link: Link) {
        if let Some(old) = &self.github.link {
            link.auto = old.auto;
            if old.repo == link.repo {
                link.base = old.base.clone();
            }
        }
        self.reset_connection(Some(link));
        self.save_link();
    }

    fn reset_connection(&mut self, link: Option<Link>) {
        let (epoch, attempt) = (self.github.epoch + 1, self.github.attempt + 1);
        self.github = Connection { link, epoch, attempt, ..Default::default() };
    }

    /// Forgets the token. The repository and the local boards stay.
    pub fn disconnect(&mut self) {
        if let Err(e) = Link::delete(&self.store) {
            self.toast("Could not disconnect", &e.to_string(), "error");
            return;
        }
        self.reset_connection(None);
    }

    /// The data file was missing or broken, so the starter boards on screen
    /// are not an edit. Without a base, sync brings the saved ones back.
    pub fn forget_base(&mut self) {
        if let Some(l) = &mut self.github.link {
            l.base = None;
            self.save_link();
        }
    }

    pub fn set_auto_sync(&mut self, on: bool) {
        if let Some(l) = &mut self.github.link {
            l.auto = on;
            self.save_link();
        }
    }

    /// A dialog edits the data in place, so it must not change underneath.
    fn mid_edit(&self) -> bool {
        self.modal != Modal::None || self.editor.is_some()
    }

    /// Whether an automatic sync should start. Call it every few seconds.
    pub fn sync_due(&mut self, now: Instant) -> bool {
        if self.github.link.is_none() {
            return false;
        }
        let print = sync::fingerprint(&self.data);
        if print != self.github.seen {
            self.github.seen = print;
            self.github.changed_at = Some(now);
        }
        let busy = self.mid_edit();
        let c = &self.github;
        let Some(link) = &c.link else { return false };
        if !link.auto || busy || c.working || c.conflict.is_some() || c.error == Some(Error::Auth) || c.retry_at.is_some_and(|t| now < t) {
            return false;
        }
        let dirty = link.base.as_ref().is_none_or(|b| b.print != c.seen);
        (dirty && c.changed_at.is_none_or(|t| now - t >= SETTLE)) || c.synced_at.is_none_or(|t| now - t >= POLL)
    }

    pub fn begin_sync(&mut self) -> Option<Job> {
        if self.github.working || self.github.conflict.is_some() {
            return None;
        }
        let link = self.github.link.clone()?;
        self.github.working = true;
        let print = sync::fingerprint(&self.data);
        self.github.seen = print.clone();
        Some(Job { link, data: self.data.clone(), print, epoch: self.github.epoch })
    }

    pub fn finish_sync(&mut self, job: &Job, result: Result<Outcome, Error>, now: Instant) {
        if job.epoch != self.github.epoch {
            return;
        }
        self.github.working = false;
        self.github.retry_at = None;
        let edited = sync::fingerprint(&self.data) != job.print;
        match result {
            Err(e) => {
                self.github.error = Some(e);
                self.github.retry_at = Some(now + RETRY);
                return;
            }
            Ok(Outcome::Same(base)) => self.set_base(base),
            // Edited while it ran: look again, which finds the conflict.
            Ok(Outcome::Pull(..)) if edited || self.mid_edit() => {
                self.github.retry_at = Some(now + SETTLE);
                self.github.error = None;
                return;
            }
            Ok(Outcome::Pull(base, data)) => {
                self.replace_boards(data);
                self.set_base(base);
            }
            Ok(Outcome::Conflict(base, data)) => self.github.conflict = Some((base, data)),
        }
        self.github.error = None;
        self.github.synced_at = Some(now);
    }

    fn set_base(&mut self, base: Base) {
        if let Some(l) = &mut self.github.link {
            if l.base.as_ref() != Some(&base) {
                l.base = Some(base);
                self.save_link();
            }
        }
    }

    fn replace_boards(&mut self, data: Data) {
        let board = |s: &State| s.board().map(|b| b.id.clone());
        let before = board(self);
        sync::adopt(&mut self.data, data);
        if board(self) != before {
            self.reset_board_state();
        } else if self.board().is_some_and(|b| b.column(&self.composer).is_none()) {
            self.composer.clear();
        }
        self.save();
        self.github.seen = sync::fingerprint(&self.data);
    }

    /// Settles a conflict. GitHub's version becomes the base, so whatever is
    /// kept beyond it goes out with the next sync.
    pub fn settle(&mut self, choice: Settle) {
        let Some((base, theirs)) = self.github.conflict.take() else { return };
        match choice {
            Settle::ThisDevice => {}
            Settle::Both => {
                let both = sync::keep_both(&self.data, theirs);
                self.replace_boards(both);
            }
            Settle::GitHub => {
                // This version exists nowhere else, so a copy stays behind.
                let copy = self.store.dir().join("oxideboard.before-sync.json");
                if let Err(e) = std::fs::write(copy, self.export_json()) {
                    self.toast("Nothing was replaced", &format!("A copy of this device's boards could not be saved: {e}"), "error");
                    self.github.conflict = Some((base, theirs));
                    return;
                }
                self.replace_boards(theirs);
            }
        }
        self.set_base(base);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::core::sync::tests::Fake;
    use crate::core::to_json;
    use crate::state::tests::test_state;

    fn linked() -> State {
        let mut s = test_state();
        s.connect(Link::new("me".into(), "me/boards".into(), "test-token").unwrap());
        s
    }

    fn run(s: &mut State, gh: &Fake, now: Instant) {
        let job = s.begin_sync().unwrap();
        let r = sync::sync(gh, job.link.base.as_ref(), &job.data);
        s.finish_sync(&job, r, now);
    }

    /// The boards as another device saved them.
    fn theirs(s: &State, name: &str) -> String {
        let mut d = s.data.clone();
        d.workspaces[0].name = name.into();
        to_json(&d).unwrap()
    }

    #[test]
    fn waits_for_edits_to_rest() {
        let (mut s, gh, t) = (linked(), Fake::default(), Instant::now());
        assert!(s.sync_due(t));
        run(&mut s, &gh, t);
        assert_eq!(s.sync_status(), Status::Saved);
        assert!(!s.sync_due(t + Duration::from_secs(10)));
        s.rename_workspace("ws_personal", "Mine");
        let edit = t + Duration::from_secs(20);
        assert!(!s.sync_due(edit));
        assert_eq!(s.sync_status(), Status::Pending);
        assert!(s.sync_due(edit + SETTLE));
        s.open_card("card_paint");
        assert!(!s.sync_due(edit + SETTLE));
        s.close_modal();
        s.set_auto_sync(false);
        assert!(!s.sync_due(edit + SETTLE));
        // The link survives a restart.
        assert!(Link::load(&s.store).unwrap() == s.github.link.clone().unwrap());
    }

    #[test]
    fn edits_made_during_a_sync_are_not_lost() {
        let (mut s, gh, t) = (linked(), Fake::default(), Instant::now());
        run(&mut s, &gh, t);
        gh.set(theirs(&s, "Theirs"));
        let job = s.begin_sync().unwrap();
        assert!(s.begin_sync().is_none());
        let r = sync::sync(&gh, job.link.base.as_ref(), &job.data);
        s.rename_workspace("ws_studio", "Edited");
        s.finish_sync(&job, r, t);
        assert_eq!(s.data.workspaces[1].name, "Edited");
        run(&mut s, &gh, t);
        assert_eq!(s.sync_status(), Status::Conflict);
        s.settle(Settle::Both);
        let names: Vec<_> = s.data.workspaces.iter().map(|w| w.name.clone()).collect();
        assert_eq!(names, ["Theirs", "Studio", "Personal (this device)", "Edited (this device)"]);
        run(&mut s, &gh, t);
        assert_eq!(s.sync_status(), Status::Saved);
        assert_eq!(*gh.puts.borrow(), 2);
    }

    #[test]
    fn settling_for_one_side() {
        for choice in [Settle::ThisDevice, Settle::GitHub] {
            let (mut s, gh, t) = (linked(), Fake::default(), Instant::now());
            run(&mut s, &gh, t);
            gh.set(theirs(&s, "Theirs"));
            s.rename_workspace("ws_personal", "Mine");
            run(&mut s, &gh, t);
            s.settle(choice);
            run(&mut s, &gh, t);
            let name = if choice == Settle::GitHub { "Theirs" } else { "Mine" };
            assert_eq!(s.data.workspaces[0].name, name);
            assert!(gh.file.borrow().as_ref().unwrap().1.contains(&format!("\"{name}\"")));
            let copy = std::fs::read_to_string(s.store.dir().join("oxideboard.before-sync.json"));
            assert_eq!(copy.is_ok_and(|c| c.contains("\"Mine\"")), choice == Settle::GitHub);
        }
    }

    #[test]
    fn a_lost_data_file_is_restored_not_uploaded() {
        let (mut s, gh, t) = (linked(), Fake::default(), Instant::now());
        s.rename_workspace("ws_personal", "Mine");
        run(&mut s, &gh, t);
        s.data = crate::core::default_data();
        s.forget_base();
        run(&mut s, &gh, t);
        assert_eq!(s.data.workspaces[0].name, "Mine");
        assert_eq!(*gh.puts.borrow(), 1);
    }

    #[test]
    fn failures_and_disconnect() {
        let (mut s, t) = (linked(), Instant::now());
        let job = s.begin_sync().unwrap();
        s.finish_sync(&job, Err(Error::Other("offline".into())), t);
        assert_eq!(s.sync_status(), Status::Failed("offline".into()));
        assert!(!s.sync_due(t + SETTLE));
        assert!(s.sync_due(t + RETRY));
        let job = s.begin_sync().unwrap();
        s.finish_sync(&job, Err(Error::Auth), t);
        assert!(s.needs_token() && !s.sync_due(t + POLL));
        // A result that arrives after disconnecting changes nothing.
        s.connect(Link::new("me".into(), "me/boards".into(), "new").unwrap());
        let job = s.begin_sync().unwrap();
        s.disconnect();
        s.finish_sync(&job, Err(Error::Auth), t);
        assert_eq!(s.sync_status(), Status::Off);
        assert!(Link::load(&s.store).is_none());
    }

    fn session(repos: &[(&str, bool)]) -> Session {
        let repos = repos.iter().map(|(n, private)| RepoInfo { full_name: n.to_string(), private: *private }).collect();
        Session { token: "test-token".into(), login: "me".into(), repos, public: None, creating: false }
    }

    #[test]
    fn picking_a_repository() {
        let mut s = test_state();
        // The answer to a cancelled sign-in is dropped.
        let old = s.begin_connect();
        s.cancel_connect();
        assert!(!s.finish_sign_in(old, Ok(session(&[]))));
        assert!(s.github.step == Step::Start);
        let n = s.begin_connect();
        assert!(!s.finish_sign_in(n, Ok(session(&[("me/secret", true), ("me/open", false)]))));
        assert!(!s.pick_repo("me/unknown"));
        // A public one takes a second yes.
        assert!(!s.pick_repo("me/open"));
        assert!(s.github.link.is_none());
        assert!(s.pick_repo("me/open"));
        assert!(s.github.link.as_ref().unwrap().allow_public);
        let n = s.begin_connect();
        s.finish_sign_in(n, Ok(session(&[("me/secret", true)])));
        assert!(s.pick_repo("me/secret"));
        let link = Link::load(&s.store).unwrap();
        assert!(link.repo == "me/secret" && !link.allow_public && link.token().as_deref() == Some("test-token"));
    }

    #[test]
    fn creating_a_repository() {
        let mut s = test_state();
        let n = s.begin_connect();
        s.finish_sign_in(n, Ok(session(&[])));
        let (n, _) = s.begin_create().unwrap();
        assert!(s.begin_create().is_none());
        assert!(!s.finish_create(n, Err(Error::Other("taken".into()))));
        assert_eq!(s.github.connect_error, "taken");
        let (n, _) = s.begin_create().unwrap();
        assert!(s.finish_create(n, Ok(RepoInfo { full_name: "me/new".into(), private: true })));
        assert_eq!(s.github.link.unwrap().repo, "me/new");
    }

    #[test]
    fn signing_in_again_resumes_the_same_repository() {
        let (mut s, gh, t) = (linked(), Fake::default(), Instant::now());
        run(&mut s, &gh, t);
        let base = s.github.link.as_ref().unwrap().base.clone();
        let job = s.begin_sync().unwrap();
        s.finish_sync(&job, Err(Error::Auth), t);
        let n = s.begin_connect();
        assert!(s.finish_sign_in(n, Ok(session(&[("me/boards", true)]))));
        assert!(s.github.link.as_ref().unwrap().base == base && base.is_some());
        // Another repository starts without a base.
        let n = s.begin_connect();
        s.finish_sign_in(n, Ok(session(&[("me/other", true)])));
        assert!(s.pick_repo("me/other"));
        assert!(s.github.link.unwrap().base.is_none());
    }
}
