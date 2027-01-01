use atalaya_core::{Detail, Lang, Space, issue_in};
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
fn detail_without_total_files_deserializes_to_none_and_omits_it() {
    let old: Detail = serde_json::from_value(json!({"body": "hi"})).unwrap();
    assert_eq!(old.total_files, None);
    let serialized = serde_json::to_value(&old).unwrap();
    assert!(serialized.get("total_files").is_none());

    let full: Detail = serde_json::from_value(json!({"body": "hi", "total_files": 180})).unwrap();
    assert_eq!(full.total_files, Some(180));
    assert_eq!(serde_json::to_value(&full).unwrap()["total_files"], 180);
}

#[test]
fn changed_files_of_formats_en_and_es() {
    assert_eq!(Lang::En.changed_files_of(100, 180), "100 of 180 files");
    assert_eq!(Lang::Es.changed_files_of(100, 180), "100 de 180 archivos");
}
