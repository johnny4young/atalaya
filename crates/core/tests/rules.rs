use atalaya_core::*;
use jiff::tz::TimeZone;
use serde_json::json;

const NOW: i64 = 1_797_979_578;

fn repo(name: &str, items: serde_json::Value) -> Repo {
    serde_json::from_value(json!({
        "name": name, "main_failing": false, "release": "v1", "released_at": NOW - 1000, "ahead": 0,
        "release_pending": false, "last_commit": NOW, "ready": [], "alerts_on": true, "alerts": [],
        "batches": [], "items": items,
    }))
    .unwrap()
}

fn pr(id: &str, ci: &str, size: usize, files: &[&str]) -> serde_json::Value {
    json!({"kind": "pr", "id": id, "title": id, "opened": NOW, "touched": NOW, "ci": ci, "size": size, "files": files})
}

fn clock() -> Clock {
    Clock::new(NOW, NOW - 4 * 3600, TimeZone::UTC, Lang::Es)
}

#[test]
fn a_repo_without_signals_is_good() {
    let r = repo("a", json!([pr("1", "success", 1, &["x.rs"])]));
    assert_eq!(Level::of(&r.signals(&clock())), Level::Good);
}

#[test]
fn a_cancelled_run_is_not_a_failure() {
    let r = repo("a", json!([pr("1", "cancelled", 1, &[])]));
    assert_eq!(r.failing_prs().count(), 0);
}

#[test]
fn merge_order_puts_green_and_small_first() {
    let r = repo(
        "a",
        json!([
            pr("red", "failure", 1, &["x.rs"]),
            pr("big", "success", 90, &["x.rs"]),
            pr("small", "success", 5, &["x.rs"]),
            pr("alone", "success", 1, &["y.rs"]),
        ]),
    );
    let ids: Vec<_> = r.merge_order().iter().map(|p| p.0.id.as_str()).collect();
    assert_eq!(ids, ["small", "big", "red"]);
}

#[test]
fn shared_changelogs_and_lockfiles_do_not_clash() {
    let files = ["CHANGELOG.md", "pnpm-lock.yaml", "docs/a.md"];
    let r = repo("a", json!([pr("1", "success", 1, &files), pr("2", "success", 1, &files)]));
    assert!(r.clashes().is_empty());
}

#[test]
fn a_repo_climbs_when_it_breaks() {
    let mut s = Space {
        name: "s".into(),
        owner: "s".into(),
        repos: vec![repo("a", json!([])), repo("b", json!([pr("1", "success", 1, &[])]))],
    };
    let order = |s: &Space| s.order(Sort::Status, false, &clock(), clock().period(Since::Today));
    assert_eq!(order(&s), [0, 1]);
    s.repos[1].items[0].ci = Some(Ci::Failure);
    assert_eq!(order(&s), [1, 0]);
}

#[test]
fn without_a_release_nothing_waits_for_one() {
    let commit =
        json!([{"kind": "commit", "id": "a", "title": "a", "opened": NOW, "touched": NOW}]);
    let mut r = repo("a", commit);
    let waits = |r: &Repo| r.holds(&r.items[0], Column::Unreleased, clock().period(Since::Today));
    assert!(waits(&r));
    r.released_at = None;
    assert!(!waits(&r), "its number says nothing either");
}

#[test]
fn periods_follow_the_calendar_and_do_not_overlap() {
    let at = |text: &str| text.parse::<jiff::Timestamp>().unwrap().as_second();
    let bogota = TimeZone::fixed(jiff::tz::offset(-5));
    // A Monday, the first day of its week.
    let clock = Clock::new(at("2027-03-01T15:00:00Z"), 0, bogota, Lang::Es);
    let of = |since| clock.period(since);
    assert_eq!(of(Since::ThisWeek), of(Since::Today));
    assert_eq!(of(Since::ThisMonth).from, at("2027-03-01T05:00:00Z"));
    assert_eq!(of(Since::Day).from, at("2027-02-28T15:00:00Z"));
    let week = Period { from: at("2027-02-22T05:00:00Z"), to: at("2027-03-01T05:00:00Z") };
    assert_eq!(of(Since::LastWeek), week);
    let month = Period { from: at("2027-02-01T05:00:00Z"), to: at("2027-03-01T05:00:00Z") };
    assert_eq!(of(Since::LastMonth), month);
    assert!(month.holds(month.from) && !month.holds(month.to));
}

#[test]
fn a_date_of_another_year_says_which() {
    let at = |text: &str| text.parse::<jiff::Timestamp>().unwrap().as_second();
    let now = at("2027-01-01T12:00:00Z");
    let clock = Clock::new(now, at("2026-12-30T09:05:00Z"), TimeZone::UTC, Lang::En);
    assert_eq!(clock.day(at("2023-12-03T12:00:00Z")), "Sun Dec 3 2023");
    assert_eq!(clock.since_visit(), "Since Wed Dec 30 2026 09:05");
    assert_eq!(clock.day(now - 86_400), "Yesterday, Thu Dec 31");
    assert_eq!(clock.day(at("2027-01-05T12:00:00Z")), "Tue Jan 5");
}

#[test]
fn the_panel_does_not_deny_the_warning_of_the_row() {
    let say = |repo: Repo| -> Vec<String> {
        let space = Space { name: "s".into(), owner: "s".into(), repos: vec![repo] };
        let view = View::Status;
        let all = lines(&space, Some("a"), view, Since::LastVisit, &clock(), &Default::default());
        let text = |line| match line {
            Line::Note(text) => text,
            other => panic!("{other:?}"),
        };
        all.into_iter().map(text).collect()
    };
    let calm = Repo { alerts_hidden: false, ..repo("a", json!([])) };
    let failing = Repo { main_failing: true, release_pending: true, ahead: 2, ..calm.clone() };
    assert_eq!(say(calm.clone()), ["Sin avisos"]);
    assert_eq!(say(failing), ["Main está fallando", "2 sin publicar"]);
    assert_eq!(say(Repo { alerts_hidden: true, ..calm }), ["Alertas de seguridad no visibles"]);
    assert_eq!(say(Repo::empty("a")), ["Aún sin leer"]);
}

#[test]
fn a_board_from_before_does_not_say_there_are_no_alerts() {
    assert!(repo("a", json!([])).hides_alerts());
}

#[test]
fn the_usual_time_between_releases_needs_three() {
    let release = |days: i64| {
        let at = NOW - days * 86_400;
        json!({"kind": "release", "id": days.to_string(), "title": "v", "opened": at, "touched": at})
    };
    assert_eq!(repo("a", json!([release(1), release(9)])).usual_days(), None);
    assert_eq!(repo("a", json!([release(1), release(9), release(19)])).usual_days(), Some(10));
}

#[test]
fn the_last_visit_says_its_day() {
    let at = |hours: i64, lang| {
        Clock::new(NOW, NOW - hours * 3600, TimeZone::UTC, lang).named(Since::LastVisit)
    };
    assert!(at(0, Lang::Es).starts_with("Desde hoy "));
    assert!(at(24, Lang::En).starts_with("Since yesterday "));
    let older = at(24 * 5, Lang::Es);
    assert!(!older.contains("hoy") && !older.contains("ayer") && older.len() > 15, "{older}");
}

fn stacked_pr(
    id: &str,
    ci: &str,
    size: usize,
    files: &[&str],
    base_ref: Option<&str>,
    head_ref: Option<&str>,
    stack: Option<(usize, usize, usize)>,
) -> serde_json::Value {
    let mut v = pr(id, ci, size, files);
    let obj = v.as_object_mut().unwrap();
    if let Some(b) = base_ref {
        obj.insert("base_ref".into(), json!(b));
    }
    if let Some(h) = head_ref {
        obj.insert("head_ref".into(), json!(h));
    }
    if let Some((number, position, size)) = stack {
        obj.insert("stack".into(), json!({"number": number, "position": position, "size": size}));
    }
    v
}

fn order_ids(r: &Repo) -> Vec<&str> {
    r.merge_order().into_iter().map(|(pr, _)| pr.id.as_str()).collect()
}

fn clashes_agree(r: &Repo) {
    let order = order_ids(r);
    let pos = |id: &str| order.iter().position(|x| *x == id).unwrap();
    for clash in r.clashes() {
        let [a, b] = clash.prs;
        assert!(
            pos(&a.id) < pos(&b.id),
            "clash [{}, {}] contradicts merge_order {order:?}",
            a.id,
            b.id
        );
    }
}

#[test]
fn merge_order_orders_native_stack_bottom_up() {
    let mut r = repo(
        "a",
        json!([
            stacked_pr(
                "parent",
                "pending",
                90,
                &["x.rs"],
                Some("main"),
                Some("feat/1"),
                Some((1, 1, 2))
            ),
            stacked_pr(
                "child",
                "success",
                5,
                &["x.rs"],
                Some("feat/1"),
                Some("feat/2"),
                Some((1, 2, 2))
            ),
        ]),
    );
    r.default_branch = Some("main".into());
    assert_eq!(order_ids(&r), ["parent", "child"]);
    clashes_agree(&r);
}

#[test]
fn merge_order_and_clashes_order_branch_chain_bottom_up() {
    let mut r = repo(
        "a",
        json!([
            stacked_pr("a", "failure", 90, &["x.rs"], Some("main"), Some("feat/a"), None),
            stacked_pr("b", "pending", 40, &["y.rs"], Some("feat/a"), Some("feat/b"), None),
            stacked_pr("c", "success", 5, &["x.rs"], Some("feat/b"), Some("feat/c"), None),
        ]),
    );
    r.default_branch = Some("main".into());
    assert_eq!(order_ids(&r), ["a", "c"]);
    clashes_agree(&r);
}

#[test]
fn merge_order_and_clashes_agree_with_independent_pr() {
    let mut r = repo(
        "a",
        json!([
            stacked_pr(
                "a",
                "failure",
                90,
                &["x.rs"],
                Some("main"),
                Some("feat/a"),
                Some((1, 1, 2))
            ),
            stacked_pr(
                "b",
                "success",
                5,
                &["x.rs"],
                Some("feat/a"),
                Some("feat/b"),
                Some((1, 2, 2))
            ),
            stacked_pr("u", "pending", 20, &["x.rs"], Some("main"), Some("feat/u"), None),
        ]),
    );
    r.default_branch = Some("main".into());
    assert_eq!(order_ids(&r), ["u", "a", "b"]);
    clashes_agree(&r);
}

#[test]
fn merge_order_handles_cycle_with_dependent_child() {
    let mut r = repo(
        "a",
        json!([
            stacked_pr("a", "failure", 90, &["x.rs"], Some("feat/b"), Some("feat/a"), None),
            stacked_pr("b", "pending", 40, &["x.rs"], Some("feat/a"), Some("feat/b"), None),
            stacked_pr("c", "success", 1, &["x.rs"], Some("feat/a"), Some("feat/c"), None),
        ]),
    );
    r.default_branch = Some("main".into());
    let order = order_ids(&r);
    assert_eq!(order.len(), 3);
    assert_eq!(order[2], "c", "cycle members must precede dependent child: {order:?}");
    clashes_agree(&r);
}

#[test]
fn merge_order_ignores_default_branch_and_same_base_head() {
    let mut r = repo(
        "a",
        json!([
            stacked_pr("promo", "failure", 90, &["x.rs"], Some("release"), Some("main"), None),
            stacked_pr("loop", "failure", 80, &["x.rs"], Some("main"), Some("main"), None),
            stacked_pr("feat", "success", 5, &["x.rs"], Some("main"), Some("feat/ok"), None),
        ]),
    );
    r.default_branch = Some("main".into());
    assert_eq!(order_ids(&r), ["feat", "loop", "promo"]);
    clashes_agree(&r);
}

#[test]
fn merge_order_preserves_discovery_order_on_ties() {
    let r =
        repo("a", json!([pr("9", "success", 10, &["x.rs"]), pr("10", "success", 10, &["x.rs"]),]));
    assert_eq!(order_ids(&r), ["9", "10"]);
    clashes_agree(&r);
}

#[test]
fn old_board_json_without_stack_fields_deserializes() {
    let r = repo("a", json!([pr("1", "success", 1, &["x.rs"])]));
    assert_eq!(r.default_branch, None);
    assert_eq!(r.items[0].base_ref, None);
    assert_eq!(r.items[0].head_ref, None);
    assert_eq!(r.items[0].stack, None);
    let back = serde_json::to_value(&r).unwrap();
    assert!(back.get("default_branch").is_none());
    assert!(back["items"][0].get("base_ref").is_none());
    assert!(back["items"][0].get("head_ref").is_none());
    assert!(back["items"][0].get("stack").is_none());
}

#[test]
fn lines_ready_excludes_upper_stacked_and_non_default_pr() {
    let ready_ids = |r: Repo| -> Vec<String> {
        let space = Space { name: "s".into(), owner: "s".into(), repos: vec![r] };
        let all =
            lines(&space, Some("a"), View::Status, Since::LastVisit, &clock(), &Default::default());
        let mut inside = false;
        let mut out = vec![];
        for line in all {
            match line {
                Line::Section { key, .. } => inside = key == "ready",
                Line::Item { repo, item, .. } if inside => {
                    out.push(space.repos[repo].items[item].id.clone());
                }
                _ => {}
            }
        }
        out
    };

    let mut open_bottom = repo(
        "a",
        json!([
            stacked_pr("1", "success", 1, &[], Some("main"), Some("feat/1"), Some((1, 1, 2))),
            stacked_pr("2", "success", 1, &[], Some("main"), Some("feat/2"), Some((1, 2, 2))),
            stacked_pr("3", "success", 1, &[], Some("release/v2"), Some("fix/3"), None),
        ]),
    );
    open_bottom.default_branch = Some("main".into());
    open_bottom.ready = vec!["1".into(), "2".into(), "3".into()];
    assert_eq!(ready_ids(open_bottom), ["1"]);

    let mut merged_bottom = repo(
        "a",
        json!([
            {
                "kind": "pr", "id": "1", "title": "1", "opened": NOW, "touched": NOW,
                "closed": NOW, "merged": true, "ci": "success",
                "base_ref": "main", "head_ref": "feat/1",
                "stack": {"number": 1, "position": 1, "size": 2}
            },
            stacked_pr("2", "success", 1, &[], Some("main"), Some("feat/2"), Some((1, 2, 2))),
        ]),
    );
    merged_bottom.default_branch = Some("main".into());
    merged_bottom.ready = vec!["2".into()];
    assert_eq!(ready_ids(merged_bottom), ["2"]);
}

#[test]
fn merge_order_handles_many_open_prs_with_branch_chain_quickly() {
    let mut items = Vec::with_capacity(420);
    // 10-PR branch chain where only the bottom and top clash (worse CI/size on bottom).
    for i in 0..10 {
        let id = format!("chain-{i}");
        let base = if i == 0 { "main".to_string() } else { format!("feat/chain-{}", i - 1) };
        let head = format!("feat/chain-{i}");
        let (ci, size, file) = match i {
            0 => ("failure", 90, "shared.rs"),
            9 => ("success", 5, "shared.rs"),
            _ => ("pending", 20, "middle.rs"),
        };
        items.push(stacked_pr(&id, ci, size, &[file], Some(&base), Some(&head), None));
    }
    // 410 unrelated open PRs so an O(M^3) matrix pass would be tens of millions of steps.
    for i in 0..410 {
        let id = format!("other-{i}");
        let head = format!("feat/other-{i}");
        let file = if i % 2 == 0 { format!("solo-{i}.rs") } else { "pair.rs".to_string() };
        let files: [&str; 1] = [file.as_str()];
        items.push(stacked_pr(&id, "success", 10 + i, &files, Some("main"), Some(&head), None));
    }
    // Native stack with tied positions to cover hub-node transitive ordering.
    items.push(stacked_pr(
        "tie-1a",
        "failure",
        50,
        &["tie.rs"],
        Some("main"),
        Some("feat/t1a"),
        Some((7, 1, 5)),
    ));
    items.push(stacked_pr(
        "tie-1b",
        "pending",
        40,
        &["tie.rs"],
        Some("main"),
        Some("feat/t1b"),
        Some((7, 1, 5)),
    ));
    items.push(stacked_pr(
        "tie-2a",
        "success",
        10,
        &["tie.rs"],
        Some("main"),
        Some("feat/t2a"),
        Some((7, 2, 5)),
    ));
    items.push(stacked_pr(
        "tie-2b",
        "success",
        5,
        &["tie.rs"],
        Some("main"),
        Some("feat/t2b"),
        Some((7, 2, 5)),
    ));
    items.push(stacked_pr(
        "tie-3",
        "success",
        1,
        &["tie.rs"],
        Some("main"),
        Some("feat/t3"),
        Some((7, 3, 5)),
    ));

    let mut r = repo("big", json!(items));
    r.default_branch = Some("main".into());
    let start = std::time::Instant::now();
    let order = order_ids(&r);
    let elapsed = start.elapsed();

    let pos = |id: &str| order.iter().position(|&x| x == id).expect(id);
    assert!(pos("chain-0") < pos("chain-9"), "chain bottom must precede top");
    assert!(pos("tie-1a") < pos("tie-2a") && pos("tie-1b") < pos("tie-2b"));
    assert!(pos("tie-2a") < pos("tie-3") && pos("tie-2b") < pos("tie-3"));
    clashes_agree(&r);
    assert!(elapsed.as_secs() < 5, "merge_order took too long: {elapsed:?}");
}
