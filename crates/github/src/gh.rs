use crate::{nodes, text, text::picture_host};
use serde_json::{Value, json};
use std::{
    fmt,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const AGAIN: Duration = Duration::from_secs(1);
/// How GitHub stumbles.
const STUMBLES: [&str; 4] = ["HTTP 500", "HTTP 502", "HTTP 503", "HTTP 504"];
const PATIENCE: Duration = Duration::from_secs(90);
const HOPS: usize = 4;
/// Said each time, because `GH_HOST` may point `gh` to another server.
const HOST: &str = "--hostname=github.com";
const LARGEST_PICTURE: u64 = 20 * 1024 * 1024;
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
    /// GitHub gave up on a query, and a smaller one may get through.
    GaveUp(String),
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
            Fault::GaveUp(text) | Fault::Other(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for Fault {}

/// Where answers come from, so the rules can be tested without a network.
pub trait Source: Send + Sync {
    /// The `data` of a query. What GitHub could not find comes as null, and in place of a part it
    /// could not answer comes the reason. `part` tells them apart.
    fn graphql(&self, query: &str) -> Result<Value, Fault>;
    /// `graphql` for a question that is split, so what GitHub gave up on is not asked again.
    fn graphql_once(&self, query: &str) -> Result<Value, Fault> {
        self.graphql(query)
    }
    fn rest(&self, path: &str) -> Result<String, Fault>;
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
        let said = self.run(&["--version"], None);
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
    fn ask(
        &self,
        args: &[&str],
        input: Option<&str>,
        again: &[&str],
    ) -> Result<(bool, Vec<u8>, String), Fault> {
        let answer = self.run(args, input)?;
        if answer.0 || !again.iter().any(|e| answer.2.contains(e)) {
            return Ok(answer);
        }
        std::thread::sleep(AGAIN);
        self.run(args, input)
    }

    fn run(&self, args: &[&str], input: Option<&str>) -> Result<(bool, Vec<u8>, String), Fault> {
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
            let done = wait(&mut child).map_err(broken)?;
            let out = out.join().unwrap().map_err(broken)?;
            Ok((done, out, err.join().unwrap()))
        })
    }
}

fn wait(child: &mut Child) -> std::io::Result<bool> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if start.elapsed() > PATIENCE {
            child.kill()?;
            child.wait()?;
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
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
    if has(&["http 401", "bad credentials", "gh auth login", "not logged"]) {
        Fault::LoggedOut
    } else if has(&["rate limit", "http 429", "abuse detection"]) {
        Fault::Limited
    } else if unreached(said) || has(&["timeout", "timed out"]) {
        Fault::Offline
    } else if has(&["http 404"]) {
        Fault::Gone
    } else {
        Fault::Other(line(said))
    }
}

/// The network did not get to GitHub.
fn unreached(said: &str) -> bool {
    let low = said.to_lowercase();
    ["error connecting", "dial tcp", "no such host", "network is", "connection re"]
        .iter()
        .any(|w| low.contains(w))
}

/// GitHub gave up on a question, and a smaller one may get through.
fn gave_up(said: &str) -> bool {
    let low = said.to_lowercase();
    [
        "http 500",
        "http 502",
        "http 504",
        "something went wrong while executing",
        "respond to your request in time",
        "resource limits for this query",
    ]
    .iter()
    .any(|w| low.contains(w))
}

/// One line, as logs and tooltips take it.
fn line(said: &str) -> String {
    said.trim().lines().next().unwrap_or("gh failed").to_string()
}

/// What was said in words. JSON and web pages may speak of anything.
fn plain(said: &str) -> Option<&str> {
    let said = said.trim_start();
    Some(said).filter(|said| !said.is_empty() && !said.starts_with(['{', '[', '<']))
}

/// Why a query was refused. The words of `gh` and GitHub decide the kind of fault; what is shown
/// is one of GitHub's own messages, or else what `gh` said.
fn refused<'a>(err: &str, out: &str, whys: impl Iterator<Item = &'a str>) -> Fault {
    let whys: Vec<&str> = whys.filter(|why| !why.trim().is_empty()).collect();
    let out = plain(out).unwrap_or_default();
    let said = format!("{err}\n{}\n{out}", whys.join("\n"));
    let why = whys.iter().find(|why| gave_up(why)).or(whys.first()).copied();
    let shown = line(why.or_else(|| plain(err)).or_else(|| plain(out)).unwrap_or("gh failed"));
    match fault(&said) {
        Fault::Offline | Fault::Other(_) if gave_up(&said) && !unreached(&said) => {
            Fault::GaveUp(shown)
        }
        Fault::Other(_) => Fault::Other(shown),
        fault => fault,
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

impl Gh {
    fn query(&self, query: &str, again: &[&str]) -> Result<Value, Fault> {
        let body = json!({ "query": query }).to_string();
        let args = ["api", "graphql", HOST, "--input", "-"];
        let (_, out, err) = self.ask(&args, Some(&body), again)?;
        let mut answer: Value = serde_json::from_slice(&out).unwrap_or_default();
        // A repo that is gone fails the command but still brings the others.
        let mut data = match answer.get_mut("data").map(Value::take) {
            Some(data) if data.is_object() => data,
            _ => {
                let out = String::from_utf8_lossy(&out);
                let whys = nodes(&answer, "/errors").map(|error| text(error, "/message"));
                return Err(refused(&err, &out, whys.chain([text(&answer, "/message")])));
            }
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
                Some(part) => data[part] = line(why).into(),
                // About the whole question, so what `gh` said counts too.
                None => return Err(refused(&err, "", [why].into_iter())),
            }
        }
        Ok(data)
    }
}

impl Source for Gh {
    fn graphql(&self, query: &str) -> Result<Value, Fault> {
        self.query(query, &STUMBLES)
    }

    fn graphql_once(&self, query: &str) -> Result<Value, Fault> {
        // A query GitHub gave up on is better asked smaller than asked again.
        self.query(query, &["HTTP 503"])
    }

    fn rest(&self, path: &str) -> Result<String, Fault> {
        let (done, out, err) = self.ask(&["api", HOST, path], None, &STUMBLES)?;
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

/// Whether `gh` has a session. It asks nothing to GitHub.
pub fn access(gh: &Gh) -> Result<(), Fault> {
    // The token goes nowhere: only whether there is one matters.
    let mut asks = gh.command(&["auth", "token", HOST]);
    let status = asks.stdout(Stdio::null()).stderr(Stdio::null()).status();
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(_) => Err(gh.blame(Fault::LoggedOut)),
        Err(e) => Err(Fault::Other(format!("gh: {e}"))),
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
        assert_eq!(fault("error connecting to api.github.com"), Fault::Offline);
        assert_eq!(fault("gh: API rate limit exceeded (HTTP 403)"), Fault::Limited);
        assert_eq!(fault("gh: Not Found (HTTP 404)"), Fault::Gone);
        assert_eq!(fault("gh: HTTP 502"), Fault::Other("gh: HTTP 502".into()));
    }

    #[test]
    fn a_query_github_gave_up_on_is_not_a_lost_connection() {
        for said in [
            "gh: HTTP 504: 504 Gateway Timeout",
            "gh: Something went wrong while executing your query. This may be a timeout.",
        ] {
            assert_eq!(refused(said, "", [].into_iter()), Fault::GaveUp(said.into()));
        }
        for said in [
            "error connecting to api.github.com: HTTP 502",
            "dial tcp: i/o timeout",
            "lookup api.github.com: no such host",
            "connect: network is unreachable",
            "read: connection reset by peer",
            "net/http: TLS handshake timeout",
        ] {
            assert_eq!(refused(said, "", [].into_iter()), Fault::Offline, "{said}");
        }
        assert!(!gave_up("gh: timed out") && !gave_up("gh: broken pipe"));
    }

    #[test]
    fn a_refusal_is_one_line_of_github_and_keeps_its_kind() {
        let json = r#"{"data":null}"#;
        let said = |err, whys: &[&str]| refused(err, json, whys.iter().copied());
        assert_eq!(said("", &["a stumble\nmore"]), Fault::Other("a stumble".into()));
        assert_eq!(said("", &[]), Fault::Other("gh failed".into()));
        // Said by `gh` in its second line, and shown in GitHub's words.
        let err = "gh: Server Error\ngh: HTTP 502";
        assert_eq!(said(err, &["Server Error"]), Fault::GaveUp("Server Error".into()));
        let second = "Something went wrong while executing your query";
        assert_eq!(said("", &["a stumble", second]), Fault::GaveUp(second.into()));
        assert_eq!(said("gh: HTTP 504", &["timeout"]), Fault::GaveUp("timeout".into()));
        assert_eq!(said("gh: HTTP 500", &[]), Fault::GaveUp("gh: HTTP 500".into()));
    }

    #[test]
    fn the_data_of_an_answer_neither_classifies_nor_shows() {
        let out = " \n {\"data\":null,\"x\":\"rate limit, timeout, HTTP 502, bad credentials\"}";
        let whys = ["a stumble"].into_iter();
        assert_eq!(refused("", out, whys), Fault::Other("a stumble".into()));
        for out in [out, "\t[\"timeout\"]", "<html>bad credentials"] {
            assert_eq!(refused("", out, [].into_iter()), Fault::Other("gh failed".into()));
        }
        // What is not JSON still counts.
        let fault = refused("", "  HTTP 502", [].into_iter());
        assert_eq!(fault, Fault::GaveUp("HTTP 502".into()));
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
}
