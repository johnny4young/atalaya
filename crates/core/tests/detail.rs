use atalaya_core::{Clock, Comment, Detail, Item, Lang, Repo, Space, issue_in};
use serde_json::json;

#[test]
fn only_issues_and_prs_open_in_place() {
    let to = |rest: &str| format!("https://github.com/me/app/{rest}");
    assert_eq!(issue_in(&to("pull/9#discussion_r1")), Some(("me", "app", "9")));
    assert_eq!(issue_in(&to("issues/12?x=1")), Some(("me", "app", "12")));
    for other in ["pull/9/files", "issues/new", "blob/main/a.rs"] {
        assert_eq!(issue_in(&to(other)), None, "{other}");
    }
    assert_eq!(issue_in("https://example.com/me/app/pull/9"), None);
}

#[test]
fn a_detail_says_what_was_left_and_what_failed() {
    let detail: Detail = serde_json::from_value(json!({
        "body": "- [x] a\n- [ ] b\n  * [ ] c",
        "failures": [{"name": "audit", "notes": ["│ high │ x │\n│ Package │ yaml │\n│ Package │ yaml │"]}],
    }))
    .unwrap();
    assert_eq!(detail.unchecked(), ["b", "c"]);
    assert_eq!(detail.audited(), ["yaml"]);
}

#[test]
fn a_fix_names_the_whole_package() {
    let pr = |id: &str, title: &str, at: i64| json!({"kind": "pr", "id": id, "title": title, "opened": at, "touched": at, "closed": at, "merged": true});
    let repo = json!({
        "name": "app", "main_failing": false, "release": null, "released_at": null, "ahead": 0,
        "release_pending": false, "last_commit": 1, "ready": [], "alerts_on": true, "alerts": [], "batches": [],
        "items": [pr("1", "fix(deps): bump yaml to 2", 5), pr("2", "Bump yaml-tools", 9), pr("3", "Explain yaml", 9)],
    });
    let space: Space =
        serde_json::from_value(json!({"name": "me", "owner": "me", "repos": [repo]})).unwrap();
    assert_eq!(space.solved("yaml", None), Some((0, 0)));
    assert_eq!(space.solved("yaml", Some((0, 0))), None);
    assert_eq!(space.solved("", None), None);
}

#[test]
fn a_text_stored_without_its_total_of_files_still_opens() {
    let old: Detail = serde_json::from_value(json!({"body": "hi"})).unwrap();
    assert_eq!((old.body.as_str(), old.total_files), ("hi", None));
}

#[test]
fn changed_files_of_formats_en_and_es() {
    assert_eq!(Lang::En.changed_files_of(100, 180), "100 of 180 files");
    assert_eq!(Lang::Es.changed_files_of(100, 180), "100 de 180 archivos");
}

#[test]
fn legacy_comments_deserialize_without_thread_state() {
    let with_path: Comment =
        serde_json::from_value(json!({"author": "rev", "at": 10, "body": "Hi", "path": "a.rs"}))
            .unwrap();
    let plain: Comment =
        serde_json::from_value(json!({"author": "me", "at": 20, "body": "Ok"})).unwrap();
    assert_eq!((with_path.resolved, with_path.outdated), (None, None));
    assert_eq!((plain.resolved, plain.outdated), (None, None));
}

fn clock(lang: Lang) -> Clock {
    Clock::new(1_700_000_200, 1_700_000_000, jiff::tz::TimeZone::UTC, lang)
}

fn copy(detail: &Detail, clock: &Clock) -> String {
    let repo: Repo = serde_json::from_value(json!({
        "name": "app", "main_failing": false, "release": null, "released_at": null, "ahead": 0,
        "release_pending": false, "last_commit": 1, "ready": [], "alerts_on": true, "alerts": [], "batches": [],
        "items": [],
    }))
    .unwrap();
    let item: Item = serde_json::from_value(json!({
        "kind": "pr", "id": "7", "title": "Fix parser", "opened": 1_700_000_000, "touched": 1_700_000_100,
    }))
    .unwrap();
    detail.markdown("me", &repo, &item, clock)
}

#[test]
fn markdown_includes_thread_state_failures_and_files_in_en_and_es() {
    let detail: Detail = serde_json::from_value(json!({
        "author": "me",
        "body": "Handles edge case.",
        "comments": [
            {"author": "a", "at": 1_700_000_010, "body": "Open thread", "path": "src/a.rs", "resolved": false, "outdated": false},
            {"author": "b", "at": 1_700_000_020, "body": "Fixed it", "path": "src/b.rs", "resolved": true, "outdated": false},
            {"author": "c", "at": 1_700_000_030, "body": "Old code", "path": "src/c.rs", "resolved": true, "outdated": true},
            {"author": "d", "at": 1_700_000_040, "body": "Plain note"},
        ],
        "failures": [
            {"name": "test (linux)", "notes": ["```rust\npanic!(\"boom\")\n```\n"]},
            {"name": "lint", "notes": ["  "]},
        ],
        "files": [
            {"path": "src/a.rs", "added": 4, "removed": 1, "patch": "+x"},
            {"path": "src/b.rs", "added": 0, "removed": 3, "patch": "-y"},
        ],
    }))
    .unwrap();

    let en = clock(Lang::En);
    let en_md = copy(&detail, &en);
    let en_stamp = |at| en.stamp(at);
    assert!(
        en_md.contains(&format!("**a**, {}, `src/a.rs`\n\nOpen thread", en_stamp(1_700_000_010)))
    );
    assert!(en_md.contains(&format!(
        "**b**, {}, `src/b.rs`, resolved\n\nFixed it",
        en_stamp(1_700_000_020)
    )));
    assert!(en_md.contains(&format!(
        "**c**, {}, `src/c.rs`, resolved, outdated\n\nOld code",
        en_stamp(1_700_000_030)
    )));
    assert!(en_md.contains(&format!("**d**, {}\n\nPlain note", en_stamp(1_700_000_040))));
    assert!(en_md.contains(
        "## Failing checks\n\n### `test (linux)`\n\n````\n```rust\npanic!(\"boom\")\n```\n````\n"
    ));
    assert!(en_md.contains("### `lint`\n"));
    assert!(en_md.contains("## Changed files\n\n- `src/a.rs` (+4 −1)\n- `src/b.rs` (+0 −3)\n"));
    assert!(!en_md.contains("+x"), "patches are omitted");
    let cut = Detail { total_files: Some(5), ..detail.clone() };
    let heading = "## Changed files (2 of 5 files)\n\n- `src/a.rs`";
    assert!(copy(&cut, &en).contains(heading), "a cut list says so");
    assert!(copy(&cut, &clock(Lang::Es)).contains("## Archivos cambiados (2 de 5 archivos)\n"));
    let whole = Detail { total_files: Some(2), ..detail.clone() };
    assert!(copy(&whole, &en).contains("## Changed files\n\n"));

    let es = clock(Lang::Es);
    let es_md = copy(&detail, &es);
    assert!(es_md.contains(&format!(
        "**b**, {}, `src/b.rs`, resuelto\n\nFixed it",
        es.stamp(1_700_000_020)
    )));
    assert!(es_md.contains(&format!(
        "**c**, {}, `src/c.rs`, resuelto, desactualizado\n\nOld code",
        es.stamp(1_700_000_030)
    )));
    assert!(es_md.contains("## CI fallando\n"));
    assert!(es_md.contains("## Archivos cambiados\n"));
    assert_eq!(
        detail.comments[1].markdown(&es),
        format!("**b**, {}, `src/b.rs`, resuelto\n\nFixed it\n", es.stamp(1_700_000_020))
    );

    let passing = Detail { failures: vec![], ..detail.clone() };
    assert!(!copy(&passing, &en).contains("## Description"), "nothing above it to tell apart");
    let bare = Detail { failures: vec![], files: vec![], ..detail };
    let bare_md = copy(&bare, &en);
    assert!(!bare_md.contains("## Failing checks") && !bare_md.contains("## Changed files"));
    assert!(!bare_md.contains("## Description"), "the body needs no heading on its own");
}

#[test]
fn nothing_from_github_breaks_out_of_the_copy() {
    let detail: Detail = serde_json::from_value(json!({
        "body": "try:\n```suggestion\nlet x = 1;",
        "comments": [{"author": "a", "at": 1, "body": "<!--", "path": "a\n\n## Note.rs"}],
        "failures": [{"name": "test ![p](x)", "notes": ["![p](x)\n# From the log", "two", "three", "four"]}],
        "files": [
            {"path": "a` ![p](x) `b.rs", "added": 1, "removed": 0, "patch": ""},
            {"path": "`c.rs", "added": 1, "removed": 0, "patch": ""},
        ],
    }))
    .unwrap();
    let md = copy(&detail, &clock(Lang::En));
    let at = |text: &str| md.find(text).unwrap_or_else(|| panic!("{text:?} not in {md}"));
    assert!(at("```\n![p](x)\n# From the log\n```\n") < at("## Description\n\ntry:"));
    assert!(at("## Failing checks") < at("## Description"));
    assert!(at("## Description") < at("## Comments"));
    assert!(at("## Comments") < at("## Changed files"), "a long list would bury the text");
    at("### `test ![p](x)`\n");
    at("- ``a` ![p](x) `b.rs`` (+1 −0)\n");
    at("- `` `c.rs `` (+1 −0)\n");
    at(", `a  ## Note.rs`\n");
    assert!(md.contains("three") && !md.contains("four"), "the notes the reader shows");
}
