//! A made-up `gh`, to check how the real one is called and understood.
#![cfg(unix)]
use atalaya_github::{Fault, Gh, Source, access, log_in};
use std::{process::Command, sync::Mutex};

fn gh(name: &str, script: &str) -> Gh {
    let folder = std::env::temp_dir().join(format!("atalaya-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("gh");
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
    let folder = format!("atalaya-{}-old-session", std::process::id());
    assert!(!std::env::temp_dir().join(folder).join("gh.asked").exists());
}

#[test]
fn without_a_session_only_a_gh_known_to_be_old_has_to_be_updated() {
    for (version, expected) in [
        ("2.4.0+dfsg1 (2022-03-23 Ubuntu 2.4.0+dfsg1-2)", Fault::Outdated),
        ("2.47.0 (2024-04-03)", Fault::Outdated),
        ("2.48.0 (2024-04-17)", Fault::LoggedOut),
        ("DEV", Fault::LoggedOut),
    ] {
        let script = format!("[ \"$1\" = --version ] && echo 'gh version {version}' || exit 1");
        let gh = gh(&format!("version-{}", &version[..3]), &script);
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
    assert_eq!(login("login-old", "2.47.0"), Err(Fault::Outdated));
    let other = Fault::Other("unknown flag: --skip-ssh-key".into());
    assert_eq!(login("login-dev", "DEV"), Err(other));
}
