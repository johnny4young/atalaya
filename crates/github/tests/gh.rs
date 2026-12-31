//! A made-up `gh`, to check how the real one is called and understood.
#![cfg(unix)]
use atalaya_github::{Fault, Gh, Source, access, first, log_in};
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
fn older_gh_versions_work_without_no_refresh() {
    for version in ["2.17.0", "2.48.0", "2.102.0", "DEV"] {
        let name = format!("older-{version}");
        let gh = gh(
            &name,
            &format!(
                r#"[ "$1" = --version ] && {{ echo 'gh version {version}'; exit 0; }}
[ "$*" = "auth token --hostname=github.com" ]"#
            ),
        );
        assert_eq!(access(&gh), Ok(()), "{version}");
    }
}

#[test]
fn gh_with_no_refresh_support_is_called_with_no_refresh() {
    for version in ["2.103.0", "2.108.0"] {
        let name = format!("no-refresh-{version}");
        let gh = gh(
            &name,
            &format!(
                r#"[ "$1" = --version ] && {{ echo 'gh version {version}'; exit 0; }}
[ "$*" = "auth token --hostname=github.com --no-refresh" ] || exit 9
line="0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
chunk="$line$line$line$line"
chunk="$chunk$chunk$chunk$chunk"
i=0
while [ "$i" -lt 200 ]; do
    printf '%s\n' "$chunk"
    printf '%s\n' "$chunk" >&2
    i=$((i + 1))
done
exit 0"#
            ),
        );
        assert_eq!(access(&gh), Ok(()), "{version}");
    }
}

#[test]
fn gh_version_is_cached_across_access_and_blame() {
    let gh = gh(
        "version-cached",
        r#"[ "$1" = --version ] && { echo x >> "$0.count"; echo 'gh version 2.47.0'; exit 0; }
echo 'no oauth token found for github.com' >&2; exit 1"#,
    );
    assert_eq!(access(&gh), Err(Fault::Outdated(at("version-cached"))));
    let count = std::fs::read_to_string(at("version-cached").with_extension("count")).unwrap();
    assert_eq!(count.lines().count(), 1);
}

#[test]
fn access_classifies_stderr_errors() {
    for (name, version, stderr, expected) in [
        ("err-no-oauth", "2.108.0", "no oauth token found for github.com", Fault::LoggedOut),
        (
            "err-expired",
            "2.108.0",
            "the token for github.com has expired; please run 'gh auth login' to re-authenticate",
            Fault::LoggedOut,
        ),
        (
            "err-connect",
            "2.108.0",
            "error connecting to api.github.com",
            Fault::Other("error connecting to api.github.com".into()),
        ),
        (
            "err-outdated",
            "2.47.0",
            "no oauth token found for github.com",
            Fault::Outdated(at("err-outdated")),
        ),
    ] {
        let gh = gh(
            name,
            &format!(
                r#"[ "$1" = --version ] && {{ echo 'gh version {version}'; exit 0; }}
printf '%s\n' "{stderr}" >&2; exit 1"#
            ),
        );
        assert_eq!(access(&gh), Err(expected), "{name}");
    }
}

#[test]
fn access_preserves_non_utf8_stderr_errors() {
    let gh = gh(
        "err-non-utf8",
        r#"[ "$1" = --version ] && { echo 'gh version 2.108.0'; exit 0; }
printf 'bad \377 err\n' >&2; exit 1"#,
    );
    let err = access(&gh);
    assert!(matches!(err, Err(Fault::Other(ref s)) if s.contains("bad")), "got {err:?}");
}

#[test]
fn access_handles_oversized_stderr_without_deadlock() {
    let gh = gh(
        "err-oversized",
        r#"[ "$1" = --version ] && { echo 'gh version 2.108.0'; exit 0; }
printf '%s\n' 'error connecting to api.github.com' >&2
line="0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
chunk="$line$line$line$line"
chunk="$chunk$chunk$chunk$chunk"
i=0
while [ "$i" -lt 200 ]; do
    printf '%s\n' "$chunk" >&2
    i=$((i + 1))
done
exit 1"#,
    );
    assert_eq!(access(&gh), Err(Fault::Other("error connecting to api.github.com".into())));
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
