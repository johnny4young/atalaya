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
    let space = Space { name: "s".into(), owner: "s".into(), repos: vec![with_high.clone()] };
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

    // 0 loaded but total > 0 -> never green "No warnings".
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
    let failing = Space { name: "s".into(), owner: "s".into(), repos: vec![failing] };
    let panel =
        lines(&failing, Some("a"), View::Status, Since::LastVisit, &es, &Default::default());
    let Line::Note(main) = &panel[0] else { panic!("{panel:?}") };
    assert_eq!(main.to_lowercase(), es.lang.main_failing().to_lowercase(), "{panel:?}");
    let empty_space = Space { name: "s".into(), owner: "s".into(), repos: vec![empty_truncated] };
    let empty_panel =
        lines(&empty_space, Some("a"), View::Status, Since::LastVisit, &es, &Default::default());
    assert!(empty_panel.contains(&Line::Note("Mostrando 0 de 5 alertas abiertas".into())));
    assert!(!empty_panel.contains(&Line::Note("Sin avisos".into())));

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

fn fix_said(fixes: &[Option<&str>]) -> String {
    let alerts = fixes.iter().enumerate().map(|(n, fixed_in)| Alert {
        number: Some(n + 1),
        package: "openssl".into(),
        severity: if n == 0 { Severity::Critical } else { Severity::Low },
        fixed_in: fixed_in.map(Into::into),
        title: "t".into(),
    });
    let repo = Repo { alerts: alerts.collect(), ..repo("a", json!([])) };
    let space = Space { name: "s".into(), owner: "s".into(), repos: vec![repo] };
    let en = Clock::new(NOW, NOW - 4 * 3600, TimeZone::UTC, Lang::En);
    let panel = lines(&space, Some("a"), View::Status, Since::LastVisit, &en, &Default::default());
    let detail = panel.into_iter().find_map(|line| match line {
        Line::Alert { detail, .. } => Some(detail),
        _ => None,
    });
    detail.expect("an alert line").rsplit(", ").next().unwrap().into()
}

#[test]
fn a_package_is_fixed_only_by_the_highest_of_its_fixes() {
    for (fixes, highest) in [
        (["3.0.14", "3.0.7"], "3.0.14"),
        (["10.0", "9.9"], "10.0"),
        (["v1.10.0", "1.2.0"], "v1.10.0"),
        (["2.13.4.1", "2.13.4"], "2.13.4.1"),
        (["2.0.0", "2.0.0-rc.1"], "2.0.0"),
        (["2.0.0-rc.10", "2.0.0-rc.2"], "2.0.0-rc.10"),
        (["2.0.0rc1", "2.0.0b2"], "2.0.0rc1"),
        (["2.0.0-rc.1", "1.9.9"], "2.0.0-rc.1"),
        (
            ["0.0.0-20220314234659-1baeb1ce4c0b", "0.0.0-20210220033148-5ea612d1eb83"],
            "0.0.0-20220314234659-1baeb1ce4c0b",
        ),
        (["32.0.0-android", "31.0-android"], "32.0.0-android"),
        (["latest", "latest"], "latest"),
    ] {
        for [a, b] in [fixes, [fixes[1], fixes[0]]] {
            assert_eq!(fix_said(&[Some(a), Some(b)]), format!("fixed in {highest}"), "{a} {b}");
        }
    }
}

#[test]
fn versions_that_cannot_be_ranked_name_none() {
    for [a, b] in [["1.0.0.post1", "1.0.0"], ["5.3.0.RELEASE", "5.3"], ["latest", "1.0"]] {
        assert_eq!(fix_said(&[Some(a), Some(b)]), "several fixed versions", "{a} {b}");
    }
}

#[test]
fn an_alert_without_a_fix_leaves_the_package_without_one() {
    assert_eq!(fix_said(&[Some("3.0.14"), None]), "no fixed version");
    assert_eq!(fix_said(&[None, Some("3.0.14")]), "no fixed version");
    assert_eq!(fix_said(&[None, None]), "no fixed version");
}
