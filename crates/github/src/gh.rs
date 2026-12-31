use crate::{nodes, text, text::picture_host};
use serde_json::{Value, json};
use std::{
    fmt,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

const AGAIN: Duration = Duration::from_secs(1);
const PATIENCE: Duration = Duration::from_secs(90);
/// Covers `gh`'s 2-minute `refreshExchangeTimeout` plus a persist margin.
const GRACE: Duration = Duration::from_secs(130);
const PROBE_PATIENCE: Duration = Duration::from_secs(5);
const PROBE_GRACE: Duration = Duration::from_secs(2);
/// First `gh` release with `auth token --no-refresh`.
const NO_REFRESH: (u32, u32) = (2, 103);
const HOPS: usize = 4;
/// Said each time, because `GH_HOST` may point `gh` to another server.
const HOST: &str = "--hostname=github.com";
const LARGEST_PICTURE: u64 = 20 * 1024 * 1024;
const MAX_ERROR: usize = 64 * 1024;
/// The first `gh` whose login can skip the question about SSH keys, which a window cannot answer.
pub const NEEDED: (u32, u32) = (2, 48);

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Fault {
    NoGh,
    /// The one there is older than `NEEDED`, and what was asked of it did not work.
    Outdated(PathBuf),
    LoggedOut,
    Offline,
    /// GitHub asked to slow down.
    Limited,
    /// `gh` now has the session of this other account.
    Switched(String),
    /// It was deleted, or the user can no longer see it.
    Gone,
    Other(String),
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Fault::NoGh => f.write_str("gh is not installed"),
            Fault::Outdated(at) => {
                let (at, (major, minor)) = (at.display(), NEEDED);
                write!(f, "{at} is too old: {major}.{minor} or later is needed")
            }
            Fault::LoggedOut => f.write_str("gh has no session"),
            Fault::Offline => f.write_str("no connection"),
            Fault::Limited => f.write_str("rate limited"),
            Fault::Switched(account) => write!(f, "the session is of {account}"),
            Fault::Gone => f.write_str("not found"),
            Fault::Other(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for Fault {}

/// Where answers come from, so the rules can be tested without a network.
pub trait Source: Send + Sync {
    /// The `data` of a query. What GitHub could not find comes as null, and in place of a part it
    /// could not answer comes the reason. `part` tells them apart.
    fn graphql(&self, query: &str) -> Result<Value, Fault>;
    fn rest(&self, path: &str) -> Result<String, Fault>;
    fn picture(&self, url: &str) -> Result<Vec<u8>, Fault>;
}

#[derive(Debug)]
pub struct Gh {
    program: PathBuf,
    version: OnceLock<Option<(u32, u32)>>,
}

/// An app opened from the Finder or the Start menu does not get the PATH of the terminal.
fn find(name: &str) -> Vec<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    folders.extend(
        [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/home/linuxbrew/.linuxbrew/bin",
            "/snap/bin",
            "C:\\Program Files\\GitHub CLI",
        ]
        .map(PathBuf::from),
    );
    folders.extend(dirs::home_dir().map(|h| h.join(".local/bin")));
    let mut found = vec![];
    for file in folders.into_iter().map(|f| f.join(&file)).filter(|f| f.is_file()) {
        if !found.contains(&file) {
            found.push(file);
        }
    }
    found
}

impl Gh {
    pub fn find() -> Result<Self, Fault> {
        Self::all().next().ok_or(Fault::NoGh)
    }

    fn all() -> impl Iterator<Item = Self> {
        find("gh").into_iter().map(Self::at)
    }

    pub fn at(program: PathBuf) -> Self {
        Self { program, version: OnceLock::new() }
    }

    fn version(&self) -> Result<Option<(u32, u32)>, Fault> {
        if let Some(&cached) = self.version.get() {
            return Ok(cached);
        }
        let (done, out, err) = self.run_with(&["--version"], None, PROBE_PATIENCE, PROBE_GRACE)?;
        if !done {
            return Err(fault(&err));
        }
        let found = version(&String::from_utf8_lossy(&out));
        let _ = self.version.set(found);
        Ok(found)
    }

    fn check_age(&self) -> Result<(), Fault> {
        let old = self.version().ok().flatten().is_some_and(|version| version < NEEDED);
        if old { Err(Fault::Outdated(self.program.clone())) } else { Ok(()) }
    }

    /// An old `gh` fails without saying that its age is why. The version is read once per `Gh`
    /// and reused here.
    fn blame(&self, fault: Fault) -> Fault {
        self.check_age().err().unwrap_or(fault)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        command
    }

    /// Asks twice when GitHub itself stumbles, which passes at once.
    fn ask(&self, args: &[&str], input: Option<&str>) -> Result<(bool, Vec<u8>, String), Fault> {
        let answer = self.run(args, input)?;
        if answer.0
            || !["HTTP 500", "HTTP 502", "HTTP 503", "HTTP 504"]
                .iter()
                .any(|e| answer.2.contains(e))
        {
            return Ok(answer);
        }
        std::thread::sleep(AGAIN);
        self.run(args, input)
    }

    fn run(&self, args: &[&str], input: Option<&str>) -> Result<(bool, Vec<u8>, String), Fault> {
        self.run_with(args, input, PATIENCE, GRACE)
    }

    fn run_with(
        &self,
        args: &[&str],
        input: Option<&str>,
        patience: Duration,
        grace: Duration,
    ) -> Result<(bool, Vec<u8>, String), Fault> {
        let broken = |e: std::io::Error| Fault::Other(format!("gh: {e}"));
        let mut command = self.command(args);
        if input.is_some() {
            command.stdin(Stdio::piped());
        }
        let mut child = command.spawn().map_err(broken)?;
        if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
            // A process that already ended explains itself in its own output.
            pipe.write_all(input.as_bytes()).ok();
        }
        let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        std::thread::scope(|threads| {
            let out = threads.spawn(move || {
                let mut all = vec![];
                out.read_to_end(&mut all).map(|_| all)
            });
            let err = threads.spawn(move || {
                let mut all = String::new();
                err.read_to_string(&mut all).ok();
                all
            });
            let done = wait_with(&mut child, patience, grace).map_err(broken)?;
            let out = out.join().unwrap().map_err(broken)?;
            Ok((done, out, err.join().unwrap()))
        })
    }
}

#[cfg(unix)]
fn send_term(child: &Child) {
    let Some(pid) = i32::try_from(child.id()).ok().filter(|&p| p > 0) else {
        return;
    };
    // Child has not been reaped yet, so pid still names it.
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
}

fn wait(child: &mut Child) -> std::io::Result<bool> {
    wait_with(child, PATIENCE, GRACE)
}

fn wait_with(child: &mut Child, patience: Duration, grace: Duration) -> std::io::Result<bool> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if start.elapsed() > patience {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    #[cfg(unix)]
    {
        send_term(child);
        let term_start = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                return if status.code().is_some() {
                    Ok(status.success())
                } else {
                    Err(std::io::ErrorKind::TimedOut.into())
                };
            }
            if term_start.elapsed() > grace {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    #[cfg(not(unix))]
    let _ = grace;
    child.kill()?;
    child.wait()?;
    Err(std::io::ErrorKind::TimedOut.into())
}

/// `None` for a development build, which names no version or a commit after a dash.
fn version(said: &str) -> Option<(u32, u32)> {
    let number = said.strip_prefix("gh version ")?.split_whitespace().next()?;
    let mut parts = number.split('.').filter(|_| !number.contains('-'));
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn fault(said: &str) -> Fault {
    let low = said.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    // GitHub was reached, and it is the one that ran out of time.
    let gave_up = has(&["http 504", "while executing your query"]);
    if has(&["http 401", "bad credentials", "gh auth login", "not logged", "no oauth token"]) {
        Fault::LoggedOut
    } else if has(&["rate limit", "http 429", "abuse detection"]) {
        Fault::Limited
    } else if has(&["error connecting", "dial tcp", "no such host", "network is", "connection re"])
        || has(&["timeout", "timed out"]) && !gave_up
    {
        Fault::Offline
    } else if has(&["http 404"]) {
        Fault::Gone
    } else {
        Fault::Other(said.trim().lines().next().unwrap_or("gh failed").to_string())
    }
}

/// Why a picture did not come. `Offline` is worth asking again, also when a server stumbled.
fn lost(error: ureq::Error) -> Fault {
    use ureq::Error::{ConnectionFailed, HostNotFound, Io, StatusCode, Timeout};
    match error {
        Io(_) | Timeout(_) | HostNotFound | ConnectionFailed => Fault::Offline,
        StatusCode(429 | 500..) => Fault::Offline,
        error => Fault::Other(error.to_string()),
    }
}

impl Source for Gh {
    fn graphql(&self, query: &str) -> Result<Value, Fault> {
        let body = json!({ "query": query }).to_string();
        let (_, out, err) = self.ask(&["api", "graphql", HOST, "--input", "-"], Some(&body))?;
        let mut answer: Value = serde_json::from_slice(&out).unwrap_or_default();
        // A repo that is gone fails the command but still brings the others.
        let mut data = match answer.get_mut("data").map(Value::take) {
            Some(data) if data.is_object() => data,
            _ => return Err(fault(&format!("{err}\n{}", String::from_utf8_lossy(&out)))),
        };
        for error in nodes(&answer, "/errors") {
            let inside = error.pointer("/path/1").is_some();
            // What is not there stays null, and so does a detail this user may not see.
            match text(error, "/type") {
                "NOT_FOUND" => continue,
                "FORBIDDEN" | "INSUFFICIENT_SCOPES" if inside => continue,
                _ => {}
            }
            let why = text(error, "/message");
            match error.pointer("/path/0").and_then(Value::as_str) {
                Some(part) => data[part] = why.into(),
                None => return Err(fault(why)),
            }
        }
        Ok(data)
    }

    fn rest(&self, path: &str) -> Result<String, Fault> {
        let (done, out, err) = self.ask(&["api", HOST, path], None)?;
        let out = String::from_utf8_lossy(&out).into_owned();
        if done { Ok(out) } else { Err(fault(&err)) }
    }

    fn picture(&self, url: &str) -> Result<Vec<u8>, Fault> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(40)))
            .user_agent("atalaya")
            .build()
            .into();
        let mut at = url.to_string();
        // By hand, so no step leaves GitHub.
        for _ in 0..HOPS {
            if picture_host(&at).is_none() {
                break;
            }
            let mut answer = agent.get(&at).call().map_err(lost)?;
            if !answer.status().is_redirection() {
                let body = answer.body_mut().with_config().limit(LARGEST_PICTURE);
                return body.read_to_vec().map_err(lost);
            }
            let to = answer.headers().get("location").and_then(|to| to.to_str().ok());
            at = to.unwrap_or_default().to_string();
        }
        Err(Fault::Other("the picture is not in GitHub".into()))
    }
}

/// How the window reaches GitHub. Tests put their own in its place.
pub trait Door: Send + Sync {
    fn open(&self) -> Result<Arc<dyn Source>, Fault>;
    fn log_in(&self, say: &dyn Fn(String)) -> Result<(), Fault>;
    /// Whether `gh` is new enough for `log_in`. It asks nothing to GitHub.
    fn updated(&self) -> Result<(), Fault>;
}

pub struct GhDoor;

impl Door for GhDoor {
    fn open(&self) -> Result<Arc<dyn Source>, Fault> {
        first(Gh::all(), |gh| access(&gh).map(|_| Arc::new(gh) as _))
    }

    fn log_in(&self, say: &dyn Fn(String)) -> Result<(), Fault> {
        first(Gh::all(), |gh| log_in(&gh, say))
    }

    fn updated(&self) -> Result<(), Fault> {
        first(Gh::all(), |gh| {
            gh.version()?;
            gh.check_age()
        })
    }
}

/// What the first `gh` answers. Only one that is too old gives way to the next: the update may
/// be in another folder.
pub fn first<T>(
    all: impl Iterator<Item = Gh>,
    ask: impl Fn(Gh) -> Result<T, Fault>,
) -> Result<T, Fault> {
    let mut old = None;
    for gh in all {
        match ask(gh) {
            Err(fault @ Fault::Outdated(_)) => old = old.or(Some(fault)),
            answer => return answer,
        }
    }
    Err(old.unwrap_or(Fault::NoGh))
}

/// Reads up to `MAX_ERROR` bytes lossily and sinks the rest so the child never blocks on a full pipe.
fn read_error(mut err: impl Read) -> String {
    let mut head = Vec::new();
    let _ = err.by_ref().take(MAX_ERROR as u64).read_to_end(&mut head);
    let _ = std::io::copy(&mut err, &mut std::io::sink());
    String::from_utf8_lossy(&head).into_owned()
}

/// Whether `gh` has a session. On `gh >= 2.103`, `--no-refresh` keeps the check local so it
/// never rotates an expiring token.
pub fn access(gh: &Gh) -> Result<(), Fault> {
    let broken = |e: std::io::Error| Fault::Other(format!("gh: {e}"));
    let args: &[&str] = if gh.version()?.is_some_and(|v| v >= NO_REFRESH) {
        &["auth", "token", HOST, "--no-refresh"]
    } else {
        &["auth", "token", HOST]
    };
    // The token goes nowhere: only whether there is one matters.
    let mut command = gh.command(args);
    let mut child = command.stdout(Stdio::null()).spawn().map_err(broken)?;
    let err = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || read_error(err));
    match wait(&mut child) {
        Ok(true) => Ok(()),
        Ok(false) => {
            let err = reader.join().unwrap_or_default();
            let reason = if err.trim().is_empty() {
                Fault::LoggedOut
            } else {
                match fault(&err) {
                    Fault::LoggedOut => Fault::LoggedOut,
                    _ => Fault::Other(err.trim().lines().next().unwrap_or("gh failed").to_string()),
                }
            };
            Err(gh.blame(reason))
        }
        Err(e) => Err(broken(e)),
    }
}

pub struct Install {
    /// What to paste in a terminal, when this system has an installer for it.
    pub command: Option<&'static str>,
    pub url: &'static str,
}

pub fn install() -> Install {
    let command = if cfg!(target_os = "macos") {
        (!find("brew").is_empty()).then_some("brew install gh")
    } else if cfg!(windows) {
        Some("winget install --id GitHub.cli")
    } else {
        None
    };
    Install { command, url: "https://cli.github.com" }
}

/// The one-time code inside a line, like `AB12-CD34`.
fn code(line: &str) -> Option<&str> {
    line.split_whitespace().find(|word| {
        let half = |s: &str| {
            s.len() == 4 && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        };
        word.split_once('-').is_some_and(|(a, b)| half(a) && half(b))
    })
}

/// Starts `gh`'s own login and waits until the user finishes it. `say` gets the code to type.
pub fn log_in(gh: &Gh, say: impl Fn(String)) -> Result<(), Fault> {
    let broken = |e: std::io::Error| Fault::Other(format!("gh: {e}"));
    // The login writes a protocol for every account of the host: the one it had stays.
    let had = gh.run(&["config", "get", "git_protocol", "--host", "github.com"], None);
    let ssh = had.is_ok_and(|(done, out, _)| done && out.trim_ascii() == b"ssh");
    let protocol = if ssh { "ssh" } else { "https" };
    let args = ["auth", "login", HOST, "--git-protocol", protocol, "--web", "--skip-ssh-key"];
    let mut command = gh.command(&args);
    let mut child = command.stdout(Stdio::null()).spawn().map_err(broken)?;
    let mut said = String::new();
    for line in BufReader::new(child.stderr.take().unwrap()).lines().map_while(Result::ok) {
        if let Some(code) = code(&line) {
            say(code.to_string());
        }
        said += &line;
        said.push('\n');
    }
    if child.wait().map_err(broken)?.success() { Ok(()) } else { Err(gh.blame(fault(&said))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_is_found_in_what_gh_says() {
        let line = "! First copy your one-time code: 1A2B-C3D4";
        assert_eq!(code(line), Some("1A2B-C3D4"));
        assert_eq!(code("Open this one-time URL: https://github.com/login/device"), None);
    }

    #[test]
    fn only_a_released_gh_has_a_version() {
        assert_eq!(version("gh version 2.108.0 (2026-12-16)\nhttps://github.com"), Some((2, 108)));
        assert_eq!(version("gh version 2.4.0+dfsg1 (2022-03-23 Ubuntu)"), Some((2, 4)));
        for build in ["DEV", "2.0.0-20240102030405-abcdef123456", "2.40.1-12-gabcdef1"] {
            assert_eq!(version(&format!("gh version {build}\n")), None, "{build}");
        }
        assert_eq!(version(""), None);
    }

    #[test]
    fn faults_say_what_to_do_next() {
        assert_eq!(fault("gh: Bad credentials (HTTP 401)"), Fault::LoggedOut);
        assert_eq!(fault("no oauth token found for github.com"), Fault::LoggedOut);
        assert_eq!(fault("error connecting to api.github.com"), Fault::Offline);
        assert_eq!(fault("gh: API rate limit exceeded (HTTP 403)"), Fault::Limited);
        assert_eq!(fault("gh: Not Found (HTTP 404)"), Fault::Gone);
        assert_eq!(fault("gh: HTTP 502"), Fault::Other("gh: HTTP 502".into()));
        for said in [
            "gh: HTTP 504: 504 Gateway Timeout",
            "gh: Something went wrong while executing your query. This may be the result of a timeout",
        ] {
            assert_eq!(fault(said), Fault::Other(said.into()));
        }
        assert_eq!(fault("net/http: TLS handshake timeout"), Fault::Offline);
    }

    #[test]
    fn a_picture_without_a_connection_is_not_a_missing_one() {
        assert_eq!(lost(ureq::Error::HostNotFound), Fault::Offline);
        assert_eq!(
            lost(std::io::Error::from(std::io::ErrorKind::BrokenPipe).into()),
            Fault::Offline
        );
        assert_eq!(lost(ureq::Error::StatusCode(503)), Fault::Offline);
        assert!(matches!(lost(ureq::Error::StatusCode(404)), Fault::Other(_)));
    }

    #[cfg(unix)]
    struct Remove(PathBuf);

    #[cfg(unix)]
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[cfg(unix)]
    fn wait_ready(child: &mut Child) {
        let mut ready = [0u8; 5];
        child.stdout.as_mut().unwrap().read_exact(&mut ready).unwrap();
        assert_eq!(&ready, b"ready");
    }

    #[cfg(unix)]
    #[test]
    fn wait_with_sends_sigterm_before_killing() {
        let marker = std::env::temp_dir().join(format!(
            "atalaya-term-marker-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_file(&marker);
        let _guard = Remove(marker.clone());
        let script = r#"sleep 5 >/dev/null & p=$!
trap 'kill "$p" 2>/dev/null; printf done > "$MARKER"; exit 0' TERM
printf ready
wait "$p""#;
        let mut child = Command::new("sh")
            .args(["-c", script])
            .env("MARKER", &marker)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        wait_ready(&mut child);
        let done = wait_with(&mut child, Duration::from_millis(80), Duration::from_secs(2));
        assert!(matches!(done, Ok(true)), "got {done:?}");
        assert_eq!(std::fs::read_to_string(&marker).unwrap_or_default(), "done");
    }

    #[cfg(unix)]
    #[test]
    fn wait_with_preserves_nonzero_exit_during_grace() {
        let script = r#"sleep 5 >/dev/null & p=$!
trap 'kill "$p" 2>/dev/null; exit 1' TERM
printf ready
wait "$p""#;
        let mut child =
            Command::new("sh").args(["-c", script]).stdout(Stdio::piped()).spawn().unwrap();
        wait_ready(&mut child);
        let done = wait_with(&mut child, Duration::from_millis(80), Duration::from_secs(2));
        assert!(matches!(done, Ok(false)), "got {done:?}");
    }

    #[cfg(unix)]
    #[test]
    fn wait_with_escalates_to_sigkill_after_grace() {
        let script = r#"trap '' TERM; printf ready; exec sleep 10"#;
        let mut child =
            Command::new("sh").args(["-c", script]).stdout(Stdio::piped()).spawn().unwrap();
        wait_ready(&mut child);
        let start = Instant::now();
        let done = wait_with(&mut child, Duration::from_millis(80), Duration::from_millis(200));
        let elapsed = start.elapsed();
        assert!(
            matches!(done, Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut),
            "got {done:?}"
        );
        assert!(elapsed >= Duration::from_millis(280), "elapsed {elapsed:?}");
        assert!(elapsed < Duration::from_secs(5), "elapsed {elapsed:?}");
    }

    #[cfg(unix)]
    #[test]
    fn wait_with_times_out_when_killed_by_sigterm() {
        let mut child = Command::new("sleep").arg("10").spawn().unwrap();
        let done = wait_with(&mut child, Duration::from_millis(80), Duration::from_secs(2));
        assert!(
            matches!(done, Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut),
            "got {done:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn gh_version_failure_is_not_cached() {
        let dir = std::env::temp_dir().join(format!(
            "atalaya-ver-retry-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        struct RemoveDir(PathBuf);
        impl Drop for RemoveDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _guard = RemoveDir(dir.clone());
        let file = dir.join("gh");
        let script = r#"[ -f "$0.once" ] && { echo 'gh version 2.108.0'; exit 0; }
touch "$0.once"
echo 'wrapper error' >&2
exit 1"#;
        let write = r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod 755 "$1""#;
        let wrote = Command::new("sh").args(["-c", write, "sh"]).arg(&file).arg(script).status();
        assert!(wrote.unwrap().success());
        let gh = Gh::at(file);
        assert!(gh.version().is_err(), "expected failed probe to return Err");
        assert_eq!(gh.version(), Ok(Some((2, 108))));
    }

    #[test]
    fn read_error_caps_memory_and_decodes_lossily() {
        assert_eq!(read_error(&b"bad \xff err\n"[..]), "bad \u{FFFD} err\n");
        let big = vec![b'a'; MAX_ERROR * 3];
        let mut rest = &big[..];
        let got = read_error(&mut rest);
        assert_eq!(got.len(), MAX_ERROR);
        assert!(rest.is_empty(), "stderr should be drained to EOF");
    }
}
