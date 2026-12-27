//! The GitHub calls behind sync: sign in through the browser, list or create
//! repositories, and read or write the one file in the chosen one. Every call
//! blocks; run it on a background thread.

use base64::Engine;
use reqwest::blocking::{Client as Http, RequestBuilder, Response};
use reqwest::{Method, StatusCode, header};
use serde_json::{Value, json};
use std::time::Duration;

/// The file the workspaces are kept in. It has the backup format, so it can also
/// be restored by hand from Settings > Data.
/// Oxide Board uses `oxideboard.json`, so both can share one repository.
pub const REMOTE_FILE: &str = "oxidepost.json";
pub const DEFAULT_REPO: &str = "oxide-post-data";
/// GitHub's page for a new token, with what sync needs already filled in.
pub const NEW_TOKEN_URL: &str = "https://github.com/settings/tokens/new?scopes=repo&description=Oxide%20Post";

/// The client ID of the "Oxide Post" OAuth app on GitHub, which needs "Enable
/// Device Flow" on. It is public, not a secret. While it is empty, only
/// connecting with a pasted token is offered.
const CLIENT_ID: &str = "";
/// Private repositories are only reachable with GitHub's full `repo` scope.
const SCOPE: &str = "repo";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The token is wrong, expired or revoked. Retrying cannot help.
    Auth,
    /// The file changed on GitHub since it was read.
    Stale,
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Auth => f.write_str("GitHub did not accept the token. It may be mistyped, expired or revoked."),
            Error::Stale => f.write_str("The workspaces on GitHub changed while saving. Try again."),
            Error::Other(m) => f.write_str(m),
        }
    }
}

fn other(m: impl Into<String>) -> Error {
    Error::Other(m.into())
}

/// Where the workspaces are kept. Sync only needs these three calls.
pub trait Remote {
    /// The blob ID of the stored file, or None when there is no file yet.
    fn head(&self) -> Result<Option<String>, Error>;
    fn blob(&self, sha: &str) -> Result<Vec<u8>, Error>;
    /// Replaces the version `over` (None creates the file) and returns the
    /// new blob ID. Fails with `Stale` when `over` is no longer current.
    fn put(&self, text: &str, over: Option<&str>) -> Result<String, Error>;
}

#[derive(Clone)]
pub struct Client {
    http: Http,
    api: String,
    token: String,
}

pub struct Repo {
    client: Client,
    /// "owner/name".
    full_name: String,
    /// The user accepted that everyone can read the workspaces.
    allow_public: bool,
}

/// A repository the workspaces could be kept in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoInfo {
    /// "owner/name".
    pub full_name: String,
    pub private: bool,
}

/// A sign-in waiting for the user to type `user_code` on GitHub's page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCode {
    device_code: String,
    pub user_code: String,
    pub page: String,
    pub interval: Duration,
}

pub enum Poll {
    Token(String),
    /// Not approved yet; ask again after this long.
    Wait(Duration),
}

/// The API's address. Debug builds can point it at a stand-in server.
fn api_base() -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("OXIDE_POST_GITHUB_API") {
        return v;
    }
    "https://api.github.com".into()
}

fn web_base() -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("OXIDE_POST_GITHUB_API") {
        return v;
    }
    "https://github.com".into()
}

fn client_id() -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("OXIDE_POST_GITHUB_CLIENT_ID") {
        return v;
    }
    CLIENT_ID.into()
}

pub fn can_sign_in() -> bool {
    !client_id().is_empty()
}

/// Whether GitHub takes this as a repository name unchanged.
pub fn valid_repo_name(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn http() -> Result<Http, Error> {
    Http::builder()
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(15))
        .user_agent(concat!("OxidePost/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| other(e.to_string()))
}

const ODD_ANSWER: &str = "GitHub sent an answer Oxide Post does not understand.";

fn web_post(base: &str, path: &str, form: &[(&str, &str)]) -> Result<Value, Error> {
    let r = http()?.post(format!("{base}{path}")).header(header::ACCEPT, "application/json").form(form);
    let r = r.send().map_err(|_| other("Could not reach GitHub. Check your internet connection."))?;
    // Refusals carry their reason in the body, whatever the status is.
    r.json().map_err(|_| other(ODD_ANSWER))
}

/// Starts a sign-in (GitHub's device flow, which needs no app secret).
pub fn start_sign_in() -> Result<DeviceCode, Error> {
    start_at(&web_base(), &client_id())
}

fn start_at(base: &str, id: &str) -> Result<DeviceCode, Error> {
    let v = web_post(base, "/login/device/code", &[("client_id", id), ("scope", SCOPE)])?;
    if let Some(e) = v["error"].as_str() {
        return Err(sign_in_error(e));
    }
    let page = text(&v, "verification_uri")?.to_string();
    // The page is opened in the browser, so it must really be a web page.
    if !page.starts_with("https://") {
        return Err(other(ODD_ANSWER));
    }
    Ok(DeviceCode {
        device_code: text(&v, "device_code")?.into(),
        user_code: text(&v, "user_code")?.into(),
        page,
        interval: Duration::from_secs(v["interval"].as_u64().unwrap_or(5).clamp(1, 60)),
    })
}

/// Asks whether the user has approved the sign-in.
pub fn poll_sign_in(code: &DeviceCode) -> Result<Poll, Error> {
    poll_at(&web_base(), &client_id(), code)
}

fn poll_at(base: &str, id: &str, code: &DeviceCode) -> Result<Poll, Error> {
    let form = [
        ("client_id", id),
        ("device_code", code.device_code.as_str()),
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
    ];
    let v = web_post(base, "/login/oauth/access_token", &form)?;
    match v["error"].as_str() {
        None => Ok(Poll::Token(text(&v, "access_token")?.into())),
        Some("authorization_pending") => Ok(Poll::Wait(code.interval)),
        Some("slow_down") => {
            let secs = v["interval"].as_u64().unwrap_or(code.interval.as_secs() + 5);
            Ok(Poll::Wait(Duration::from_secs(secs.clamp(1, 120))))
        }
        Some(e) => Err(sign_in_error(e)),
    }
}

fn sign_in_error(code: &str) -> Error {
    other(match code {
        "expired_token" => "The code expired before it was used. Sign in again for a new one.".into(),
        "access_denied" => "The sign-in was cancelled on GitHub.".into(),
        _ => format!("GitHub refused the sign-in ({code})."),
    })
}

fn check(r: Response) -> Result<Response, Error> {
    let status = r.status();
    if status.is_success() {
        return Ok(r);
    }
    let limited = r.headers().get("x-ratelimit-remaining").is_some_and(|v| v.as_bytes() == b"0")
        || r.headers().contains_key(header::RETRY_AFTER);
    let message = r.json::<Value>().ok().and_then(|v| v["message"].as_str().map(String::from)).unwrap_or_default();
    Err(match status {
        StatusCode::UNAUTHORIZED => Error::Auth,
        StatusCode::TOO_MANY_REQUESTS => other("GitHub is limiting requests right now. Try again in a while."),
        StatusCode::FORBIDDEN if limited => other("GitHub is limiting requests right now. Try again in a while."),
        StatusCode::FORBIDDEN => other("The token is not allowed to do this. It needs read and write access to the repository's contents."),
        _ if message.is_empty() => other(format!("GitHub returned {status}.")),
        _ => other(format!("GitHub returned {status}: {message}")),
    })
}

fn is_missing(r: &Response) -> bool {
    r.status() == StatusCode::NOT_FOUND
}

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, Error> {
    v[key].as_str().filter(|s| !s.is_empty()).ok_or_else(|| other(ODD_ANSWER))
}

impl Client {
    pub fn new(token: &str) -> Result<Client, Error> {
        Self::with_api(token, &api_base())
    }

    pub fn with_api(token: &str, api: &str) -> Result<Client, Error> {
        Ok(Client { http: http()?, api: api.trim_end_matches('/').into(), token: token.trim().into() })
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.api))
            .bearer_auth(&self.token)
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    fn send(&self, r: RequestBuilder) -> Result<Response, Error> {
        r.send().map_err(|e| {
            if e.is_builder() {
                // A token with line breaks or odd characters is no valid header.
                Error::Auth
            } else if e.is_timeout() {
                other("GitHub took too long to answer.")
            } else {
                other("Could not reach GitHub. Check your internet connection.")
            }
        })
    }

    fn json(&self, r: RequestBuilder) -> Result<Value, Error> {
        check(self.send(r)?)?.json().map_err(|_| other(ODD_ANSWER))
    }

    /// The account the token belongs to.
    pub fn login(&self) -> Result<String, Error> {
        let v = self.json(self.request(Method::GET, "/user"))?;
        Ok(text(&v, "login")?.to_string())
    }

    /// Every repository the token can write to, most recently used first.
    pub fn repos(&self) -> Result<Vec<RepoInfo>, Error> {
        const PAGE: usize = 100;
        let mut all = vec![];
        for page in 1.. {
            let v = self.json(self.request(Method::GET, &format!("/user/repos?per_page={PAGE}&sort=pushed&page={page}")))?;
            let list = v.as_array().ok_or_else(|| other(ODD_ANSWER))?;
            all.extend(list.iter().filter(|r| usable(r).is_ok()).filter_map(info));
            if list.len() < PAGE {
                break;
            }
        }
        Ok(all)
    }

    /// Creates a private repository in the user's account.
    pub fn create_repo(&self, name: &str) -> Result<RepoInfo, Error> {
        let body = json!({
            "name": name,
            "private": true,
            "auto_init": true,
            "description": "Workspaces saved by Oxide Post",
        });
        let r = self.send(self.request(Method::POST, "/user/repos").json(&body))?;
        match r.status() {
            StatusCode::UNPROCESSABLE_ENTITY => Err(other(format!("GitHub did not create {name}. You may already have a repository with that name."))),
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
                Err(other("This token is not allowed to create repositories. Create one on GitHub, or choose one from the list."))
            }
            _ => info(&check(r)?.json().map_err(|_| other(ODD_ANSWER))?).ok_or_else(|| other(ODD_ANSWER)),
        }
    }

    pub fn repo(self, full_name: &str, allow_public: bool) -> Repo {
        Repo { client: self, full_name: full_name.into(), allow_public }
    }
}

fn info(v: &Value) -> Option<RepoInfo> {
    // Anything not plainly private counts as public.
    Some(RepoInfo { full_name: v["full_name"].as_str()?.into(), private: v["private"].as_bool() == Some(true) })
}

/// Whether workspaces can be saved in this repository at all.
fn usable(v: &Value) -> Result<(), Error> {
    if v["archived"].as_bool() == Some(true) {
        return Err(other("That repository is archived, so nothing can be saved in it."));
    }
    if v["permissions"]["push"].as_bool() == Some(false) {
        return Err(other("You can read that repository but not write to it."));
    }
    Ok(())
}

impl Repo {
    fn path(&self, rest: &str) -> String {
        format!("/repos/{}{rest}", self.full_name)
    }

    /// A repository that became public since it was chosen gets nothing more.
    fn check_access(&self) -> Result<(), Error> {
        let r = self.client.send(self.client.request(Method::GET, &self.path("")))?;
        if is_missing(&r) {
            return Err(other(format!("{} is gone, or the token can no longer see it.", self.full_name)));
        }
        let v: Value = check(r)?.json().map_err(|_| other(ODD_ANSWER))?;
        if !self.allow_public && v["private"].as_bool() != Some(true) {
            return Err(other(format!(
                "{} is public now, so anyone could read your workspaces. Make it private, or choose the repository again to accept that.",
                self.full_name
            )));
        }
        usable(&v)
    }
}

impl Remote for Repo {
    fn head(&self) -> Result<Option<String>, Error> {
        let r = self.client.send(self.client.request(Method::GET, &self.path(&format!("/contents/{REMOTE_FILE}"))))?;
        if is_missing(&r) {
            // No file yet, or no repository: only the first may be filled.
            self.check_access()?;
            return Ok(None);
        }
        let v: Value = check(r)?.json().map_err(|_| other(ODD_ANSWER))?;
        Ok(Some(text(&v, "sha")?.to_string()))
    }

    /// Blobs are read by ID, which also works past the contents API's 1 MB.
    fn blob(&self, sha: &str) -> Result<Vec<u8>, Error> {
        let raw = header::HeaderMap::from_iter([(header::ACCEPT, header::HeaderValue::from_static("application/vnd.github.raw+json"))]);
        // `headers` replaces the usual JSON type; `header` would add to it.
        let r = self.client.request(Method::GET, &self.path(&format!("/git/blobs/{sha}"))).headers(raw);
        let r = self.client.send(r)?;
        let b = check(r)?.bytes().map_err(|_| other("The download from GitHub stopped early."))?;
        Ok(b.to_vec())
    }

    fn put(&self, content: &str, over: Option<&str>) -> Result<String, Error> {
        self.check_access()?;
        let mut body = json!({
            "message": "Save workspaces from Oxide Post",
            "content": base64::engine::general_purpose::STANDARD.encode(content),
        });
        if let Some(sha) = over {
            body["sha"] = sha.into();
        }
        let r = self.client.request(Method::PUT, &self.path(&format!("/contents/{REMOTE_FILE}"))).json(&body);
        let r = self.client.send(r)?;
        // 409: `over` is outdated. 422 without one: the file exists by now.
        if r.status() == StatusCode::CONFLICT || (over.is_none() && r.status() == StatusCode::UNPROCESSABLE_ENTITY) {
            return Err(Error::Stale);
        }
        let v: Value = check(r)?.json().map_err(|_| other(ODD_ANSWER))?;
        Ok(text(&v["content"], "sha")?.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};

    #[test]
    fn repo_names() {
        assert!(valid_repo_name("oxide-post_data.2"));
        for bad in ["", ".", "..", "a/b", "a b", "x?y", "é"] {
            assert!(!valid_repo_name(bad), "{bad}");
        }
    }

    /// Answers one request per entry and returns the requests it got.
    fn serve(answers: Vec<(&'static str, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let mut seen = vec![];
            for (status, body) in answers {
                let (mut s, _) = l.accept().unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let (mut req, mut len) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    req += &line;
                }
                let mut b = vec![0; len];
                r.read_exact(&mut b).unwrap();
                req += &String::from_utf8(b).unwrap();
                seen.push(req);
                write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            seen
        });
        (url, h)
    }

    const PRIVATE: &str = r#"{"full_name":"me/workspaces","private":true,"permissions":{"push":true}}"#;

    #[test]
    fn signs_in_with_a_code() {
        let (url, h) = serve(vec![
            ("200 OK", r#"{"device_code":"dev","user_code":"AB-12","verification_uri":"https://github.com/login/device","interval":5}"#),
            ("200 OK", r#"{"error":"authorization_pending"}"#),
            ("200 OK", r#"{"error":"slow_down","interval":10}"#),
            ("200 OK", r#"{"access_token":"test-token"}"#),
            ("200 OK", r#"{"error":"access_denied"}"#),
            ("200 OK", r#"{"device_code":"d","user_code":"u","verification_uri":"file:///x"}"#),
        ]);
        let code = start_at(&url, "id").unwrap();
        assert_eq!((code.user_code.as_str(), code.page.as_str()), ("AB-12", "https://github.com/login/device"));
        let wait = |r| matches!(r, Ok(Poll::Wait(d)) if d >= Duration::from_secs(5));
        assert!(wait(poll_at(&url, "id", &code)));
        assert!(matches!(poll_at(&url, "id", &code), Ok(Poll::Wait(d)) if d == Duration::from_secs(10)));
        assert!(matches!(poll_at(&url, "id", &code), Ok(Poll::Token(t)) if t == "test-token"));
        assert!(poll_at(&url, "id", &code).err().unwrap().to_string().contains("cancelled"));
        assert!(start_at(&url, "id").is_err());
        let seen = h.join().unwrap();
        assert!(seen[0].contains("client_id=id&scope=repo") && seen[1].contains("device_code=dev"));
    }

    #[test]
    fn lists_every_page_of_writable_repos() {
        let row = |i: usize, extra: &str| format!(r#"{{"full_name":"me/r{i}","private":{}{extra}}}"#, i % 2 == 0);
        let first = format!("[{}]", (0..100).map(|i| row(i, "")).collect::<Vec<_>>().join(","));
        let last = format!(
            "[{},{},{}]",
            row(100, ""),
            row(101, r#","archived":true"#),
            row(102, r#","permissions":{"push":false}"#)
        );
        let (url, h) = serve(vec![("200 OK", first.leak()), ("200 OK", last.leak())]);
        let all = Client::with_api("t", &url).unwrap().repos().unwrap();
        assert_eq!(all.len(), 101);
        assert_eq!((all[100].full_name.as_str(), all[100].private, all[1].private), ("me/r100", true, false));
        assert!(h.join().unwrap()[1].contains("page=2"));
    }

    #[test]
    fn creates_a_private_repo() {
        let (url, h) = serve(vec![("201 Created", PRIVATE), ("422 Unprocessable Entity", "{}")]);
        let c = Client::with_api("test-token", &url).unwrap();
        assert_eq!(c.create_repo("workspaces").unwrap(), RepoInfo { full_name: "me/workspaces".into(), private: true });
        assert!(c.create_repo("workspaces").unwrap_err().to_string().contains("already"));
        let seen = h.join().unwrap();
        assert!(seen[0].starts_with("POST /user/repos ") && seen[0].contains(r#""private":true"#));
        assert!(seen[0].to_lowercase().contains("authorization: bearer test-token"));
    }

    #[test]
    fn public_repos_need_consent() {
        const PUBLIC: &str = r#"{"full_name":"me/workspaces","private":false}"#;
        let (url, h) = serve(vec![("200 OK", PUBLIC), ("200 OK", PUBLIC), ("200 OK", r#"{"content":{"sha":"bb"}}"#)]);
        let c = Client::with_api("t", &url).unwrap();
        assert!(c.clone().repo("me/workspaces", false).put("hi", None).unwrap_err().to_string().contains("public"));
        assert_eq!(c.repo("me/workspaces", true).put("hi", None).unwrap(), "bb");
        h.join().unwrap();
    }

    #[test]
    fn reads_and_writes_the_file() {
        let (url, h) = serve(vec![
            ("200 OK", r#"{"sha":"aa"}"#),
            ("200 OK", "{raw}"),
            ("200 OK", PRIVATE),
            ("200 OK", r#"{"content":{"sha":"bb"}}"#),
            ("200 OK", PRIVATE),
            ("409 Conflict", "{}"),
        ]);
        let r = Client::with_api("t", &url).unwrap().repo("me/workspaces", false);
        assert_eq!(r.head().unwrap().as_deref(), Some("aa"));
        assert_eq!(r.blob("aa").unwrap(), b"{raw}");
        assert_eq!(r.put("hi", Some("aa")).unwrap(), "bb");
        assert_eq!(r.put("hi", Some("aa")), Err(Error::Stale));
        let seen = h.join().unwrap();
        assert!(seen[1].contains("application/vnd.github.raw+json") && !seen[1].contains("vnd.github+json"));
        assert!(seen[3].starts_with("PUT /repos/me/workspaces/contents/oxidepost.json "));
        assert!(seen[3].contains(r#""sha":"aa""#) && seen[3].contains(r#""content":"aGk=""#));
    }

    /// Oxide Board may save in the same repository at the same moment. GitHub then
    /// refuses this save, although this app's own file did not change.
    #[test]
    fn shares_a_repository_with_another_app() {
        use crate::core::sync::{Outcome, sync};
        let saved = r#"{"content":{"sha":"bb"}}"#;
        let (url, h) = serve(vec![
            // The first save here; the other app's file is already there.
            ("404 Not Found", "{}"),
            ("200 OK", PRIVATE),
            ("200 OK", PRIVATE),
            ("409 Conflict", "{}"),
            ("404 Not Found", "{}"),
            ("200 OK", PRIVATE),
            ("200 OK", PRIVATE),
            ("201 Created", saved),
            // A later save.
            ("200 OK", r#"{"sha":"bb"}"#),
            ("200 OK", PRIVATE),
            ("409 Conflict", "{}"),
            ("200 OK", r#"{"sha":"bb"}"#),
            ("200 OK", PRIVATE),
            ("200 OK", r#"{"content":{"sha":"cc"}}"#),
        ]);
        let repo = Client::with_api("t", &url).unwrap().repo("me/shared", false);
        let mut d = crate::core::default_data();
        let Ok(Outcome::Same(base)) = sync(&repo, None, &d) else { panic!() };
        assert_eq!(base.sha, "bb");
        d.workspaces[0].name = "Changed".into();
        let Ok(Outcome::Same(base)) = sync(&repo, Some(&base), &d) else { panic!() };
        assert_eq!(base.sha, "cc");
        // Only this app's file is ever read or written.
        for r in h.join().unwrap().iter().filter(|r| r.contains("/contents/")) {
            assert!(r.lines().next().unwrap().contains("/contents/oxidepost.json "), "{r}");
        }
    }

    #[test]
    fn explains_failures() {
        let (url, h) = serve(vec![("401 Unauthorized", "{}"), ("404 Not Found", "{}"), ("404 Not Found", "{}")]);
        let c = Client::with_api("t", &url).unwrap();
        assert_eq!(c.login(), Err(Error::Auth));
        // A repository that is gone is not an empty one.
        assert!(c.repo("me/workspaces", false).head().unwrap_err().to_string().contains("gone"));
        h.join().unwrap();
        assert_eq!(Client::with_api("a\nb", "http://127.0.0.1:1").unwrap().login(), Err(Error::Auth));
    }
}
