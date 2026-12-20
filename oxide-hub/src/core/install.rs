//! Installed apps on Windows. Port of `internal/install`.
//!
//! The setup the suite ships is NSIS: a per-user install that registers itself
//! under `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\<identifier>`
//! and writes an Uninstall.exe. The hub reads exactly those values (via
//! `reg query`, as the Go build does), so what it shows is what Windows knows.
//! Every call here blocks; run it on a background thread.

use super::catalog::App;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// What Windows knows about a suite app after it is installed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    pub version: String,
    pub location: String,
    pub uninstall: String,
    pub icon: String,
}

/// Where installed state is read from. The real one runs `reg query`; tests
/// use a fake so they never touch the registry.
pub trait Registry: Send + Sync {
    /// The text `reg query <key>` prints, or `None` when the key is missing.
    fn query(&self, key: &str) -> Option<String>;
}

/// The real registry, read through `reg.exe` with no console window.
pub struct SystemRegistry;

impl Registry for SystemRegistry {
    fn query(&self, key: &str) -> Option<String> {
        if !cfg!(windows) {
            return None;
        }
        let out = hidden(Command::new("reg").args(["query", key])).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// The per-user uninstall key the setup writes.
pub fn uninstall_key(app: &App) -> String {
    format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{}", app.identifier)
}

/// Keeps a console child such as reg.exe from flashing a window.
fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Reads the app's uninstall key from the real registry.
pub fn read_installed(app: &App) -> Option<Info> {
    read_installed_with(&SystemRegistry, app)
}

pub fn read_installed_with(reg: &dyn Registry, app: &App) -> Option<Info> {
    parse_reg_output(&reg.query(&uninstall_key(app))?)
}

/// Matches Go's `^\s+(\S+)\s+(REG_[A-Z_]+)\s+(.*)$`; returns (name, value).
fn reg_value(line: &str) -> Option<(&str, &str)> {
    if !line.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = line.trim_start();
    let name_end = rest.find(char::is_whitespace)?;
    let (name, rest) = rest.split_at(name_end);
    let rest = rest.trim_start();
    let ty_end = rest.find(char::is_whitespace)?;
    let (ty, value) = rest.split_at(ty_end);
    let tail = ty.strip_prefix("REG_")?;
    if tail.is_empty() || !tail.bytes().all(|c| c.is_ascii_uppercase() || c == b'_') {
        return None;
    }
    Some((name, value))
}

/// Parses `reg query` output into the values the hub uses. `None` when none
/// of version, location and uninstall string is present.
pub fn parse_reg_output(out: &str) -> Option<Info> {
    let mut info = Info::default();
    for line in out.split('\n') {
        let Some((name, value)) = reg_value(line.trim_end_matches('\r')) else { continue };
        let value = value.trim().to_string();
        match name.to_lowercase().as_str() {
            "displayversion" => info.version = value,
            "installlocation" => info.location = value.trim_matches('"').to_string(),
            "uninstallstring" => info.uninstall = value,
            "displayicon" => info.icon = value,
            _ => {}
        }
    }
    if info.version.is_empty() && info.location.is_empty() && info.uninstall.is_empty() {
        return None;
    }
    Some(info)
}

const UNSUPPORTED: &str = "Oxide Hub installs Windows apps. Run it on Windows 10 or 11.";

fn dir_of(path: &str) -> PathBuf {
    Path::new(path).parent().map(Path::to_path_buf).filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| PathBuf::from("."))
}

fn exit_text(status: std::process::ExitStatus) -> String {
    match status.code() {
        Some(c) => format!("exit status {c}"),
        None => status.to_string(),
    }
}

/// Installs with NSIS's silent switch, in the setup's own folder, and waits.
pub fn run_setup(path: &Path) -> Result<(), String> {
    if !cfg!(windows) {
        return Err(UNSUPPORTED.into());
    }
    let mut child = hidden(Command::new(path).arg("/S").current_dir(dir_of(&path.to_string_lossy())))
        .spawn()
        .map_err(|e| format!("Could not start the setup: {e}"))?;
    match child.wait() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("The setup stopped with an error: {}", exit_text(s))),
        Err(e) => Err(format!("The setup stopped with an error: {e}")),
    }
}

/// Starts a setup without waiting for it. The NSIS setup closes the running
/// hub itself before replacing its files, so a self-update has to let the
/// installer outlive this process.
pub fn start_setup(path: &Path) -> Result<(), String> {
    if !cfg!(windows) {
        return Err(UNSUPPORTED.into());
    }
    hidden(Command::new(path).arg("/S").current_dir(dir_of(&path.to_string_lossy())))
        .spawn()
        .map(drop)
        .map_err(|e| format!("Could not start the Oxide Hub update: {e}"))
}

/// Runs the registered uninstall string, adding `/S` when it is missing.
/// The NSIS uninstaller copies itself and exits; poll with [`wait_gone`].
pub fn run_uninstaller(info: &Info) -> Result<(), String> {
    if !cfg!(windows) {
        return Err(UNSUPPORTED.into());
    }
    if info.uninstall.trim().is_empty() {
        return Err("Windows does not list an uninstaller for this app. Remove it from Settings > Apps.".into());
    }
    let (exe, mut args) = split_command(&info.uninstall);
    if !has_flag(&args, "/S") {
        args.push("/S".into());
    }
    let mut child = hidden(Command::new(&exe).args(&args).current_dir(dir_of(&exe)))
        .spawn()
        .map_err(|e| format!("Could not start the uninstaller: {e}"))?;
    let _ = child.wait();
    Ok(())
}

/// Starts the installed program and lets it run on its own.
pub fn launch_app(app: &App, info: &Info) -> Result<(), String> {
    if !cfg!(windows) {
        return Err(UNSUPPORTED.into());
    }
    let exe = app_executable(app, info)?;
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    Command::new(&exe).current_dir(dir).spawn().map(drop).map_err(|e| format!("Could not open {}: {e}", app.name))
}

/// The installed program: the registered display icon first, then the
/// executable in the registered install folder.
pub fn app_executable(app: &App, info: &Info) -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if !info.icon.is_empty() {
        let (path, _) = split_command(&info.icon);
        if !path.is_empty() {
            candidates.push(PathBuf::from(path));
        }
    }
    if !info.location.is_empty() {
        candidates.push(Path::new(&info.location).join(&app.exe_name));
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| format!("{} is listed as installed, but its program is missing. Uninstall it and install it again.", app.name))
}

/// Splits a registry command such as `"C:\Program Files\App\Uninstall.exe" /S`
/// into its program and arguments.
pub fn split_command(s: &str) -> (String, Vec<String>) {
    let s = s.trim();
    let fields = |t: &str| t.split_whitespace().map(String::from).collect::<Vec<_>>();
    if let Some(rest) = s.strip_prefix('"') {
        return match rest.find('"') {
            Some(i) => (rest[..i].to_string(), fields(&rest[i + 1..])),
            None => (rest.to_string(), Vec::new()),
        };
    }
    // NSIS always writes quotes, but a path without spaces still parses.
    match s.find([' ', '\t']) {
        Some(i) => (s[..i].to_string(), fields(&s[i + 1..])),
        None => (s.to_string(), Vec::new()),
    }
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a.eq_ignore_ascii_case(flag))
}

/// How often the wait helpers re-read the registry.
pub const POLL: Duration = Duration::from_millis(250);

/// Polls the uninstall key until the app appears with a version.
pub fn wait_installed(reg: &dyn Registry, app: &App, timeout: Duration, poll: Duration) -> Option<Info> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(info) = read_installed_with(reg, app).filter(|i| !i.version.is_empty()) {
            return Some(info);
        }
        if Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(poll);
    }
}

/// Polls the uninstall key until the app is no longer listed.
pub fn wait_gone(reg: &dyn Registry, app: &App, timeout: Duration, poll: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if read_installed_with(reg, app).is_none() {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(poll);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// An in-memory registry: key -> `reg query` text.
    #[derive(Default)]
    pub struct FakeRegistry(pub Mutex<HashMap<String, String>>);

    impl Registry for FakeRegistry {
        fn query(&self, key: &str) -> Option<String> {
            self.0.lock().unwrap().get(key).cloned()
        }
    }

    pub const SAMPLE: &str = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\com.bryanvanwinnendael.oxidepost\r\n    DisplayName    REG_SZ    Oxide Post\r\n    DisplayVersion    REG_SZ    1.0.0\r\n    InstallLocation    REG_SZ    \"C:\\Users\\me\\AppData\\Local\\Oxide Post\"\r\n    UninstallString    REG_SZ    \"C:\\Users\\me\\AppData\\Local\\Oxide Post\\Uninstall.exe\" /S\r\n    DisplayIcon    REG_SZ    C:\\Users\\me\\AppData\\Local\\Oxide Post\\oxide-post.exe\r\n    NoModify    REG_DWORD    0x1\r\n\r\n";

    #[test]
    fn parses_reg_query_output() {
        let info = parse_reg_output(SAMPLE).unwrap();
        assert_eq!(info.version, "1.0.0");
        assert_eq!(info.location, r"C:\Users\me\AppData\Local\Oxide Post");
        assert_eq!(info.uninstall, r#""C:\Users\me\AppData\Local\Oxide Post\Uninstall.exe" /S"#);
        assert_eq!(info.icon, r"C:\Users\me\AppData\Local\Oxide Post\oxide-post.exe");
        assert_eq!(parse_reg_output("\r\nHKEY_CURRENT_USER\\X\r\n    DisplayName    REG_SZ    Go\r\n"), None);
        assert_eq!(parse_reg_output("DisplayVersion    REG_SZ    1.0.0"), None, "needs leading whitespace");
    }

    #[test]
    fn splits_commands() {
        assert_eq!(split_command(r#""C:\Program Files\App\Uninstall.exe" /S _?=x"#), (r"C:\Program Files\App\Uninstall.exe".into(), vec!["/S".into(), "_?=x".into()]));
        assert_eq!(split_command(r#""C:\App\u.exe"#), (r"C:\App\u.exe".into(), vec![]));
        assert_eq!(split_command(r"C:\App\u.exe /s"), (r"C:\App\u.exe".into(), vec!["/s".into()]));
        assert_eq!(split_command(r"  C:\App\u.exe  "), (r"C:\App\u.exe".into(), vec![]));
        assert!(has_flag(&["/s".into()], "/S"));
    }

    #[test]
    fn reads_and_waits_through_the_backend() {
        let app = crate::core::catalog::fallback().remove(0);
        let reg = FakeRegistry::default();
        assert_eq!(read_installed_with(&reg, &app), None);
        assert!(wait_gone(&reg, &app, Duration::ZERO, Duration::ZERO));
        assert_eq!(wait_installed(&reg, &app, Duration::ZERO, Duration::ZERO), None);
        reg.0.lock().unwrap().insert(uninstall_key(&app), SAMPLE.into());
        assert_eq!(wait_installed(&reg, &app, Duration::ZERO, Duration::ZERO).unwrap().version, "1.0.0");
        assert!(!wait_gone(&reg, &app, Duration::ZERO, Duration::ZERO));
    }

    #[test]
    fn missing_program_is_an_error() {
        let app = crate::core::catalog::fallback().remove(0);
        let info = Info { location: r"Z:\nowhere\oxide-hub-test".into(), icon: r#""Z:\nowhere\x.exe",0"#.into(), ..Default::default() };
        assert!(app_executable(&app, &info).unwrap_err().contains("its program is missing"));
        let dir = std::env::temp_dir().join(format!("oxide-hub-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("oxide-post.exe"), b"MZ").unwrap();
        let info = Info { location: dir.to_string_lossy().into_owned(), ..info };
        assert_eq!(app_executable(&app, &info).unwrap(), dir.join("oxide-post.exe"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(run_uninstaller(&Info::default()).is_err());
    }
}
