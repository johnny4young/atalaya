use crate::{nodes, text, text::picture_host};
use serde_json::{Value, json};
use std::{
    fmt,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};

const AGAIN: Duration = Duration::from_secs(1);
const PATIENCE: Duration = Duration::from_secs(90);
/// Covers `gh`'s 2-minute `refreshExchangeTimeout` plus a persist margin.
const GRACE: Duration = Duration::from_secs(130);
/// How long what `gh` left running may still hold its errors open.
const LINGER: Duration = Duration::from_secs(1);
/// What `gh` says when asked to end during a token refresh, which is not why it failed.
const ENDING: &str = "! Ignoring interrupts";
const HOPS: usize = 4;
/// Said each time, because `GH_HOST` may point `gh` to another server.
const HOST: &str = "--hostname=github.com";
const LARGEST_PICTURE: u64 = 20 * 1024 * 1024;
/// The first `gh` whose login can skip the question about SSH keys, which a window cannot answer.
pub const NEEDED: (u32, u32) = (2, 48);
const SAML: &str = "Resource protected by organization SAML enforcement";

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Fault {
    NoGh,
    /// The one there is older than `NEEDED`, and what was asked of it did not work.
    Outdated(PathBuf),
    LoggedOut,
    Offline,
    /// GitHub asked to slow down.
    Limited,
    /// An organization requires SAML SSO authorization.
    Sso,
    /// `gh` now has the session of this other account.
    Switched(String),
    /// It was deleted, or the user can no longer see it.
    Gone,
    Other(String),
}

impl Fault {
    /// How far past one repo it goes: zero stays there, and of two the higher one is told.
    pub fn reach(&self) -> u8 {
        match self {
            Fault::Gone | Fault::Sso | Fault::Other(_) => 0,
            Fault::Offline => 1,
            Fault::Limited => 2,
            Fault::NoGh | Fault::Outdated(_) | Fault::LoggedOut | Fault::Switched(_) => 3,
        }
    }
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
            Fault::Sso => f.write_str("organization SAML SSO authorization required"),
            Fault::Switched(account) => write!(f, "the session is of {account}"),
            Fault::Gone => f.write_str("not found"),
            Fault::Other(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for Fault {}

/// Reads an answer until it has what it looks for.
pub type Seek = fn(&mut dyn BufRead) -> Option<String>;

/// Where answers come from, so the rules can be tested without a network.
pub trait Source: Send + Sync {
    /// The `data` of a query. What GitHub could not find comes as null, and in place of a part it
    /// could not answer comes the reason. `part` tells them apart.
    fn graphql(&self, query: &str) -> Result<Value, Fault>;
    fn rest(&self, path: &str) -> Result<String, Fault>;
    /// What `seek` finds in an answer too long to hold. The rest of it is not read.
    fn rest_until(&self, path: &str, seek: Seek) -> Result<Option<String>, Fault> {
        Ok(seek(&mut self.rest(path)?.as_bytes()))
    }
    fn picture(&self, url: &str) -> Result<Vec<u8>, Fault>;
}

#[derive(Debug)]
pub struct Gh {
    program: PathBuf,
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
        Self { program }
    }

    fn check_age(&self) -> Result<(), Fault> {
        let said = self.run(&["--version"], None, whole);
        let version = said.ok().and_then(|(_, out, _)| version(&String::from_utf8_lossy(&out)));
        let old = version.is_some_and(|version| version < NEEDED);
        if old { Err(Fault::Outdated(self.program.clone())) } else { Ok(()) }
    }

    /// An old `gh` fails without saying that its age is why. Only asked then, so what works
    /// costs nothing more.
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
    fn ask<T: Send>(
        &self,
        args: &[&str],
        input: Option<&str>,
        read: impl Fn(ChildStdout) -> std::io::Result<(T, bool)> + Copy + Send,
    ) -> Result<(bool, T, String), Fault> {
        let answer = self.run(args, input, read)?;
        if answer.0
            || !["HTTP 500", "HTTP 502", "HTTP 503", "HTTP 504"]
                .iter()
                .any(|e| answer.2.contains(e))
        {
            return Ok(answer);
        }
        std::thread::sleep(AGAIN);
        self.run(args, input, read)
    }

    /// `read` also says whether it has enough, and then `gh` does not go on.
    fn run<T: Send>(
        &self,
        args: &[&str],
        input: Option<&str>,
        read: impl FnOnce(ChildStdout) -> std::io::Result<(T, bool)> + Send,
    ) -> Result<(bool, T, String), Fault> {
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
        let (out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let enough = &AtomicBool::new(false);
        std::thread::scope(|threads| {
            let out = threads.spawn(move || {
                let (out, stop) = read(out)?;
                enough.store(stop, Relaxed);
                Ok(out)
            });
            let err = threads.spawn(move || {
                let mut all = String::new();
                err.read_to_string(&mut all).ok();
                all
            });
            let done = wait(&mut child, enough).map_err(broken)?;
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

fn whole(mut out: ChildStdout) -> std::io::Result<(Vec<u8>, bool)> {
    let mut all = vec![];
    out.read_to_end(&mut all).map(|_| (all, false))
}

fn wait(child: &mut Child, enough: &AtomicBool) -> std::io::Result<bool> {
    wait_with(child, enough, PATIENCE, GRACE)
}

fn wait_with(
    child: &mut Child,
    enough: &AtomicBool,
    patience: Duration,
    grace: Duration,
) -> std::io::Result<bool> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        // Its answer is already flowing, so no token refresh is left to interrupt.
        if enough.load(Relaxed) {
            child.kill()?;
            child.wait()?;
            return Ok(false);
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

pub(crate) fn is_sso(said: &str) -> bool {
    let low = said.to_lowercase();
    ["saml enforcement", "resource protected by organization saml", "x-github-sso"]
        .iter()
        .any(|w| low.contains(w))
}

/// GitHub ran out of time or of what one question may cost, so fewer repos in it could do.
pub(crate) fn is_heavy(fault: &Fault) -> bool {
    let Fault::Other(said) = fault else { return false };
    let low = said.to_lowercase();
    ["resource limits", "http 502", "http 504", "while executing your query"]
        .iter()
        .any(|w| low.contains(w))
}

fn is_saml_error(error: &Value) -> bool {
    error.pointer("/extensions/saml_failure") == Some(&Value::Bool(true))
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
    } else if is_sso(said) {
        Fault::Sso
    } else if has(&["error connecting", "dial tcp", "no such host", "network is", "connection re"])
        || has(&["timeout", "timed out"]) && !gave_up
    {
        Fault::Offline
    } else if has(&["http 404"]) {
        Fault::Gone
    } else {
        Fault::Other(reason(said).unwrap_or("gh failed").to_string())
    }
}

/// The first line that says why.
fn reason(said: &str) -> Option<&str> {
    said.trim().lines().find(|line| !line.starts_with(ENDING))
}

/// Client used for GitHub pictures: HTTPS-only, manual redirects, bounded total time.
fn picture_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(40)))
        .user_agent("atalaya")
        .build()
        .into()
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
        let (_, out, err) =
            self.ask(&["api", "graphql", HOST, "--input", "-"], Some(&body), whole)?;
        let mut answer: Value = serde_json::from_slice(&out).unwrap_or_default();
        // A repo that is gone fails the command but still brings the others.
        let mut data = match answer.get_mut("data").map(Value::take) {
            Some(data) if data.is_object() => data,
            _ if nodes(&answer, "/errors").any(is_saml_error) => return Err(Fault::Sso),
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
            // GitHub may mark it without saying it, and `part` and `fault` go by the words.
            let why = if is_saml_error(error) { SAML } else { text(error, "/message") };
            match error.pointer("/path/0").and_then(Value::as_str) {
                Some(part) => data[part] = why.into(),
                None => return Err(fault(why)),
            }
        }
        Ok(data)
    }

    fn rest(&self, path: &str) -> Result<String, Fault> {
        let (done, out, err) = self.ask(&["api", HOST, "--", path], None, whole)?;
        let out = String::from_utf8_lossy(&out).into_owned();
        if done { Ok(out) } else { Err(fault(&err)) }
    }

    fn rest_until(&self, path: &str, seek: Seek) -> Result<Option<String>, Fault> {
        let read = |out| {
            let found = seek(&mut BufReader::new(out));
            let enough = found.is_some();
            Ok((found, enough))
        };
        // Without it a newer `gh` refuses an answer with colours, and an older one does not know it.
        let colours = "--allow-escape-sequences";
        let mut answer = self.ask(&["api", HOST, colours, "--", path], None, read)?;
        if answer.2.contains("unknown flag") {
            answer = self.ask(&["api", HOST, "--", path], None, read)?;
        }
        match answer {
            (false, None, err) => Err(fault(&err)),
            (_, found, _) => Ok(found),
        }
    }

    fn picture(&self, url: &str) -> Result<Vec<u8>, Fault> {
        let agent = picture_agent();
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
        first(Gh::all(), |gh| gh.check_age())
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

/// Whether `gh` has a session. It asks nothing to GitHub, nor lets `gh` renew the token.
pub fn access(gh: &Gh) -> Result<(), Fault> {
    let broken = |e: std::io::Error| Fault::Other(format!("gh: {e}"));
    let (mut done, mut err) =
        check(gh, &["auth", "token", HOST, "--no-refresh"]).map_err(broken)?;
    // A `gh` too old to know the flag does not renew tokens either.
    if !done && err.contains("unknown flag") {
        (done, err) = check(gh, &["auth", "token", HOST]).map_err(broken)?;
    }
    if done {
        return Ok(());
    }
    Err(gh.blame(match fault(&err) {
        Fault::LoggedOut => Fault::LoggedOut,
        // Said as it is: the card to connect only shows this kind.
        _ => reason(&err).map_or(Fault::LoggedOut, |line| Fault::Other(line.to_string())),
    }))
}

/// Whether the command worked and, if not, what it said.
fn check(gh: &Gh, args: &[&str]) -> std::io::Result<(bool, String)> {
    let mut command = gh.command(args);
    // The token goes nowhere: only whether there is one matters.
    let mut child = command.stdout(Stdio::null()).spawn()?;
    let said = drain(child.stderr.take().unwrap());
    if wait(&mut child, &AtomicBool::new(false))? {
        return Ok((true, String::new()));
    }
    let until = Instant::now() + LINGER;
    let mut all = vec![];
    while let Ok(part) = said.recv_timeout(until.saturating_duration_since(Instant::now())) {
        all.extend(part);
    }
    Ok((false, String::from_utf8_lossy(&all).into_owned()))
}

/// Reads a pipe aside, in parts: what `gh` left running may never close it.
fn drain(mut pipe: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut part = [0; 4096];
        while let Ok(read @ 1..) = pipe.read(&mut part) {
            if send.send(part[..read].to_vec()).is_err() {
                break;
            }
        }
    });
    receive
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
    let had = gh.run(&["config", "get", "git_protocol", "--host", "github.com"], None, whole);
    let ssh = had.is_ok_and(|(done, out, _)| done && out.trim_ascii() == b"ssh");
    let protocol = if ssh { "ssh" } else { "https" };
    let args = ["auth", "login", HOST, "--git-protocol", protocol, "--web", "--skip-ssh-key"];
    let mut command = gh.command(&args);
    let mut child = command.stdout(Stdio::null()).spawn().map_err(broken)?;
    let mut said = String::new();
    // By bytes: a line that is not UTF-8 must not end the reading.
    for line in BufReader::new(child.stderr.take().unwrap()).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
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
        let ending = "! Ignoring interrupts until a token refresh finishes.\nunexpected EOF";
        assert_eq!(fault(ending), Fault::Other("unexpected EOF".into()));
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
        for saml in [
            "gh: Resource protected by organization SAML enforcement. You must grant your OAuth token access to this organization. (HTTP 403)",
            "gh: HTTP 403: X-GitHub-SSO: required; url=https://github.com/orgs/acme/sso",
            "gh: Resource protected by organization SAML enforcement (timeout)",
        ] {
            assert_eq!(fault(saml), Fault::Sso, "{saml}");
        }
        assert_eq!(Fault::Sso.reach(), 0, "it stays with its repo");
        assert_eq!(
            fault(
                "gh: Bad credentials; Resource protected by organization SAML enforcement (HTTP 401)"
            ),
            Fault::LoggedOut
        );
        assert_eq!(
            fault("gh: API rate limit exceeded; saml enforcement (HTTP 403)"),
            Fault::Limited
        );
        for other in [
            "gh: Resource not accessible by integration (HTTP 403)",
            "gh: associated processor missing lesson (HTTP 403)",
            "needs SAML",
        ] {
            assert_eq!(fault(other), Fault::Other(other.into()), "{other}");
        }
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

    #[test]
    fn picture_agent_redacts_query_secrets_on_uri_errors() {
        let agent = picture_agent();
        let user = "octocat-user";
        let cred = "placeholder-cred-0001";
        let marker = "signed-query-value-0001";
        for bad in [
            format!("http://private-user-images.githubusercontent.com/pic.png?jwt={marker}"),
            format!(
                "http://{user}:{cred}@private-user-images.githubusercontent.com/pic.png?jwt={marker}"
            ),
            format!("private-user-images.githubusercontent.com/pic.png?jwt={marker}"),
        ] {
            let err = agent.get(&bad).call().expect_err("invalid picture URI must fail");
            match lost(err) {
                Fault::Other(msg) => {
                    for sensitive in [user, cred, marker, "pic.png"] {
                        assert!(!msg.contains(sensitive), "URI error leaked {sensitive}: {msg}");
                    }
                }
                other => panic!("expected Fault::Other for {bad}, got {other:?}"),
            }
        }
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
        let done = wait_with(
            &mut child,
            &AtomicBool::new(false),
            Duration::from_millis(80),
            Duration::from_secs(2),
        );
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
        let done = wait_with(
            &mut child,
            &AtomicBool::new(false),
            Duration::from_millis(80),
            Duration::from_secs(2),
        );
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
        let done = wait_with(
            &mut child,
            &AtomicBool::new(false),
            Duration::from_millis(80),
            Duration::from_millis(200),
        );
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
        let done = wait_with(
            &mut child,
            &AtomicBool::new(false),
            Duration::from_millis(80),
            Duration::from_secs(2),
        );
        assert!(
            matches!(done, Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut),
            "got {done:?}"
        );
    }
}
