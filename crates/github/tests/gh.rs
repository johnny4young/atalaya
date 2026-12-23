//! A made-up `gh`, to check how the real one is called and understood.
#![cfg(unix)]
use atalaya_github::{Fault, Gh, Source, log_in};
use std::{os::unix::fs::PermissionsExt, sync::Mutex};

fn gh(name: &str, script: &str) -> Gh {
    let folder = std::env::temp_dir().join(format!("atalaya-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("gh");
    std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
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
