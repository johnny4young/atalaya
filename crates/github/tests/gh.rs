//! A made-up `gh`, to check how the real one is called and understood.
#![cfg(unix)]
use atalaya_core::{Ci, Item, Kind, iso};
use atalaya_github::{Fault, Gh, Source, access, fetch, first, log_in};
use std::{
    io::BufRead,
    path::PathBuf,
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

fn at(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("atalaya-{}-{name}/gh", std::process::id()))
}

fn gh(name: &str, script: &str) -> Gh {
    let file = at(name);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    // Another program writes it: a file open here would also be open in what the other tests
    // start meanwhile, and Linux does not run a file that someone can still write.
    let write = r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod 755 "$1""#;
    let mut writer = Command::new("sh");
    writer.args(["-c", write, "sh"]).arg(&file).arg(script);
    assert!(writer.status().unwrap().success());
    Gh::at(file)
}

#[test]
fn a_query_goes_in_by_its_input_and_a_missing_repo_does_not_spoil_it() {
    let gh = gh(
        "query",
        r#"[ "$*" = "api graphql --hostname=github.com --input -" ] || exit 9
grep -q '"query":"{a}"' || exit 8
echo '{"data":{"a":1,"b":null},"errors":[{"type":"NOT_FOUND"}]}'; echo 'gh: not found' >&2; exit 1"#,
    );
    assert_eq!(gh.graphql("{a}").unwrap()["a"], 1);
}

#[test]
fn a_part_github_could_not_answer_brings_the_reason() {
    let gh = gh(
        "part",
        r#"cat > /dev/null; echo '{"data":{"gone":null,"kept_out":null,"hidden":{"alerts":null},"cut":{"release":null}},"errors":[
{"type":"NOT_FOUND","path":["gone"],"message":"no such repo"},
{"type":"FORBIDDEN","path":["kept_out"],"message":"needs SAML"},
{"type":"FORBIDDEN","path":["hidden","alerts"],"message":"not yours"},
{"path":["cut","release"],"message":"Something went wrong"}]}'; exit 1"#,
    );
    let expected = serde_json::json!({"gone": null, "kept_out": "needs SAML", "hidden": {"alerts": null}, "cut": "Something went wrong"});
    assert_eq!(gh.graphql("{a}").unwrap(), expected);
}

#[test]
fn a_lost_session_is_told_apart() {
    let gh = gh(
        "session",
        "[ \"$1 $2\" = 'api --hostname=github.com' ] || exit 9; echo 'gh: Bad credentials (HTTP 401)' >&2; exit 1",
    );
    assert_eq!(gh.rest("user"), Err(Fault::LoggedOut));
}

#[test]
fn a_stumble_of_github_is_asked_again() {
    let gh = gh(
        "stumble",
        r#"cat > /dev/null; [ -f "$0.once" ] && { echo '{"data":{"a":1}}'; exit 0; }
touch "$0.once"; echo 'gh: HTTP 502' >&2; exit 1"#,
    );
    assert_eq!(gh.graphql("{a}").unwrap()["a"], 1);
}

#[test]
fn logging_in_shows_the_code_and_waits() {
    let gh = gh(
        "login",
        r#"[ "$1" = config ] && { echo ssh; exit 0; }
[ "$1 $2" = "auth login" ] || exit 9
case "$*" in *"--git-protocol ssh"*) ;; *) exit 8;; esac
echo '! First copy your one-time code: 1A2B-C3D4' >&2
echo 'Open this URL to continue in your web browser: https://github.com/login/device' >&2"#,
    );
    let said = Mutex::new(vec![]);
    log_in(&gh, |code| said.lock().unwrap().push(code)).unwrap();
    assert_eq!(*said.lock().unwrap(), ["1A2B-C3D4"]);
}

#[test]
fn an_old_gh_with_a_session_works_and_is_not_asked_its_version() {
    let gh = gh(
        "old-session",
        r#"[ "$1" = --version ] && { touch "$0.asked"; echo 'gh version 2.17.0'; exit 0; }
[ "$*" = "auth token --hostname=github.com" ]"#,
    );
    assert_eq!(access(&gh), Ok(()));
    assert!(!at("old-session").with_extension("asked").exists());
}

#[test]
fn without_a_session_only_a_gh_known_to_be_old_has_to_be_updated() {
    for (version, old) in [
        ("2.4.0+dfsg1 (2022-03-23 Ubuntu 2.4.0+dfsg1-2)", true),
        ("2.47.0 (2024-04-03)", true),
        ("2.48.0 (2024-04-17)", false),
        ("DEV", false),
    ] {
        let script = format!("[ \"$1\" = --version ] && echo 'gh version {version}' || exit 1");
        let name = format!("version-{version}").replace(['/', ' '], "-");
        let gh = gh(&name, &script);
        let expected = if old { Fault::Outdated(at(&name)) } else { Fault::LoggedOut };
        assert_eq!(access(&gh), Err(expected), "{version}");
    }
}

#[test]
fn a_login_an_old_gh_does_not_know_asks_for_an_update() {
    let script = |version| {
        format!(
            "[ \"$1\" = --version ] && {{ echo 'gh version {version}'; exit 0; }}
echo 'unknown flag: --skip-ssh-key' >&2; exit 1"
        )
    };
    let login = |name, version| log_in(&gh(name, &script(version)), |_| {});
    assert_eq!(login("login-old", "2.47.0"), Err(Fault::Outdated(at("login-old"))));
    let other = Fault::Other("unknown flag: --skip-ssh-key".into());
    assert_eq!(login("login-dev", "DEV"), Err(other));
}

#[test]
fn an_old_gh_gives_way_to_a_newer_one_in_another_folder() {
    let make = |name: &str, version: &str, does: &str| {
        let version =
            format!("[ \"$1\" = --version ] && {{ echo 'gh version {version}'; exit 0; }}");
        gh(name, &format!("{version}\n{does}"))
    };
    let old = || make("way-old", "2.4.0", "exit 1");
    let older = || make("way-older", "2.3.0", "exit 1");
    let new = || make("way-new", "2.80.0", "exit 0");
    let working = || make("way-working", "2.17.0", "exit 0");
    let empty = || make("way-empty", "2.60.0", "exit 1");
    let used = |all: Vec<Gh>| {
        let is = |gh: &Gh, other: &str| format!("{gh:?}").contains(&format!("-{other}/"));
        first(all.into_iter(), |gh| access(&gh).map(|_| gh))
            .map(|gh| ["way-new", "way-working"].into_iter().find(|name| is(&gh, name)).unwrap())
    };
    assert_eq!(used(vec![old(), new()]), Ok("way-new"));
    assert_eq!(used(vec![working(), new()]), Ok("way-working"), "an old one that works stays");
    assert_eq!(used(vec![empty(), new()]), Err(Fault::LoggedOut), "nobody changes of account");
    assert_eq!(used(vec![old(), empty()]), Err(Fault::LoggedOut), "the newer one can log in");
    assert_eq!(used(vec![old(), older()]), Err(Fault::Outdated(at("way-old"))));
    assert_eq!(used(vec![]), Err(Fault::NoGh));
    assert_eq!(first([old(), new()].into_iter(), |gh| log_in(&gh, |_| {})), Ok(()));
}

fn read_until_error(reader: &mut dyn BufRead) -> Option<String> {
    let mut buf = String::new();
    loop {
        let start = buf.len();
        if reader.read_line(&mut buf).ok()? == 0 {
            return None;
        }
        if buf[start..].contains("##[error]") {
            return Some(buf);
        }
    }
}

struct KillOnDrop(PathBuf);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Ok(pid) = std::fs::read_to_string(&self.0) {
            let pid = pid.trim();
            if !pid.is_empty() {
                let _ = Command::new("kill").arg(pid).status();
            }
        }
    }
}

#[test]
fn an_early_error_kills_gh_without_waiting_for_grandchild_stderr() {
    let pid_file = at("stream-early").with_extension("pid");
    let _ = std::fs::remove_file(&pid_file);
    let _cleanup = KillOnDrop(pid_file.clone());
    let gh = gh(
        "stream-early",
        "sleep 30 >/dev/null &\necho $! > \"$0.pid\"\nprintf 'a\\n##[error]boom\\n'\nwait",
    );
    let start = Instant::now();
    let got = gh.rest_stream("repos/me/app/actions/jobs/1/logs", 1024 * 1024, &read_until_error);
    assert_eq!(got, Ok(Some("a\n##[error]boom\n".into())));
    assert!(start.elapsed() < Duration::from_secs(5), "took {:?}", start.elapsed());
}

#[test]
fn an_oversized_log_without_error_stops_at_the_limit() {
    let past_file = at("stream-limit").with_extension("past");
    let _ = std::fs::remove_file(&past_file);
    let gh = gh(
        "stream-limit",
        r#"awk 'BEGIN { s = sprintf("%01023d", 0); for (i = 0; i < 6144; i++) print s }' && touch "$0.past" && exec sleep 30"#,
    );
    let start = Instant::now();
    let got =
        gh.rest_stream("repos/me/app/actions/jobs/1/logs", 4 * 1024 * 1024, &read_until_error);
    assert_eq!(got, Ok(None));
    assert!(!past_file.exists(), "stream read past the limit");
    assert!(start.elapsed() < Duration::from_secs(5), "took {:?}", start.elapsed());
}

#[test]
fn a_zero_limit_or_exact_limit_failure_propagates_fault_and_retries() {
    let missing = gh("stream-limit-zero-404", "echo 'gh: Not Found (HTTP 404)' >&2\nexit 1");
    assert_eq!(missing.rest_stream("missing", 0, &|_| None), Err(Fault::Gone));

    let exact_404 =
        gh("stream-limit-exact-404", "printf '1234'\necho 'gh: Not Found (HTTP 404)' >&2\nexit 1");
    let got = exact_404.rest_stream("exact", 4, &|r| {
        let mut buf = vec![];
        let _ = std::io::Read::read_to_end(r, &mut buf);
        None
    });
    assert_eq!(got, Err(Fault::Gone));

    let once = at("stream-limit-exact-502").with_extension("once");
    let _ = std::fs::remove_file(&once);
    let exact_502 = gh(
        "stream-limit-exact-502",
        r#"[ -f "$0.once" ] && { printf '1234'; exit 0; }
touch "$0.once"
printf '1234'
echo 'gh: HTTP 502' >&2
exit 1"#,
    );
    let got = exact_502.rest_stream("retry-exact", 4, &|r| {
        let mut buf = vec![];
        let _ = std::io::Read::read_to_end(r, &mut buf);
        None
    });
    assert_eq!(got, Ok(None));
    assert!(once.exists(), "expected 502 retry at exact limit");
}

#[test]
fn a_stream_passes_allow_escape_sequences_and_falls_back_on_old_gh() {
    let modern = gh(
        "stream-esc-new",
        r#"case "$*" in *"--allow-escape-sequences"*) ;; *) exit 9 ;; esac
printf '\033[31m##[error]red\033[0m\n'"#,
    );
    let got =
        modern.rest_stream("repos/me/app/actions/jobs/1/logs", 1024 * 1024, &read_until_error);
    assert_eq!(got, Ok(Some("\u{1b}[31m##[error]red\u{1b}[0m\n".into())));

    let old = gh(
        "stream-esc-old",
        r#"case "$*" in
*"--allow-escape-sequences"*) echo 'unknown flag: --allow-escape-sequences' >&2; exit 1 ;;
esac
printf '\033[31m##[error]old\033[0m\n'"#,
    );
    let got = old.rest_stream("repos/me/app/actions/jobs/1/logs", 1024 * 1024, &read_until_error);
    assert_eq!(got, Ok(Some("\u{1b}[31m##[error]old\u{1b}[0m\n".into())));
}

#[test]
fn a_retried_stream_does_not_keep_the_failed_body() {
    let gh = gh(
        "stream-retry",
        r#"[ -f "$0.once" ] && { printf 'good\n##[error]real\n'; exit 0; }
touch "$0.once"
printf 'stale-502-line\n'
echo 'gh: HTTP 502' >&2
exit 1"#,
    );
    let got = gh
        .rest_stream("repos/me/app/actions/jobs/1/logs", 1024 * 1024, &read_until_error)
        .unwrap()
        .unwrap();
    assert!(got.contains("##[error]real"), "{got}");
    assert!(!got.contains("stale-502-line"), "{got}");
}

#[test]
fn a_failed_stream_returns_its_fault() {
    let gh = gh(
        "stream-404",
        r#"printf '{"message":"Not Found"}\n'
echo 'gh: Not Found (HTTP 404)' >&2
exit 1"#,
    );
    let got = gh.rest_stream("repos/me/app/actions/jobs/1/logs", 1024 * 1024, &read_until_error);
    assert_eq!(got, Err(Fault::Gone));
}

#[test]
fn a_noisy_stderr_keeps_its_tail_and_caps_memory() {
    let tail_404 = gh(
        "stderr-tail-404",
        r#"awk 'BEGIN { s = sprintf("%01023d", 0); for (i = 0; i < 140; i++) print s }' >&2
echo 'gh: Not Found (HTTP 404)' >&2
exit 1"#,
    );
    assert_eq!(tail_404.rest("user"), Err(Fault::Gone));

    let single_line = gh(
        "stderr-cap-line",
        r#"awk 'BEGIN { s = sprintf("%01024d", 0); for (i = 0; i < 140; i++) printf "%s", s }' >&2
exit 1"#,
    );
    match single_line.rest("user") {
        Err(Fault::Other(msg)) => assert_eq!(msg.len(), 64 * 1024),
        other => panic!("expected capped Fault::Other, got {other:?}"),
    }
}

#[test]
fn a_pr_fetch_streams_failing_job_logs_and_kills_early() {
    let now = 1_797_979_578;
    let gh = gh(
        "fetch-stream",
        &format!(
            r#"case "$*" in
*"api graphql"*)
  cat > /dev/null
  printf '%s\n' '{{"data":{{"repository":{{"it":{{"author":{{"login":"me"}},"body":"Text","bodyHTML":"","updatedAt":"{}","additions":1,"deletions":0,"comments":{{"nodes":[]}},"reviews":{{"nodes":[]}},"reviewThreads":{{"nodes":[]}},"statusCheckRollup":{{"contexts":{{"nodes":[{{"name":"test","conclusion":"FAILURE","databaseId":7,"annotations":{{"nodes":[]}}}}]}}}}}}}}}}}}'
  ;;
*"/pulls/1/files"*)
  printf '[]\n'
  ;;
*"/actions/jobs/7/logs"*)
  printf '\033[31m##[error]boom\033[0m\nt1\nt2\n'
  exec sleep 30
  ;;
*) exit 9 ;;
esac"#,
            iso(now)
        ),
    );
    let item = Item {
        kind: Kind::Pr,
        id: "1".into(),
        title: "PR 1".into(),
        by: Some("me".into()),
        opened: now - 100,
        touched: now,
        updated: now,
        closed: None,
        merged: false,
        ci: Some(Ci::Failure),
        conflict: false,
        labels: vec![],
        size: 1,
        files: vec![],
        images: 0,
        unchecked: 0,
    };
    let start = Instant::now();
    let (detail, _) = fetch(&gh, "me", "app", &item, now + 10).unwrap();
    assert_eq!(detail.failures[0].notes, ["##[error]boom\nt1\nt2"]);
    assert!(start.elapsed() < Duration::from_secs(5), "took {:?}", start.elapsed());
}
