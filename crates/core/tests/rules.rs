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
    let order = r.merge_order();
    let ids: Vec<_> = order.iter().map(|o| o.pr.id.as_str()).collect();
    assert_eq!(ids, ["small", "big", "red"]);
    assert!(order.iter().all(|o| o.files == ["x.rs"]));
}

/// An open PR from `head` to `base`, and its position when it is in a stack.
fn on(
    mut pr: serde_json::Value,
    base: &str,
    head: &str,
    position: Option<usize>,
) -> serde_json::Value {
    (pr["base_ref"], pr["head_ref"]) = (json!(base), json!(head));
    pr["stack"] = json!(position.map(|n| json!({"number": 1, "position": n, "size": 3})));
    pr
}

/// The suggested order, which the pairs the reader shows have to follow.
fn order(items: serde_json::Value) -> Vec<String> {
    let mut r = repo("a", items);
    r.default_branch = Some("main".into());
    let ids: Vec<_> = r.merge_order().iter().map(|o| o.pr.id.clone()).collect();
    let place = |pr: &Item| ids.iter().position(|id| *id == pr.id);
    assert!(r.clashes().iter().all(|c| place(c.prs[0]) < place(c.prs[1])), "{ids:?}");
    ids
}

#[test]
fn a_stacked_pr_goes_after_the_ones_below_it() {
    let ids = order(json!([
        on(pr("top", "success", 1, &["x.rs"]), "main", "c", Some(3)),
        on(pr("bottom", "pending", 90, &["x.rs"]), "main", "a", Some(1)),
        pr("alone", "success", 50, &["x.rs"]),
    ]));
    assert_eq!(ids, ["alone", "bottom", "top"]);
}

#[test]
fn a_pr_goes_after_the_branch_it_targets_through_one_that_does_not_clash() {
    let ids = order(json!([
        on(pr("c", "success", 1, &["x.rs"]), "b", "c", None),
        on(pr("b", "success", 5, &["y.rs"]), "a", "b", None),
        on(pr("a", "failure", 90, &["x.rs"]), "main", "a", None),
    ]));
    assert_eq!(ids, ["a", "c"]);
}

#[test]
fn the_default_branch_going_elsewhere_holds_nobody_back() {
    let ids = order(json!([
        on(pr("promo", "failure", 90, &["x.rs"]), "release", "main", None),
        on(pr("fix", "success", 5, &["x.rs"]), "main", "fix", None),
    ]));
    assert_eq!(ids, ["fix", "promo"]);
}

#[test]
fn a_branch_that_was_merged_before_holds_nobody_back_outside_a_stack() {
    let mut before = on(pr("9", "success", 1, &[]), "main", "develop", None);
    (before["closed"], before["merged"]) = (json!(NOW), json!(true));
    let ids = |merged: bool, stack: bool| {
        let place = |n| stack.then_some(n);
        let mut items = vec![
            on(pr("10", "failure", 90, &["x.rs"]), "main", "develop", place(1)),
            on(pr("11", "success", 5, &["x.rs"]), "develop", "feat", place(2)),
        ];
        items.extend(merged.then(|| before.clone()));
        order(json!(items))
    };
    assert_eq!(ids(true, false), ["11", "10"]);
    assert_eq!(ids(false, false), ["10", "11"], "nothing says it is not a chain");
    assert_eq!(ids(true, true), ["10", "11"], "GitHub says it is a stack");
}

#[test]
fn branches_that_target_each_other_are_all_listed() {
    let ids = order(json!([
        on(pr("a", "failure", 90, &["x.rs"]), "b", "a", None),
        on(pr("b", "success", 5, &["x.rs"]), "a", "b", None),
    ]));
    assert_eq!(ids, ["b", "a"]);
}

#[test]
fn what_is_built_on_branches_that_target_each_other_goes_after_them() {
    let ids = order(json!([
        on(pr("c", "success", 1, &["x.rs"]), "b", "c", None),
        on(pr("a", "failure", 90, &["x.rs"]), "b", "a", None),
        on(pr("b", "success", 5, &["x.rs"]), "a", "b", None),
    ]));
    assert_eq!(ids, ["b", "c", "a"]);
}

#[test]
fn clashes_and_merge_order_return_sorted_unique_non_noise_files() {
    let r = repo(
        "a",
        json!([
            pr("a", "success", 10, &["a.rs", "a.rs", "CHANGELOG.md", "pnpm-lock.yaml"]),
            pr("b", "success", 20, &["b.rs", "a.rs", "docs/readme.md"]),
            pr("c", "success", 30, &["b.rs", "b.rs", "CHANGELOG.md"]),
        ]),
    );
    let clashes = r.clashes();
    assert_eq!(clashes.len(), 2);
    assert_eq!(clashes[0].files, ["a.rs"]);
    assert_eq!(clashes[1].files, ["b.rs"]);
    let order = r.merge_order();
    let got: Vec<_> =
        order.iter().map(|o| (o.pr.id.as_str(), o.with.clone(), o.files.clone())).collect();
    assert_eq!(
        got,
        vec![
            ("a", vec!["b"], vec!["a.rs"]),
            ("b", vec!["a", "c"], vec!["a.rs", "b.rs"]),
            ("c", vec!["b"], vec!["b.rs"]),
        ]
    );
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
        group: false,
    };
    let order =
        |s: &Space| s.order(Sort::Status, false, &clock(), clock().period(Since::Today), &[]);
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
        let space = Space { name: "s".into(), owner: "s".into(), repos: vec![repo], group: false };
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

#[test]
fn review_signals_default_and_round_trip_without_extra_keys() {
    let legacy: Item = serde_json::from_value(json!({
        "kind": "pr", "id": "1", "title": "old", "opened": NOW, "touched": NOW
    }))
    .unwrap();
    assert!(!legacy.draft);
    assert_eq!(legacy.review, None);
    assert!(!legacy.review_requested);
    let saved = serde_json::to_value(&legacy).unwrap();
    for key in ["draft", "review", "review_requested"] {
        assert!(saved.get(key).is_none(), "default {key} should be omitted: {saved}");
    }

    for (raw, expected) in [
        ("approved", Review::Approved),
        ("changes_requested", Review::ChangesRequested),
        ("review_required", Review::ReviewRequired),
    ] {
        let item: Item = serde_json::from_value(json!({
            "kind": "pr", "id": "2", "title": "pr", "opened": NOW, "touched": NOW, "review": raw
        }))
        .unwrap();
        assert_eq!(item.review, Some(expected));
        assert_eq!(serde_json::to_value(&item).unwrap()["review"], raw);
    }

    let combined: Item = serde_json::from_value(json!({
        "kind": "pr", "id": "3", "title": "wip", "opened": NOW, "touched": NOW,
        "draft": true, "review": "changes_requested", "review_requested": true
    }))
    .unwrap();
    assert!(combined.draft);
    assert_eq!(combined.review, Some(Review::ChangesRequested));
    assert!(combined.review_requested);
    let out = serde_json::to_value(&combined).unwrap();
    assert_eq!(
        (out["draft"].as_bool(), out["review"].as_str(), out["review_requested"].as_bool()),
        (Some(true), Some("changes_requested"), Some(true))
    );
}

#[test]
fn truncated_alerts_show_in_signals_and_folded_security() {
    let alert = |n: usize, severity| Alert {
        number: Some(n),
        package: format!("pkg-{n}"),
        severity,
        fixed_in: Some("2.0.0".into()),
        title: format!("Advisory {n}"),
    };
    let en = Clock::new(NOW, NOW - 4 * 3600, TimeZone::UTC, Lang::En);
    let es = Clock::new(NOW, NOW - 4 * 3600, TimeZone::UTC, Lang::Es);

    // High alerts present + truncated.
    let mut alerts: Vec<_> = (1..=199).map(|n| alert(n, Severity::Low)).collect();
    alerts.push(alert(200, Severity::High));
    let with_high = Repo {
        alerts,
        alerts_total: Some(240),
        alerts_hidden: false,
        unread: false,
        ..repo("a", json!([]))
    };
    let high_en = with_high.signals(&en);
    assert_eq!(high_en.len(), 1);
    assert_eq!(high_en[0].level, Level::Attention);
    assert!(high_en[0].text.contains("1 high alert (200 of 240)"), "{high_en:?}");
    let high_es = with_high.signals(&es);
    assert!(high_es[0].text.contains("1 alerta alta (200 de 240)"), "{high_es:?}");

    // Folded security section (>12 alerts) still shows truncation note.
    let space =
        Space { name: "s".into(), owner: "s".into(), repos: vec![with_high.clone()], group: false };
    let panel_en =
        lines(&space, Some("a"), View::Status, Since::LastVisit, &en, &Default::default());
    assert!(
        panel_en
            .iter()
            .any(|l| matches!(l, Line::Section { key, open: false, .. } if key == "security")),
        "security section should start folded: {panel_en:?}"
    );
    assert!(
        panel_en.contains(&Line::Note("Showing 200 of 240 open alerts".into())),
        "truncation note must be visible while folded: {panel_en:?}"
    );
    let panel_all_es =
        lines(&space, None, View::Status, Since::LastVisit, &es, &Default::default());
    assert!(
        panel_all_es.contains(&Line::Note("a: Mostrando 200 de 240 alertas abiertas".into())),
        "All view prefixes repo name: {panel_all_es:?}"
    );

    // Only low alerts + truncated -> Attention with partial count.
    let low_only = Repo {
        alerts: (1..=200).map(|n| alert(n, Severity::Low)).collect(),
        alerts_total: Some(240),
        alerts_hidden: false,
        unread: false,
        ..repo("a", json!([]))
    };
    let low_signals = low_only.signals(&en);
    assert_eq!(Level::of(&low_signals), Level::Attention);
    assert_eq!(low_signals[0].text, "200 of 240 alerts");

    // 0 loaded but total > 0 -> never green "No warnings", and no duplicate partial-alert note.
    let empty_truncated = Repo {
        alerts: vec![],
        alerts_total: Some(5),
        alerts_hidden: false,
        unread: false,
        ..repo("a", json!([]))
    };
    let empty_signals = empty_truncated.signals(&es);
    assert_eq!(Level::of(&empty_signals), Level::Attention);
    assert_eq!(empty_signals[0].text, "0 de 5 alertas");
    let failing = Repo { main_failing: true, ..empty_truncated.clone() };
    let failing = Space { name: "s".into(), owner: "s".into(), repos: vec![failing], group: false };
    let panel_es =
        lines(&failing, Some("a"), View::Status, Since::LastVisit, &es, &Default::default());
    assert_eq!(
        panel_es,
        vec![Line::Note("Main está fallando".into()), Line::Note("0 de 5 alertas".into())]
    );
    let panel_en =
        lines(&failing, Some("a"), View::Status, Since::LastVisit, &en, &Default::default());
    assert_eq!(
        panel_en,
        vec![Line::Note("Main is failing".into()), Line::Note("0 of 5 alerts".into())]
    );
    let empty_space =
        Space { name: "s".into(), owner: "s".into(), repos: vec![empty_truncated], group: false };
    let empty_panel_es =
        lines(&empty_space, Some("a"), View::Status, Since::LastVisit, &es, &Default::default());
    assert_eq!(empty_panel_es, vec![Line::Note("0 de 5 alertas".into())]);
    let empty_panel_en =
        lines(&empty_space, Some("a"), View::Status, Since::LastVisit, &en, &Default::default());
    assert_eq!(empty_panel_en, vec![Line::Note("0 of 5 alerts".into())]);

    // Legacy JSON without alerts_total or Alert.number still deserializes cleanly.
    let legacy: Repo = serde_json::from_value(json!({
        "name": "legacy", "main_failing": false, "release": null, "released_at": null, "ahead": 0,
        "release_pending": false, "last_commit": null, "ready": [], "alerts_on": true,
        "alerts": [{"package": "foo", "severity": "low", "fixed_in": null, "title": "t"}],
        "batches": [], "items": [],
    }))
    .unwrap();
    assert_eq!(legacy.alerts_total, None);
    assert_eq!(legacy.alerts[0].number, None);
}

#[test]
fn truncated_alerts_status_fallback_deduplicates_partial_notes() {
    let en = Clock::new(NOW, NOW - 4 * 3600, TimeZone::UTC, Lang::En);
    let es = Clock::new(NOW, NOW - 4 * 3600, TimeZone::UTC, Lang::Es);

    // Single-repo fallback preserves other signals and non-partial coverage notes.
    let single_cases = [
        (
            Repo {
                main_failing: true,
                release_pending: true,
                ahead: 2,
                alerts_on: false,
                alerts_hidden: false,
                alerts_total: Some(5),
                ..repo("a", json!([]))
            },
            vec![
                Line::Note("Main is failing".into()),
                Line::Note("2 unreleased".into()),
                Line::Note("0 of 5 alerts".into()),
                Line::Note("Alerts are off".into()),
            ],
        ),
        (
            Repo {
                alerts_hidden: true,
                unread: false,
                alerts_total: Some(3),
                ..repo("a", json!([]))
            },
            vec![
                Line::Note("0 of 3 alerts".into()),
                Line::Note("Security alerts not visible".into()),
            ],
        ),
        (
            Repo {
                unread: true,
                alerts_hidden: false,
                alerts_total: Some(4),
                ..repo("a", json!([]))
            },
            vec![Line::Note("0 of 4 alerts".into()), Line::Note("Not read yet".into())],
        ),
    ];
    for (r, expected) in single_cases {
        let space = Space { name: "s".into(), owner: "s".into(), repos: vec![r], group: false };
        let panel =
            lines(&space, Some("a"), View::Status, Since::LastVisit, &en, &Default::default());
        assert_eq!(panel, expected);
    }

    // All-repo fallback keeps signals grouped by repo, retains coverage notes, and avoids
    // duplicate partial-alert notes in both panel lines and list_markdown.
    let all_space = Space {
        name: "s".into(),
        owner: "s".into(),
        repos: vec![
            Repo {
                main_failing: true,
                alerts_hidden: false,
                unread: false,
                alerts_total: Some(5),
                ..repo("a", json!([]))
            },
            Repo {
                alerts_hidden: true,
                unread: false,
                alerts_total: Some(3),
                ..repo("b", json!([]))
            },
            Repo { unread: true, alerts_on: false, alerts_hidden: false, ..repo("c", json!([])) },
        ],
        group: false,
    };
    let all_panel =
        lines(&all_space, None, View::Status, Since::LastVisit, &en, &Default::default());
    assert_eq!(
        all_panel,
        vec![
            Line::Note("a, main is failing".into()),
            Line::Note("a, 0 of 5 alerts".into()),
            Line::Note("b, 0 of 3 alerts".into()),
            Line::Note("Not read yet: c".into()),
            Line::Note("Alerts are off: c".into()),
            Line::Note("Security alerts not visible: b".into()),
        ]
    );
    let markdown = list_markdown(&all_panel, &all_space);
    assert!(!markdown.contains("Showing "), "markdown must not duplicate partial note: {markdown}");
    assert_eq!(markdown.matches("0 of 5 alerts").count(), 1, "{markdown}");
    assert_eq!(markdown.matches("0 of 3 alerts").count(), 1, "{markdown}");

    // Non-fallback single-repo view (another section present) keeps alerts_showing once.
    let old_issue = json!({
        "kind": "issue", "id": "9", "title": "stale",
        "opened": NOW - 40 * 86_400, "touched": NOW - 40 * 86_400, "files": [],
    });
    let with_section = Space {
        name: "s".into(),
        owner: "s".into(),
        repos: vec![Repo {
            alerts_hidden: false,
            unread: false,
            alerts_total: Some(5),
            ..repo("a", json!([old_issue]))
        }],
        group: false,
    };
    let non_fallback_en =
        lines(&with_section, Some("a"), View::Status, Since::LastVisit, &en, &Default::default());
    assert!(
        non_fallback_en.contains(&Line::Note("Showing 0 of 5 open alerts".into())),
        "{non_fallback_en:?}"
    );
    assert!(
        !non_fallback_en.contains(&Line::Note("0 of 5 alerts".into())),
        "signals fallback must not run when another section exists: {non_fallback_en:?}"
    );
    let non_fallback_es =
        lines(&with_section, Some("a"), View::Status, Since::LastVisit, &es, &Default::default());
    assert!(
        non_fallback_es.contains(&Line::Note("Mostrando 0 de 5 alertas abiertas".into())),
        "{non_fallback_es:?}"
    );

    // Non-fallback All-repo view (another repo has a loaded alert) keeps a's alerts_showing note.
    let loaded_alert = Alert {
        number: Some(1),
        package: "openssl".into(),
        severity: Severity::High,
        fixed_in: Some("3.0.14".into()),
        title: "Buffer issue".into(),
    };
    let mixed_space = Space {
        name: "s".into(),
        owner: "s".into(),
        repos: vec![
            Repo {
                alerts_hidden: false,
                unread: false,
                alerts_total: Some(5),
                ..repo("a", json!([]))
            },
            Repo {
                alerts_hidden: false,
                unread: false,
                alerts: vec![loaded_alert],
                ..repo("b", json!([]))
            },
        ],
        group: false,
    };
    let mixed_panel =
        lines(&mixed_space, None, View::Status, Since::LastVisit, &en, &Default::default());
    assert!(
        mixed_panel.iter().any(|l| matches!(l, Line::Section { key, .. } if key == "security")),
        "{mixed_panel:?}"
    );
    assert_eq!(
        mixed_panel
            .iter()
            .filter(|l| **l == Line::Note("a: Showing 0 of 5 open alerts".into()))
            .count(),
        1,
        "{mixed_panel:?}"
    );
    assert!(!mixed_panel.contains(&Line::Note("a, 0 of 5 alerts".into())), "{mixed_panel:?}");
}

fn fix_said(fixes: &[Option<&str>]) -> String {
    let alerts = fixes.iter().enumerate().map(|(n, fixed_in)| Alert {
        number: Some(n + 1),
        package: "openssl".into(),
        severity: if n == 0 { Severity::Critical } else { Severity::Low },
        fixed_in: fixed_in.map(Into::into),
        title: "t".into(),
    });
    let repo = Repo { alerts: alerts.collect(), ..repo("a", json!([])) };
    let space = Space { name: "s".into(), owner: "s".into(), repos: vec![repo], group: false };
    let en = Clock::new(NOW, NOW - 4 * 3600, TimeZone::UTC, Lang::En);
    let panel = lines(&space, Some("a"), View::Status, Since::LastVisit, &en, &Default::default());
    let detail = panel.into_iter().find_map(|line| match line {
        Line::Alert { detail, .. } => Some(detail),
        _ => None,
    });
    detail.expect("an alert line").rsplit(", ").next().unwrap().into()
}

#[test]
fn a_package_names_the_highest_fix_only_when_the_numbers_tell() {
    let several = "several fixed versions";
    for (a, b, said) in [
        ("3.0.14", "3.0.7", "fixed in 3.0.14"),
        ("10.0", "9.9", "fixed in 10.0"),
        ("v1.10.0", "1.2.0", "fixed in v1.10.0"),
        ("1.0", "1.0.0", "fixed in 1.0.0"),
        ("latest", "latest", "fixed in latest"),
        // Suffixes rank differently in each ecosystem, so none of these is ranked.
        ("1.0.0-1", "1.0.0", several),
        ("2.0.0-beta.1", "2.0.0-dev.5", several),
        ("2.0.0rc1.dev2", "2.0.0rc1", several),
        ("1!2.0", "3.0", several),
        ("1.2.0+security-01", "v1.2.0", several),
        ("99999999999999999999.0", "1.0", several),
    ] {
        for (a, b) in [(a, b), (b, a)] {
            assert_eq!(fix_said(&[Some(a), Some(b)]), said, "{a} {b}");
        }
    }
}

#[test]
fn an_alert_without_a_fix_makes_the_fix_partial() {
    let partly = fix_said(&[None, Some("3.0.14"), Some("3.0.7")]);
    assert_eq!(partly, "partly fixed in 3.0.14");
    assert_eq!(fix_said(&[Some("1.0.0-1"), None, Some("1.0.0")]), "partly fixed");
    assert_eq!(fix_said(&[None, None]), "no fixed version");
}

#[test]
fn extreme_timestamps_clamp_without_panicking() {
    for extreme in [i64::MIN, i64::MAX] {
        let clock = Clock::new(NOW, extreme, TimeZone::UTC, Lang::En);
        assert!(!clock.day(extreme).is_empty());
        assert!(!clock.stamp(extreme).is_empty());
        assert!(!iso(extreme).is_empty());
    }
    let ends = [jiff::Timestamp::MIN.as_second(), jiff::Timestamp::MAX.as_second()];
    for now in [i64::MIN, ends[0], ends[1], i64::MAX] {
        for hours in [-12, 0, 14] {
            let zone = TimeZone::fixed(jiff::tz::offset(hours));
            let clock = Clock::new(now, now, zone, Lang::En);
            for since in Since::ALL {
                assert!(!clock.named(since).is_empty());
                clock.period(since);
            }
            for t in [i64::MIN, i64::MAX] {
                assert!(!clock.age(t).is_empty() && !clock.day(t).is_empty());
            }
        }
    }
}

#[test]
fn issue_batches_require_five_open_issues_by_one_author_within_thirty_minutes() {
    let issue = |id: usize, at: i64, by: Option<&str>, closed: Option<i64>| {
        json!({
            "kind": "issue", "id": id.to_string(), "title": format!("i{id}"),
            "by": by, "opened": at, "touched": at, "closed": closed,
        })
    };
    // Four issues do not form a batch.
    let four: Vec<_> = (0..4).map(|i| issue(i, NOW - 500 + i as i64 * 60, None, None)).collect();
    let mut r = repo("a", json!(four));
    r.derive(NOW);
    assert!(r.batches.is_empty());

    // Five open issues within 30 minutes form one batch; closed issues and other authors do not split it.
    let mut items: Vec<_> =
        (0..5).map(|i| issue(i, NOW - 5000 + i as i64 * 600, None, None)).collect();
    items.push(issue(99, NOW - 4900, None, Some(NOW - 4800)));
    items.push(issue(100, NOW - 4900, Some("other"), None));
    items.push(issue(101, NOW - 500, None, None));
    let mut r = repo("a", json!(items));
    r.derive(NOW);
    assert_eq!(r.batches.len(), 1);
    assert_eq!(r.batches[0].ids, ["0", "1", "2", "3", "4"]);
}

#[test]
fn release_pending_tracks_conventional_commits_and_usual_cadence() {
    let day = 86_400;
    let release = |id: &str, days_ago: i64| {
        let at = NOW - days_ago * day;
        json!({"kind": "release", "id": id, "title": id, "opened": at, "touched": at})
    };
    let commit = |id: &str, title: &str, at: i64| json!({"kind": "commit", "id": id, "title": title, "opened": at, "touched": at});

    // Maintenance commits alone do not mark a release as pending.
    let mut r = repo(
        "a",
        json!([commit("1", "chore: bump deps", NOW - 10), commit("2", "docs: readme", NOW - 5)]),
    );
    r.ahead = 2;
    r.released_at = Some(NOW - 10 * day);
    r.derive(NOW);
    assert!(!r.release_pending);

    // A scoped feat marks it pending once the usual cadence has elapsed.
    let mut r = repo(
        "a",
        json!([
            release("v1", 30),
            release("v2", 20),
            release("v3", 10),
            commit("1", "feat(ui): keyboard nav", NOW - day),
        ]),
    );
    r.ahead = 1;
    r.released_at = Some(NOW - 5 * day);
    r.derive(NOW);
    assert!(!r.release_pending, "usual cadence is 10 days; only 5 days elapsed");

    r.released_at = Some(NOW - 10 * day);
    r.derive(NOW);
    assert!(r.release_pending);

    r.ahead = 0;
    r.derive(NOW);
    assert!(!r.release_pending, "nothing ahead of the latest release");
}

#[test]
fn security_alerts_group_by_package_with_worst_severity() {
    let mut r = Repo { alerts_hidden: false, ..repo("a", json!([])) };
    r.alerts = vec![
        Alert {
            number: None,
            package: "openssl".into(),
            severity: Severity::Moderate,
            fixed_in: Some("3.0.1".into()),
            title: "moderate".into(),
        },
        Alert {
            number: None,
            package: "openssl".into(),
            severity: Severity::Critical,
            fixed_in: Some("3.0.2".into()),
            title: "critical".into(),
        },
        Alert {
            number: None,
            package: "zlib".into(),
            severity: Severity::Low,
            fixed_in: None,
            title: "minor".into(),
        },
    ];
    let space = Space { name: "s".into(), owner: "s".into(), repos: vec![r], group: false };
    let out = lines(&space, Some("a"), View::Status, Since::Today, &clock(), &Default::default());
    let alerts: Vec<_> = out
        .iter()
        .filter_map(|l| match l {
            Line::Alert { package, urgent, detail, .. } => {
                Some((package.as_str(), *urgent, detail))
            }
            _ => None,
        })
        .collect();
    assert_eq!(alerts.len(), 2);
    assert_eq!(alerts[0].0, "openssl");
    assert!(alerts[0].1, "critical severity marks the grouped package urgent");
    assert!(alerts[0].2.contains("crítica") && alerts[0].2.contains("3.0.2"), "{}", alerts[0].2);
    assert_eq!(alerts[1].0, "zlib");
    assert!(!alerts[1].1);
}

#[test]
fn batches_of_two_authors_in_the_same_second_stay_apart() {
    let items: Vec<_> = (0..10)
        .map(|i| {
            let at = NOW - 500 + (i % 5) * 60;
            json!({"kind": "issue", "id": i.to_string(), "title": "t", "by": (i >= 5).then_some("bob"), "opened": at, "touched": at})
        })
        .collect();
    let mut r = repo("a", json!(items));
    r.derive(NOW);
    let space = Space { name: "s".into(), owner: "s".into(), repos: vec![r], group: false };
    let folds = |flipped: &std::collections::HashSet<String>| -> Vec<(String, bool)> {
        let view = View::Column(Column::Issues);
        lines(&space, Some("a"), view, Since::Today, &clock(), flipped)
            .into_iter()
            .filter_map(|l| match l {
                Line::Section { key, open, .. } if key.starts_with("batch/") => Some((key, open)),
                _ => None,
            })
            .collect()
    };
    let folded = folds(&Default::default());
    assert_eq!(folded.len(), 2, "{folded:?}");
    let one = folds(&[folded[0].0.clone()].into());
    assert_eq!([one[0].1, one[1].1], [true, false], "{one:?}");
}
