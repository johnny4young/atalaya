//! A made-up `gh`, to check how the real one is called and understood.
#![cfg(unix)]
use atalaya_core::{Ci, Item, Kind};
use atalaya_github::{Fault, Gh, Source, access, fetch, first, log_in};
use std::{path::PathBuf, process::Command, sync::Mutex};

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
fn rest_separates_the_path_from_gh_flags() {
    let gh = gh("rest-dash", r#"case "$*" in *' -- --flag-like') echo ok ;; *) exit 9 ;; esac"#);
    assert_eq!(gh.rest("--flag-like"), Ok("ok\n".into()));
    let first = |out: &mut dyn std::io::BufRead| {
        let mut line = String::new();
        out.read_line(&mut line).ok().filter(|read| *read > 0).map(|_| line)
    };
    assert_eq!(gh.rest_until("--flag-like", first), Ok(Some("ok\n".into())));
}

#[test]
fn logging_in_survives_a_stderr_line_that_is_not_text() {
    let gh = gh(
        "login-bytes",
        r#"[ "$1" = config ] && { echo https; exit 0; }
[ "$1 $2" = "auth login" ] || exit 9
printf '\377\376\n' >&2
echo '! First copy your one-time code: 9Z8Y-7X6W' >&2
echo 'gh: Bad credentials (HTTP 401)' >&2
exit 1"#,
    );
    let said = Mutex::new(vec![]);
    let got = log_in(&gh, |code| said.lock().unwrap().push(code));
    assert_eq!(got, Err(Fault::LoggedOut));
    assert_eq!(*said.lock().unwrap(), ["9Z8Y-7X6W"]);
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
[ "$*" = "auth token --hostname=github.com" ] && exit 0
echo 'unknown flag: --no-refresh' >&2; exit 1"#,
    );
    assert_eq!(access(&gh), Ok(()));
    assert!(!at("old-session").with_extension("asked").exists());
}

#[test]
fn a_session_is_checked_without_renewing_and_without_asking_the_version() {
    let gh = gh(
        "new-session",
        r#"[ "$1" = --version ] && { touch "$0.asked"; exit 1; }
[ "$*" = "auth token --hostname=github.com --no-refresh" ]"#,
    );
    assert_eq!(access(&gh), Ok(()));
    assert!(!at("new-session").with_extension("asked").exists());
}

#[test]
fn a_failed_check_says_why_and_never_asks_again_with_renewal() {
    for (name, said, expected) in [
        ("err-no-oauth", "no oauth token found for github.com", Fault::LoggedOut),
        ("err-keyring", "keyring is locked", Fault::Other("keyring is locked".into())),
        (
            "err-connect",
            "error connecting to api.github.com",
            Fault::Other("error connecting to api.github.com".into()),
        ),
        ("err-bytes", r"bad \377 err", Fault::Other("bad \u{FFFD} err".into())),
    ] {
        let script = format!(
            r#"[ "$1" = --version ] && {{ echo 'gh version 2.108.0'; exit 0; }}
[ "$*" = "auth token --hostname=github.com" ] && exit 0
printf '{said}\n' >&2; exit 1"#
        );
        assert_eq!(access(&gh(name, &script)), Err(expected), "{name}");
    }
}

#[test]
fn what_gh_leaves_running_does_not_hold_the_check() {
    let works = gh("left-working", "sleep 12 & exit 0");
    let old = gh(
        "left-old",
        r#"[ "$1" = --version ] && exit 0
[ "$*" = "auth token --hostname=github.com" ] && { sleep 12 & exit 0; }
echo 'unknown flag: --no-refresh' >&2; sleep 12 & exit 1"#,
    );
    let start = std::time::Instant::now();
    assert_eq!(access(&works), Ok(()));
    assert_eq!(access(&old), Ok(()));
    assert!(start.elapsed() < std::time::Duration::from_secs(8), "{:?}", start.elapsed());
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

#[test]
fn saml_sso_errors_are_told_apart_across_graphql_and_rest() {
    let no_data_ext = gh(
        "sso-no-data-ext",
        r#"cat > /dev/null
echo '{"errors":[{"type":"FORBIDDEN","message":"Access denied","extensions":{"saml_failure":true}}]}'; exit 1"#,
    );
    assert_eq!(no_data_ext.graphql("{a}"), Err(Fault::Sso));

    let no_data_msg = gh(
        "sso-no-data-msg",
        r#"cat > /dev/null
echo 'gh: Resource protected by organization SAML enforcement. You must grant your OAuth token access to this organization. (HTTP 403)' >&2; exit 1"#,
    );
    assert_eq!(no_data_msg.graphql("{a}"), Err(Fault::Sso));

    let top_level = gh(
        "sso-top-level",
        r#"cat > /dev/null
echo '{"data":{},"errors":[{"type":"FORBIDDEN","message":"Access denied","extensions":{"saml_failure":true}}]}'; exit 1"#,
    );
    assert_eq!(top_level.graphql("{a}"), Err(Fault::Sso));

    let repo_and_nested = gh(
        "sso-repo-and-nested",
        r#"cat > /dev/null; echo '{"data":{"kept_out":null,"hidden":{"alerts":null}},"errors":[
{"type":"FORBIDDEN","path":["kept_out"],"message":"Access denied","extensions":{"saml_failure":true}},
{"type":"FORBIDDEN","path":["hidden","alerts"],"message":"Access denied","extensions":{"saml_failure":true}}]}'; exit 1"#,
    );
    let answer = repo_and_nested.graphql("{a}").unwrap();
    assert_eq!(
        answer["kept_out"],
        serde_json::json!("Resource protected by organization SAML enforcement")
    );
    assert_eq!(answer["hidden"], serde_json::json!({"alerts": null}));

    let rest = gh(
        "sso-rest",
        r#"echo 'gh: Resource protected by organization SAML enforcement. You must grant your OAuth token access to this organization. (HTTP 403)' >&2; exit 1"#,
    );
    assert_eq!(rest.rest("repos/acme/api"), Err(Fault::Sso));
}

/// What `fetch` says of a PR whose only check failed, when `gh` answers its log with `log`.
fn notes(name: &str, log: &str) -> Vec<String> {
    let pr = r#"{"data":{"repository":{"it":{"updatedAt":"2026-12-22T10:00:00Z","statusCheckRollup":{"contexts":{"nodes":[{"name":"test","conclusion":"FAILURE","databaseId":7}]}}}}}}"#;
    let gh = gh(
        name,
        &format!(
            r#"case "$*" in
*graphql*) cat > /dev/null; echo '{pr}' ;;
*/files*) echo '[]' ;;
*) {log} ;;
esac"#
        ),
    );
    let item = Item {
        kind: Kind::Pr,
        id: "1".into(),
        title: "PR".into(),
        by: None,
        opened: 0,
        touched: 0,
        updated: 0,
        closed: None,
        merged: false,
        draft: false,
        ci: Some(Ci::Failure),
        review: None,
        review_requested: false,
        conflict: false,
        labels: vec![],
        size: 1,
        files: vec![],
        images: 0,
        unchecked: 0,
        base_ref: None,
        head_ref: None,
        stack: None,
    };
    fetch(&gh, "me", "app", &item, 1_797_979_578).unwrap().0.failures.remove(0).notes
}

#[test]
fn a_log_is_let_go_after_its_error() {
    // It would outlast the patience for a `gh` that does not end, and bring nothing.
    let log = r"printf '##[error]boom\none\ntwo\n'; exec sleep 120";
    assert_eq!(notes("log-early", log), ["##[error]boom\none\ntwo"]);
}

#[test]
fn a_coloured_log_is_read_with_a_new_gh_and_an_old_one() {
    let red = r"printf '\033[31m##[error]boom\033[0m\n'";
    let new = format!(
        r#"case "$*" in *--allow-escape-sequences*) {red} ;; *) echo 'the response contains terminal escape sequences' >&2; exit 1 ;; esac"#
    );
    assert_eq!(notes("log-new", &new), ["##[error]boom"]);
    let old = format!(
        r#"case "$*" in *--allow-escape-sequences*) echo 'unknown flag: --allow-escape-sequences' >&2; exit 1 ;; *) {red} ;; esac"#
    );
    assert_eq!(notes("log-old", &old), ["##[error]boom"]);
}
