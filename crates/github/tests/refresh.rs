use atalaya_core::{Ci, Item, Kind, Review, Severity, Snapshot, iso, oldest_shown};
use atalaya_github::{Fault, Pick, Saved, Source, fetch, list, refresh};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

const NOW: i64 = 1_797_979_578;

/// Answers each question by the first words it holds, and remembers what was asked.
#[derive(Default)]
struct Fake {
    answers: Vec<(&'static str, Result<Value, Fault>)>,
    asked: Mutex<Vec<String>>,
}

impl Fake {
    fn says(self, about: &'static str, answer: Value) -> Self {
        self.set(about, Ok(answer))
    }

    fn fails(self, about: &'static str, fault: Fault) -> Self {
        self.set(about, Err(fault))
    }

    fn set(mut self, about: &'static str, answer: Result<Value, Fault>) -> Self {
        match self.answers.iter_mut().find(|(a, _)| *a == about) {
            Some(old) => old.1 = answer,
            None => self.answers.push((about, answer)),
        }
        self
    }

    fn answer(&self, question: &str) -> Result<Value, Fault> {
        self.asked.lock().unwrap().push(question.into());
        let found = self.answers.iter().find(|(about, _)| question.contains(about));
        found.map(|(_, answer)| answer.clone()).unwrap_or_else(|| panic!("asked {question}"))
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

impl Source for Fake {
    fn graphql(&self, query: &str) -> Result<Value, Fault> {
        self.answer(query)
    }
    fn rest(&self, path: &str) -> Result<String, Fault> {
        self.answer(path).map(|v| v.as_str().map_or_else(|| v.to_string(), String::from))
    }
    fn picture(&self, _: &str) -> Result<Vec<u8>, Fault> {
        unreachable!()
    }
}

fn picks() -> Vec<Pick> {
    vec![Pick { owner: "me".into(), repos: vec!["app".into()] }]
}

fn pull(number: usize, updated: i64, closed: Option<i64>, by: &str) -> Value {
    json!({
        "number": number, "title": format!("PR {number}"), "body": "- [ ] left\n![a](https://x.y/a.png)",
        "createdAt": iso(NOW - 90_000), "updatedAt": iso(updated), "closedAt": closed.map(iso),
        "mergedAt": closed.map(iso), "additions": 3, "deletions": 2, "author": {"login": by, "__typename": "User"},
        "files": {"nodes": [{"path": "a.rs"}]}, "labels": {"nodes": []},
    })
}

fn page(field: &str, nodes: Vec<Value>) -> Value {
    json!({"repository": {field: {"pageInfo": {"hasNextPage": false}, "nodes": nodes}}})
}

fn pulse(head: &str, pulls: i64, open: Vec<Value>) -> Value {
    json!({
        "rateLimit": {"remaining": 4990, "resetAt": iso(NOW + 60)},
        "viewer": {"login": "me", "repositories": {"nodes": [{"nameWithOwner": "me/new", "createdAt": iso(NOW)}]}},
        "r0": {
            "defaultBranchRef": {"name": "main", "target": {"oid": head, "statusCheckRollup": {"state": "SUCCESS"}}},
            "latestRelease": {"tagName": "v1", "publishedAt": iso(NOW - 50_000)},
            "lastIssue": {"nodes": []}, "issues": {"totalCount": 0},
            "lastPull": {"nodes": [{"updatedAt": iso(pulls)}]},
            "viewerPermission": "ADMIN", "hasVulnerabilityAlertsEnabled": true, "vulnerabilityAlerts": {"nodes": []},
            "pullRequests": {"totalCount": open.len(), "nodes": open},
        },
    })
}

fn checks(number: usize, state: &str, count: &str) -> Value {
    checks_with_review(number, state, count, false, Value::Null, json!([]))
}

fn checks_with_review(
    number: usize,
    state: &str,
    count: &str,
    draft: bool,
    decision: Value,
    reviewers: Value,
) -> Value {
    json!({
        "number": number, "isDraft": draft, "mergeable": "MERGEABLE",
        "reviewDecision": decision,
        "reviewRequests": {"nodes": reviewers},
        "statusCheckRollup": {"state": state, "contexts": {
            "checkRunCountsByState": [{"state": count, "count": 1}], "statusContextCountsByState": [],
        }},
    })
}

/// A repo with an open PR and one commit, read from nothing.
fn first() -> (Fake, Saved) {
    let history = json!({"repository": {"defaultBranchRef": {"target": {"history": {
        "pageInfo": {"hasNextPage": false},
        "nodes": [{"oid": "aaaaaaa1", "messageHeadline": "feat: one", "committedDate": iso(NOW - 40_000), "author": {"name": "Me", "user": {"login": "me"}}}],
    }}}}});
    let release = json!({"tagName": "v1", "name": "", "publishedAt": iso(NOW - 50_000), "isDraft": false, "author": {"login": "robot", "__typename": "Bot"}});
    let fake = Fake::default()
        .says("rateLimit", pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]))
        .says(
            "pullRequests(states:OPEN",
            page("pullRequests", vec![pull(1, NOW - 100, None, "you")]),
        )
        .says("pullRequests(first:40", page("pullRequests", vec![pull(1, NOW - 100, None, "you")]))
        .says("issues(", page("issues", vec![]))
        .says("history(", history)
        .says("releases(", page("releases", vec![release]))
        .says("compare(headRef", json!({"repository": {"ref": {"compare": {"aheadBy": 1}}}}))
        .says("search(", json!({"recent": {"nodes": []}, "open": {"nodes": []}}));
    let mut saved = Saved { me: "me".into(), ..Saved::new(NOW) };
    saved.arrange(&picks());
    let mut seen = vec![];
    let mut step = |board: &Snapshot, left| seen.push((board.spaces[0].repos[0].items.len(), left));
    let report = refresh(&fake, &mut saved, NOW, &mut step).unwrap();
    assert_eq!(seen, [(3, 0)], "a repo shows as soon as it is read");
    assert!(report.changed && report.failed.is_empty(), "{report:?}");
    assert_eq!(report.created, [("me/new".to_string(), NOW)]);
    fake.asked();
    (fake, saved)
}

fn find<'a>(saved: &'a Saved, kind: Kind, id: &str) -> &'a Item {
    saved.board.spaces[0].repos[0].items.iter().find(|i| i.kind == kind && i.id == id).unwrap()
}

#[test]
fn a_new_repo_is_read_whole() {
    let (_, saved) = first();
    let repo = &saved.board.spaces[0].repos[0];
    let pr = find(&saved, Kind::Pr, "1");
    assert_eq!((pr.ci, pr.by.as_deref()), (Some(Ci::Success), Some("you")));
    assert_eq!((pr.images, pr.unchecked, pr.size, pr.files.len()), (1, 1, 5, 1));
    assert_eq!(repo.ready, ["1"]);
    assert!(!repo.unread);
    assert_eq!(find(&saved, Kind::Release, "v1").by.as_deref(), Some("robot[bot]"));
    assert_eq!((repo.ahead, repo.last_commit), (1, Some(NOW - 40_000)));
    // A feature waits since a release with no usual time to the next.
    assert!(repo.release_pending);
}

#[test]
fn nothing_new_costs_one_question() {
    let (fake, mut saved) = first();
    let before = saved.board.clone();
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(!report.changed);
    assert_eq!(fake.asked().len(), 1);
    assert_eq!(saved.board.spaces, before.spaces);
    assert_eq!(saved.board.now, NOW + 60);
}

#[test]
fn ci_changes_without_reading_the_pr_again() {
    let (fake, mut saved) = first();
    let fake = fake
        .says("rateLimit", pulse("aaaaaaa1", NOW - 100, vec![checks(1, "FAILURE", "CANCELLED")]));
    assert!(refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap().changed);
    assert_eq!(fake.asked().len(), 1);
    assert_eq!(find(&saved, Kind::Pr, "1").ci, Some(Ci::Cancelled));
    assert!(saved.board.spaces[0].repos[0].ready.is_empty());
}

#[test]
fn a_cancelled_run_on_main_is_told_from_a_failure() {
    for (count, cancelled) in [("CANCELLED", true), ("FAILURE", false)] {
        let (fake, mut saved) = first();
        let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
        answer["r0"]["defaultBranchRef"]["target"]["statusCheckRollup"] =
            checks(0, "FAILURE", count)["statusCheckRollup"].take();
        let fake = fake.says("rateLimit", answer);
        refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
        let repo = &saved.board.spaces[0].repos[0];
        assert_eq!((repo.main_failing, repo.main_cancelled), (true, cancelled));
        assert!(fake.asked()[0].contains("statusCheckRollup{state contexts(first:1)"));
    }
}

#[test]
fn a_first_reading_cut_halfway_is_remembered_until_one_is_whole() {
    let (fake, done) = first();
    assert!(!done.marks["me/app"].halfway);
    let down = || Fault::Other("down".into());
    let mut saved = Saved { me: "me".into(), ..Saved::new(NOW) };
    saved.arrange(&picks());
    let fake = fake.fails("compare(headRef", down());
    let mut halfway = |fake: &Fake| {
        let report = refresh(fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
        (report.failed.len(), saved.marks["me/app"].halfway)
    };
    assert_eq!([halfway(&fake), halfway(&fake)], [(1, true); 2]);
    let fake =
        fake.says("compare(headRef", json!({"repository": {"ref": {"compare": {"aheadBy": 1}}}}));
    assert_eq!(halfway(&fake), (0, false));
    let moved = pulse("aaaaaaa1", NOW, vec![checks(1, "SUCCESS", "SUCCESS")]);
    let fake = fake.fails("pullRequests(first:40", down()).says("rateLimit", moved);
    assert_eq!(halfway(&fake), (1, false), "a later fault does not make it new again");
}

#[test]
fn alerts_that_may_not_be_seen_are_not_none() {
    let hidden = |field: &str, value: Value| {
        let (fake, mut saved) = first();
        let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
        answer["r0"][field] = value;
        let fake = fake.says("rateLimit", answer);
        refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
        saved.board.spaces[0].repos[0].alerts_hidden
    };
    assert!(!hidden("viewerPermission", json!("WRITE")));
    assert!(hidden("viewerPermission", json!("READ")));
    assert!(hidden("viewerPermission", Value::Null));
    assert!(hidden("vulnerabilityAlerts", Value::Null));
    assert!(hidden("hasVulnerabilityAlertsEnabled", Value::Null));
    let seen = json!({"nodes": [{"securityAdvisory": {"summary": "x"}, "securityVulnerability":
        {"severity": "HIGH", "package": {"name": "p"}, "firstPatchedVersion": null}}]});
    assert!(!hidden("vulnerabilityAlerts", seen));
}

#[test]
fn a_merge_brings_its_older_commits() {
    let (fake, mut saved) = first();
    let one = |sha: &str, at: i64| json!({"sha": sha, "commit": {"message": "fix: two\n\nWhy", "committer": {"date": iso(at)}, "author": {"name": "Me"}}, "author": {"login": "me"}});
    let fake = fake
        .says("rateLimit", pulse("bbbbbbb2", NOW + 50, vec![]))
        .says("pullRequests(first:40", page("pullRequests", vec![pull(1, NOW + 50, Some(NOW + 50), "you")]))
        .says("compare/aaaaaaa1...bbbbbbb2", json!({"status": "ahead", "total_commits": 2, "commits": [one("ccccccc3", NOW - 80_000), one("bbbbbbb2", NOW + 50)]}));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(
        !fake.asked().iter().any(|q| q.contains("history(") || q.contains("states:OPEN,first:40"))
    );
    let pr = find(&saved, Kind::Pr, "1");
    assert!(pr.merged && pr.ci.is_none() && pr.closed == Some(NOW + 50));
    assert_eq!(find(&saved, Kind::Commit, "ccccccc").title, "fix: two");
}

#[test]
fn a_forced_push_reads_the_history_again() {
    let (fake, mut saved) = first();
    let fake = fake
        .says("rateLimit", pulse("ddddddd4", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]))
        .fails("compare/aaaaaaa1", Fault::Gone)
        .says("history(", json!({"repository": {"defaultBranchRef": {"target": {"history": {"pageInfo": {"hasNextPage": false}, "nodes": [{"oid": "ddddddd4", "messageHeadline": "feat: again", "committedDate": iso(NOW), "author": {"name": "Me", "user": null}}]}}}}}));
    assert!(refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap().failed.is_empty());
    let commits = saved.board.spaces[0].repos[0].items.iter().filter(|i| i.kind == Kind::Commit);
    assert_eq!(commits.map(|c| c.id.as_str()).collect::<Vec<_>>(), ["ddddddd"]);
}

#[test]
fn a_history_cut_halfway_is_read_whole_the_next_time() {
    let (mut fake, _) = first();
    let page = |at: i64, more: bool| {
        json!({"repository": {"defaultBranchRef": {"target": {"history": {
            "pageInfo": {"hasNextPage": more, "endCursor": "p2"},
            "nodes": [{"oid": format!("{at}"), "messageHeadline": "feat: one", "committedDate": iso(at), "author": {"name": "Me", "user": null}}],
        }}}}})
    };
    // Ahead of the first page, whose question it also holds.
    fake.answers.insert(0, ("after:\"p2\"", Err(Fault::Offline)));
    let fake = fake.says("history(", page(NOW - 40_000, true));
    let mut saved = Saved { me: "me".into(), ..Saved::new(NOW) };
    saved.arrange(&picks());
    let from = |fake: &Fake| {
        let first = fake.asked().into_iter().find(|q| q.contains("history(")).unwrap();
        first.split("since:").nth(1).unwrap()[..22].to_string()
    };
    assert_eq!(refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap().failed.len(), 1);
    let cut = from(&fake);
    let fake = fake.says("after:\"p2\"", page(NOW - 30 * 86_400, false));
    assert!(refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap().failed.is_empty());
    assert_eq!(from(&fake), cut, "the older half is asked for again");
}

/// Refreshes with an answer that must fail, and checks nothing was lost or taken as known.
fn fails_and_keeps(fake: &Fake, saved: &mut Saved) {
    let before = saved.clone();
    let report = refresh(fake, saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert_eq!(report.failed.len(), 1);
    assert_eq!(saved.board.spaces, before.board.spaces);
    assert_eq!(saved.marks, before.marks);
}

#[test]
fn an_answer_in_part_is_not_an_empty_one() {
    let (fake, mut saved) = first();
    let fake = fake
        .says("rateLimit", pulse("aaaaaaa1", NOW + 50, vec![checks(1, "SUCCESS", "SUCCESS")]))
        .says("pullRequests(first:40", json!({"repository": {"pullRequests": null}}));
    fails_and_keeps(&fake, &mut saved);

    let (fake, mut saved) = first();
    let fake = fake
        .says("rateLimit", pulse("ddddddd4", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]))
        .fails("compare/aaaaaaa1", Fault::Gone)
        .says("history(", json!({"repository": null}));
    fails_and_keeps(&fake, &mut saved);
}

/// The first question about it since the last look.
fn question(fake: &Fake, about: &str) -> String {
    fake.asked().into_iter().find(|q| q.contains(about)).unwrap_or_else(|| panic!("no {about}"))
}

#[test]
fn without_a_comparison_the_history_is_read_whole() {
    for fault in [Fault::Gone, Fault::Sso, Fault::Other("gh: HTTP 502".into())] {
        let (fake, mut saved) = first();
        let fake = fake
            .says("rateLimit", pulse("ddddddd4", NOW - 100, vec![checks(1, "FAILURE", "FAILURE")]))
            .fails("compare/aaaaaaa1", fault);
        let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
        assert!(report.failed.is_empty());
        assert_eq!(find(&saved, Kind::Pr, "1").ci, Some(Ci::Failure));
        // A merge may have brought commits from long ago.
        assert!(question(&fake, "history(").contains(&iso(oldest_shown(NOW))));
        // Said once: the next one starts from the new head.
        refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
        assert_eq!(fake.asked().len(), 1);
    }
}

#[test]
fn an_older_release_brings_what_waited_since_then() {
    let (fake, mut saved) = first();
    let released = iso(NOW - 150 * 86_400);
    let mut back = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    back["r0"]["latestRelease"] = json!({"tagName": "v0", "publishedAt": released});
    let fake = fake.says("rateLimit", back);
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(question(&fake, "history(").contains(&released));
    refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    assert_eq!(fake.asked().len(), 1);
}

#[test]
fn a_count_that_fails_is_asked_again_without_holding_the_rest() {
    let (fake, mut saved) = first();
    let count = |n: usize| json!({"repository": {"ref": {"compare": {"aheadBy": n}}}});
    let mut new = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "FAILURE", "FAILURE")]);
    new["r0"]["latestRelease"]["tagName"] = json!("v2");
    let fake =
        fake.says("rateLimit", new).says("compare(headRef", json!({"repository": "a stumble"}));
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert_eq!(report.failed, [("me/app".to_string(), Fault::Other("a stumble".into()))]);
    assert_eq!(find(&saved, Kind::Pr, "1").ci, Some(Ci::Failure));
    let fake = fake.says("compare(headRef", count(7));
    assert!(refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap().failed.is_empty());
    assert_eq!(saved.board.spaces[0].repos[0].ahead, 7);
}

#[test]
fn a_repo_made_again_starts_empty() {
    let (fake, mut saved) = first();
    let mut empty = pulse("", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    empty["r0"]["defaultBranchRef"] = Value::Null;
    empty["r0"]["latestRelease"] = Value::Null;
    let fake = fake.says("rateLimit", empty);
    assert!(refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap().failed.is_empty());
    let repo = &saved.board.spaces[0].repos[0];
    assert!(repo.items.iter().all(|i| i.kind != Kind::Commit));
}

#[test]
fn a_repo_that_is_gone_does_not_stop_the_others() {
    let (fake, mut saved) = first();
    let mut chosen = picks();
    chosen[0].repos.push("gone".into());
    chosen.push(Pick { owner: "team".into(), repos: vec!["web".into()] });
    saved.arrange(&chosen);
    let mut three = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    three["r2"] = json!("not for you");
    let fake = fake.says("rateLimit", three);
    let report = refresh(&fake, &mut saved, NOW + 3600, &mut |_, _| {}).unwrap();
    assert!(report.failed.contains(&("me/gone".to_string(), Fault::Gone)));
    let kept_out = Fault::Other("not for you".into());
    assert!(report.failed.contains(&("team/web".to_string(), kept_out)));
    let search = question(&fake, "search(");
    assert!(search.contains("-repo:team/web") && !search.contains("-user:team"));
}

#[test]
fn a_saml_blocked_repo_fails_with_sso_without_blocking_the_rest() {
    let (fake, mut saved) = first();
    let mut chosen = picks();
    chosen.push(Pick { owner: "acme".into(), repos: vec!["api".into(), "docs".into()] });
    saved.arrange(&chosen);
    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    answer["r1"] = json!(
        "Resource protected by organization SAML enforcement. You must grant your OAuth token access to this organization."
    );
    answer["r2"] = json!("timeout");
    let fake = fake.says("rateLimit", answer);
    let report = refresh(&fake, &mut saved, NOW + 3600, &mut |_, _| {}).unwrap();
    assert!(report.failed.contains(&("acme/api".to_string(), Fault::Sso)));
    assert!(report.failed.contains(&("acme/docs".to_string(), Fault::Other("timeout".into()))));
    assert_eq!(find(&saved, Kind::Pr, "1").ci, Some(Ci::Success));
    let search = question(&fake, "search(");
    assert!(search.contains("-repo:acme/api") && !search.contains("-user:acme"));
}

#[test]
fn an_old_release_still_brings_all_that_waits_and_the_usual_time() {
    let (fake, _) = first();
    let day = 86_400;
    let mut old = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    let released = NOW - 150 * day;
    old["r0"]["latestRelease"]["publishedAt"] = json!(iso(released));
    let release = |tag: &str, days: i64| json!({"tagName": tag, "name": "", "publishedAt": iso(NOW - days * day), "isDraft": false, "author": null});
    let mut newer = page("releases", vec![release("v3", 40), release("v2", 70)]);
    newer["repository"]["releases"]["pageInfo"] = json!({"hasNextPage": true, "endCursor": "p2"});
    let mut fake = fake.says("rateLimit", old).says("releases(", newer);
    fake.answers.insert(0, ("after:\"p2\"", Ok(page("releases", vec![release("v1", 100)]))));
    let mut saved = Saved { me: "me".into(), ..Saved::new(NOW) };
    saved.arrange(&picks());
    refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    let asked = fake.asked();
    assert!(asked.iter().any(|q| q.contains("history(") && q.contains(&iso(released))));
    find(&saved, Kind::Release, "v1");
}

#[test]
fn the_checks_of_every_open_pr_are_read() {
    let (fake, mut saved) = first();
    let mut many = pulse("aaaaaaa1", NOW - 100, vec![checks(2, "SUCCESS", "SUCCESS")]);
    many["r0"]["pullRequests"]["totalCount"] = json!(31);
    let mut fake = fake.says("rateLimit", many);
    let all = page("pullRequests", vec![checks(1, "FAILURE", "FAILURE")]);
    fake.answers.insert(0, ("pullRequests(states:OPEN,first:100)", Ok(all)));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert_eq!(find(&saved, Kind::Pr, "1").ci, Some(Ci::Failure));
}

#[test]
fn many_open_prs_still_cost_one_question() {
    let (fake, mut saved) = first();
    let one = find(&saved, Kind::Pr, "1").clone();
    let more = (2..=40).map(|n| Item { id: n.to_string(), ..one.clone() });
    saved.board.spaces[0].repos[0].items.extend(more);
    let open = (1..=40).map(|n| checks(n, "FAILURE", "FAILURE")).collect();
    let fake = fake.says("rateLimit", pulse("aaaaaaa1", NOW - 100, open));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    let asked = fake.asked();
    assert!(asked.len() == 1 && asked[0].contains("pullRequests(states:OPEN,first:40,"));
    assert_eq!(find(&saved, Kind::Pr, "40").ci, Some(Ci::Failure));
}

#[test]
fn a_repo_that_leaves_has_its_collaborations_read_at_once() {
    let (fake, mut saved) = first();
    assert!(saved.mine_at > 0);
    saved.arrange(&[Pick { owner: "me".into(), repos: vec![] }]);
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    question(&fake, "search(");
}

#[test]
fn the_session_of_another_account_changes_nothing() {
    let (fake, mut saved) = first();
    let before = saved.clone();
    let mut other = pulse("bbbbbbb2", NOW, vec![]);
    other["viewer"]["login"] = json!("somebody");
    let fake = fake.says("rateLimit", other);
    let fault = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap_err();
    assert_eq!(fault, Fault::Switched("somebody".into()));
    assert!(saved == before && fake.asked().len() == 1);
}

#[test]
fn a_pr_that_left_without_a_trace_leaves_the_board() {
    let (fake, mut saved) = first();
    let fake = fake
        .says("rateLimit", pulse("aaaaaaa1", NOW - 100, vec![]))
        .says("pullRequests(states:OPEN", page("pullRequests", vec![]));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(saved.board.spaces[0].repos[0].items.iter().all(|i| i.kind != Kind::Pr));
}

#[test]
fn a_repo_that_fails_keeps_what_it_had_and_is_tried_again() {
    let (fake, mut saved) = first();
    let fake = fake
        .says("rateLimit", pulse("aaaaaaa1", NOW + 50, vec![checks(1, "SUCCESS", "SUCCESS")]))
        .fails("pullRequests(first:40", Fault::Offline);
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert_eq!(report.failed, [("me/app".to_string(), Fault::Offline)]);
    assert_eq!(find(&saved, Kind::Pr, "1").title, "PR 1");
    let fake = fake
        .says(
            "pullRequests(first:40",
            page(
                "pullRequests",
                vec![pull(1, NOW + 50, None, "you"), pull(2, NOW + 50, None, "me")],
            ),
        )
        .says(
            "pullRequests(states:OPEN",
            page("pullRequests", vec![pull(1, NOW + 50, None, "you")]),
        );
    refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    assert!(fake.asked().iter().any(|q| q.contains("pullRequests(first:40")));
}

/// A repo where nothing happens.
fn nothing() -> Value {
    json!({
        "viewerPermission": "ADMIN", "issues": {"totalCount": 0},
        "pullRequests": {"totalCount": 0, "nodes": []},
    })
}

/// A board of 25 quiet repos never read, which takes three questions.
fn many() -> (Fake, Saved) {
    quiet(25)
}

fn quiet(count: usize) -> (Fake, Saved) {
    let mut answer = pulse("", NOW, vec![]);
    for n in 0..count {
        answer[format!("r{n}")] = nothing();
    }
    let fake = Fake::default()
        .says("rateLimit", answer)
        .says("pullRequests(states:OPEN", page("pullRequests", vec![]))
        .says("issues(", page("issues", vec![]))
        .says("search(", json!({"recent": {"nodes": []}, "open": {"nodes": []}}));
    let mut saved = Saved { me: "me".into(), ..Saved::new(NOW) };
    let repos = (0..count).map(|n| format!("repo{n}")).collect();
    saved.arrange(&[Pick { owner: "me".into(), repos }]);
    (fake, saved)
}

fn pulses(fake: &Fake) -> usize {
    fake.asked().iter().filter(|q| q.contains("rateLimit")).count()
}

#[test]
fn many_repos_are_asked_about_a_few_at_a_time() {
    let (fake, mut saved) = many();
    let report = refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    assert!(saved.marks.len() == 25 && saved.marks.values().all(|m| m.whole));
    assert_eq!(pulses(&fake), 3);
}

#[test]
fn a_repo_that_breaks_the_question_does_not_stop_the_others() {
    for fault in [Fault::Other("gh: HTTP 502".into()), Fault::Sso] {
        let (mut fake, mut saved) = many();
        fake.answers.insert(0, ("name:\"repo13\"", Err(fault.clone())));
        let report = refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
        assert_eq!(report.failed, [("me/repo13".to_string(), fault)]);
        assert_eq!(saved.marks.values().filter(|m| m.whole).count(), 24);
        // The next time it is asked about last and alone.
        fake.asked();
        refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
        assert_eq!(pulses(&fake), 4);
    }
}

#[test]
fn a_fault_of_the_session_stops_at_once() {
    for fault in [Fault::LoggedOut, Fault::Limited, Fault::Offline] {
        let (mut fake, mut saved) = many();
        let before = saved.clone();
        fake.answers.insert(0, ("name:\"repo13\"", Err(fault.clone())));
        assert_eq!(refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap_err(), fault);
        assert_eq!(pulses(&fake), 2);
        assert!(saved == before);
    }
}

#[test]
fn another_account_halfway_stops_at_once() {
    let (mut fake, mut saved) = many();
    let before = saved.clone();
    let mut other = fake.answers[0].1.clone().unwrap();
    other["viewer"]["login"] = "bea".into();
    fake.answers.insert(0, ("name:\"repo13\"", Ok(other)));
    let fault = refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap_err();
    assert_eq!(fault, Fault::Switched("bea".into()));
    assert!(saved == before);
}

#[test]
fn when_github_is_down_the_repos_are_not_asked_about_one_by_one() {
    let (_, mut saved) = many();
    let fault = Fault::Other("gh: HTTP 502".into());
    let fake = Fake::default().fails("rateLimit", fault.clone());
    assert_eq!(refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap_err(), fault);
    assert_eq!(pulses(&fake), 2);
}

#[test]
fn when_no_repo_is_answered_the_asking_ends_soon_and_nothing_is_up_to_date() {
    let (mut fake, mut saved) = many();
    let before = saved.clone();
    let fault = Fault::Other("gh: HTTP 502".into());
    fake.answers.insert(0, (":repository(owner", Err(fault.clone())));
    assert_eq!(refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap_err(), fault);
    assert!(saved.board == before.board && saved.marks == before.marks);
    // A chunk, who asks, five repos alone and one chunk more.
    assert_eq!(pulses(&fake), 8);
}

/// Makes GitHub give up on every question with one of these repos.
fn breaks(fake: &mut Fake, repos: &[usize]) {
    for n in repos {
        let fault = Fault::Other("gh: HTTP 502".into());
        fake.answers.insert(0, (format!("r{n}:repository").leak(), Err(fault)));
    }
}

#[test]
fn a_repo_that_failed_alone_does_not_break_the_question_again() {
    let (mut fake, mut saved) = many();
    breaks(&mut fake, &[13]);
    let mut asked = |fake: &Fake| {
        refresh(fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
        pulses(fake)
    };
    // Three chunks, who asks and ten repos alone. Then three chunks and the repo.
    assert_eq!([asked(&fake), asked(&fake)], [14, 4]);
    drop(fake.answers.remove(0));
    assert_eq!([asked(&fake), asked(&fake)], [4, 3]);
}

#[test]
fn repos_that_fail_do_not_keep_others_from_being_asked_about() {
    let (mut fake, mut saved) = many();
    breaks(&mut fake, &[0, 1, 2, 3, 4, 20]);
    for n in 0..2 {
        refresh(&fake, &mut saved, NOW + n, &mut |_, _| {}).unwrap();
    }
    assert_eq!(saved.marks.values().filter(|m| m.whole).count(), 19);
    // The last of many that failed is asked about too once it is well.
    drop(fake.answers.remove(0));
    breaks(&mut fake, &[5, 6]);
    for n in 2..5 {
        refresh(&fake, &mut saved, NOW + n, &mut |_, _| {}).unwrap();
    }
    assert!(saved.marks["me/repo20"].whole);
}

#[test]
fn a_repo_left_out_of_an_answer_is_asked_about_alone() {
    let (mut fake, mut saved) = many();
    let mut answer = fake.answers[0].1.clone().unwrap();
    answer["r7"] = "a timeout".into();
    fake.answers.insert(0, ("r6:repository", Ok(answer)));
    let report = refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    assert_eq!(pulses(&fake), 4);
}

#[test]
fn few_repos_left_out_of_every_answer_are_asked_about_alone() {
    let (mut fake, mut saved) = many();
    for n in 0..7 {
        fake.answers[0].1.as_mut().unwrap()[format!("r{n}")] = "not allowed".into();
    }
    for n in 0..3 {
        let report = refresh(&fake, &mut saved, NOW + n, &mut |_, _| {}).unwrap();
        assert_eq!(report.failed.len(), 7);
        // Two or three chunks with the rest of the repos, and five alone.
        assert!(pulses(&fake) <= 8);
    }
}

#[test]
fn an_answer_without_the_quota_keeps_the_last_one() {
    let (mut fake, mut saved) = many();
    let mut answer = fake.answers[0].1.clone().unwrap();
    answer["rateLimit"] = "a stumble".into();
    fake.answers.insert(0, ("r20:repository", Ok(answer)));
    let report = refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    assert_eq!((report.left, report.resets), (4990, NOW + 60));
}

#[test]
fn choosing_repos_keeps_what_the_others_had() {
    let (_, mut saved) = first();
    let mut chosen = picks();
    chosen[0].repos.insert(0, "other".into());
    chosen.push(Pick { owner: "team".into(), repos: vec!["web".into()] });
    assert!(saved.arrange(&chosen));
    assert!(!saved.arrange(&chosen));
    let names: Vec<_> =
        saved.board.spaces.iter().map(|s| (s.name.as_str(), s.repos.len())).collect();
    assert_eq!(names, [("Personal", 2), ("team", 1)]);
    assert!(!saved.board.spaces[0].repos[1].items.is_empty());
    saved.arrange(&[Pick { owner: "me".into(), repos: vec!["other".into()] }]);
    assert!(saved.marks.is_empty(), "a repo that comes back is read whole");
}

#[test]
fn a_text_brings_comments_changes_and_the_failure() {
    let said = |body: &str| json!({"author": {"login": "you", "__typename": "User"}, "body": body, "bodyHTML": "", "createdAt": iso(NOW)});
    let reviewed = |body: &str| json!({"author": {"login": "rev", "__typename": "User"}, "body": body, "bodyHTML": "", "submittedAt": iso(NOW)});
    let fake = Fake::default()
        .says("it:pullRequest", json!({"repository": {"it": {
            "author": {"login": "me"}, "body": "Text", "bodyHTML": "", "updatedAt": iso(NOW), "additions": 1, "deletions": 0,
            "comments": {"nodes": [said("Nice"), said("  ")]},
            "reviews": {"nodes": [reviewed("LGTM")]},
            "reviewThreads": {"nodes": [
                {"path": "a.rs", "isResolved": false, "isOutdated": false, "comments": {"nodes": [said("Here")]}},
                {"path": "b.rs", "isResolved": true, "isOutdated": true, "comments": {"nodes": [said("Old")]}},
                {"path": "c.rs", "comments": {"nodes": [said("Legacy")]}}
            ]},
            "statusCheckRollup": {"contexts": {"nodes": [{"name": "test", "conclusion": "FAILURE", "databaseId": 7, "annotations": {"nodes": []}}]}},
        }}}))
        .says("/pulls/1/files", json!([{"filename": "a.rs", "additions": 1, "deletions": 0, "patch": "+a"}]))
        .says("/actions/jobs/7/logs", json!("one\n##[error]two"));
    let (_, saved) = first();
    let (detail, _) = fetch(&fake, "me", "app", find(&saved, Kind::Pr, "1"), NOW + 9).unwrap();
    assert_eq!((detail.author.as_str(), detail.as_of), ("me", NOW));
    let comments: Vec<_> = detail
        .comments
        .iter()
        .map(|c| (c.body.as_str(), c.path.as_deref(), c.resolved, c.outdated))
        .collect();
    assert_eq!(
        comments,
        [
            ("Nice", None, None, None),
            ("LGTM", None, None, None),
            ("Here", Some("a.rs"), Some(false), Some(false)),
            ("Old", Some("b.rs"), Some(true), Some(true)),
            ("Legacy", Some("c.rs"), Some(false), Some(false)),
        ]
    );
    assert_eq!(detail.failures[0].notes, ["one\n##[error]two"]);
    assert_eq!(detail.files[0].patch, "+a");
    let asked = fake.asked().remove(0);
    assert!(
        asked.contains("reviews(last:")
            && asked.contains("reviewThreads(last:")
            && asked.contains("isResolved")
            && asked.contains("isOutdated")
    );
    // It would take the place of the text that was stored.
    let fake = fake.says("release(", json!({"repository": {"release": null}}));
    let release = find(&saved, Kind::Release, "v1");
    assert_eq!(fetch(&fake, "me", "app", release, NOW).unwrap_err(), Fault::Gone);
}

#[test]
fn the_list_has_every_owner_and_page() {
    let repo = |name: &str| json!({"name": name, "isPrivate": true, "isArchived": false, "isFork": false, "pushedAt": iso(NOW), "createdAt": iso(NOW)});
    let orgs = |login: &str, more: bool| json!({"viewer": {"login": "me", "organizations": {"pageInfo": {"hasNextPage": more, "endCursor": "o2"}, "nodes": [{"login": login}]}}});
    let fake = Fake::default()
        .says("after:\"o2\"", orgs("club", false))
        .says("{viewer{", orgs("team", true))
        .says("\"club\"", json!({"repositoryOwner": {"repositories": {"pageInfo": {"hasNextPage": false}, "nodes": [repo("kit")]}}}))
        .says("after:\"p2\"", json!({"repositoryOwner": {"repositories": {"pageInfo": {"hasNextPage": false}, "nodes": [repo("old")]}}}))
        .says("\"me\"", json!({"repositoryOwner": {"repositories": {"pageInfo": {"hasNextPage": true, "endCursor": "p2"}, "nodes": [repo("app")]}}}))
        .says("\"team\"", json!({"repositoryOwner": {"repositories": {"pageInfo": {"hasNextPage": false}, "nodes": [repo("web")]}}}));
    let (me, all) = list(&fake).unwrap();
    assert_eq!(me, "me");
    let names: Vec<_> = all.iter().map(|r| (r.owner.as_str(), r.name.as_str())).collect();
    assert_eq!(names, [("me", "app"), ("me", "old"), ("team", "web"), ("club", "kit")]);
    // A later page of organizations that does not come keeps what was found.
    let fake = fake.fails("after:\"o2\"", Fault::Offline);
    assert_eq!(list(&fake).unwrap().1.len(), 3);
    let fake = fake.says("after:\"o2\"", json!({"viewer": "a stumble"}));
    assert_eq!(list(&fake).unwrap().1.len(), 3);
    // Taken as empty, the first run would start with no repos and never say why.
    let fake = fake.says("\"me\"", json!({"repositoryOwner": "a stumble"}));
    assert_eq!(list(&fake), Err(Fault::Other("a stumble".into())));
}

/// A page of the files of a PR, and whether there are more.
fn file_page(names: std::ops::Range<usize>, more: bool) -> Value {
    let end = names.end;
    let nodes: Vec<_> = names.map(|n| json!({"path": format!("{n}.rs")})).collect();
    json!({"repository": {"pullRequest": {"files": {
        "pageInfo": {"hasNextPage": more, "endCursor": format!("f{end}")}, "nodes": nodes,
    }}}})
}

/// As the list of PRs has it, with its first page of files.
fn large_pull() -> Value {
    let mut pull = pull(2, NOW - 100, None, "you");
    pull["files"] = file_page(0..100, true)["repository"]["pullRequest"]["files"].clone();
    pull
}

/// A repo with an open PR that touches only `150.rs`, and one that touches more than a page.
fn large() -> (Fake, Saved) {
    let (fake, _) = first();
    let mut small = pull(1, NOW - 100, None, "you");
    small["files"] = json!({"nodes": [{"path": "150.rs"}]});
    let large = large_pull();
    let mut closed = large.clone();
    closed["number"] = json!(3);
    closed["closedAt"] = json!(iso(NOW - 100));
    let open = vec![checks(1, "SUCCESS", "SUCCESS"), checks(2, "SUCCESS", "SUCCESS")];
    let fake = fake
        .says("rateLimit", pulse("aaaaaaa1", NOW - 100, open))
        .says("pullRequests(states:OPEN", page("pullRequests", vec![small.clone(), large.clone()]))
        .says("pullRequests(first:40", page("pullRequests", vec![small, large, closed]));
    let mut saved = Saved { me: "me".into(), ..Saved::new(NOW) };
    saved.arrange(&picks());
    (fake, saved)
}

#[test]
fn an_overlap_past_the_first_page_of_files_is_found() {
    let (fake, mut saved) = large();
    let fake = fake
        .says("after:\"f100\"", file_page(100..180, false))
        .says("pullRequest(number:2){files(first:100", file_page(0..100, true));
    let report = refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    assert_eq!(find(&saved, Kind::Pr, "2").files.len(), 180);
    let clashes = saved.board.spaces[0].repos[0].clashes();
    assert_eq!(clashes.iter().map(|c| &c.files[..]).collect::<Vec<_>>(), [["150.rs"]]);
    let pages = |fake: &Fake| fake.asked().iter().filter(|q| q.contains("pullRequest(")).count();
    assert_eq!(pages(&fake), 2, "each page is read once, and only of open PRs");
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert_eq!(pages(&fake), 0);
}

#[test]
fn files_that_cannot_be_read_do_not_hold_back_the_rest() {
    // What breaks one PR lets the others be read; what stops them all is not asked again.
    for (fault, asked, left) in
        [(Fault::Other("too slow".into()), 4, 1), (Fault::Sso, 4, 1), (Fault::Offline, 2, 2)]
    {
        let (mut fake, mut saved) = large();
        fake.answers.insert(0, ("number:2){files(first:100,after", Err(fault)));
        let mut other = large_pull();
        other["number"] = json!(4);
        let open = vec![checks(2, "SUCCESS", "SUCCESS"), checks(4, "SUCCESS", "SUCCESS")];
        let list = page("pullRequests", vec![large_pull(), other]);
        let fake = fake
            .says("rateLimit", pulse("aaaaaaa1", NOW - 100, open))
            .says("pullRequests(states:OPEN", list.clone())
            .says("pullRequests(first:40", list)
            .says("after:\"f100\"", file_page(100..180, false))
            .says("){files(first:100", file_page(0..100, true));
        let report = refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
        assert_eq!(report.failed.len(), 1);
        let count = |asked: &[String], about| asked.iter().filter(|q| q.contains(about)).count();
        assert_eq!(count(&fake.asked(), "pullRequest("), asked);
        assert!(!saved.board.spaces[0].repos[0].unread);
        assert_eq!(find(&saved, Kind::Commit, "aaaaaaa").title, "feat: one");

        let fake = fake.says("number:2){files(first:100,after", file_page(100..180, false));
        let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
        assert!(report.failed.is_empty(), "{report:?}");
        let again = fake.asked();
        assert_eq!(count(&again, "pullRequest("), 2 * left, "only what was left is read");
        assert_eq!(count(&again, "pullRequests(first:40"), 0);
        for id in ["2", "4"] {
            assert_eq!(find(&saved, Kind::Pr, id).files.len(), 180);
        }
    }
}

#[test]
fn files_known_before_stay_until_all_are_read_again() {
    let (fake, mut saved) = large();
    let fake = fake
        .says("after:\"f100\"", file_page(100..180, false))
        .says("pullRequest(number:2){files(first:100", file_page(0..100, true));
    refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    let mut open = vec![checks(1, "SUCCESS", "SUCCESS"), checks(2, "SUCCESS", "SUCCESS")];
    let fake = fake
        .says("rateLimit", pulse("aaaaaaa1", NOW, open.clone()))
        .fails("after:\"f100\"", Fault::Offline);
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert_eq!(report.failed.len(), 1);
    assert_eq!(saved.board.spaces[0].repos[0].clashes().len(), 1);

    // The PR gets smaller, and the other one leaves without a trace.
    open.remove(0);
    let fake = fake
        .says("rateLimit", pulse("aaaaaaa1", NOW, open))
        .says("pullRequests(states:OPEN", page("pullRequests", vec![large_pull()]))
        .says("after:\"f100\"", file_page(100..120, false));
    refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    assert_eq!(find(&saved, Kind::Pr, "2").files.len(), 120);
}

#[test]
fn a_board_stored_with_cut_files_gets_the_rest() {
    let (fake, mut saved) = large();
    let fake = fake
        .says("after:\"f100\"", file_page(100..180, false))
        .says("pullRequest(number:2){files(first:100", file_page(0..100, true));
    refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    let repo = &mut saved.board.spaces[0].repos[0];
    repo.items.iter_mut().for_each(|i| i.files.truncate(100));
    let mut stored = serde_json::to_value(&saved).unwrap();
    stored["marks"]["me/app"].as_object_mut().unwrap().remove("files");
    let mut saved: Saved = serde_json::from_value(stored).unwrap();
    fake.asked();
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert_eq!(find(&saved, Kind::Pr, "2").files.len(), 180);
    assert_eq!(fake.asked().len(), 3, "the PRs are not listed again");
}

#[test]
fn a_full_page_of_files_is_not_read_at_every_refresh() {
    let (fake, mut saved) = large();
    let fake = fake.says("pullRequest(number:2){files(first:100", file_page(0..100, false));
    refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    assert_eq!(find(&saved, Kind::Pr, "2").files.len(), 100);
    fake.asked();
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert_eq!(fake.asked().len(), 1);
}

#[test]
fn files_past_the_most_read_are_left_out() {
    let (fake, mut saved) = large();
    let fake = fake
        .fails("after:\"f500\"", Fault::Offline)
        .says("after:\"f400\"", file_page(400..500, true))
        .says("after:\"f300\"", file_page(300..400, true))
        .says("after:\"f200\"", file_page(200..300, true))
        .says("after:\"f100\"", file_page(100..200, true))
        .says("pullRequest(number:2){files(first:100", file_page(0..100, true));
    let report = refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    assert_eq!(find(&saved, Kind::Pr, "2").files.len(), 500);
}

#[test]
fn a_text_brings_the_files_past_the_first_page() {
    let (_, saved) = first();
    let read = |total: usize| {
        let files = |n| json!(vec![json!({"filename": "a.rs", "patch": "+a"}); n]);
        let fake = Fake::default()
            .says(
                "changedFiles",
                json!({"repository": {"it": {"updatedAt": iso(NOW), "changedFiles": total}}}),
            )
            .fails("&page=6", Fault::Offline)
            .says("&page=2", files(total.saturating_sub(100).min(100)))
            .says("/pulls/1/files", files(total.min(100)));
        let (detail, _) = fetch(&fake, "me", "app", find(&saved, Kind::Pr, "1"), NOW).unwrap();
        (detail.files.len(), detail.total_files, fake.asked().len() - 1)
    };
    assert_eq!(read(100), (100, Some(100), 1));
    assert_eq!(read(180), (180, Some(180), 2));
    assert_eq!(read(650), (500, Some(650), 5));
}

#[test]
fn a_page_of_files_that_fails_keeps_the_text() {
    let (_, saved) = first();
    let it = json!({"body": "Text", "updatedAt": iso(NOW), "changedFiles": 450});
    let fake = Fake::default()
        .says("changedFiles", json!({"repository": {"it": it}}))
        .fails("&page=2", Fault::Offline)
        .says("/pulls/1/files", json!(vec![json!({"filename": "a.rs", "patch": "+a"}); 100]));
    let (detail, _) = fetch(&fake, "me", "app", find(&saved, Kind::Pr, "1"), NOW).unwrap();
    assert_eq!((detail.body.as_str(), detail.files.len()), ("Text", 100));
    assert_eq!((detail.total_files, detail.as_of), (Some(450), 0), "it is read again");
}

/// Answers slowly enough for the questions to pile up, and keeps the most there were.
struct Slow(Fake, AtomicUsize, AtomicUsize);

impl Source for Slow {
    fn graphql(&self, query: &str) -> Result<Value, Fault> {
        self.2.fetch_max(self.1.fetch_add(1, SeqCst) + 1, SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let answer = self.0.graphql(query);
        self.1.fetch_sub(1, SeqCst);
        answer
    }
    fn rest(&self, _: &str) -> Result<String, Fault> {
        unreachable!()
    }
    fn picture(&self, _: &str) -> Result<Vec<u8>, Fault> {
        unreachable!()
    }
}

#[test]
fn the_list_asks_about_few_owners_at_once() {
    let orgs: Vec<_> = (0..12).map(|n| json!({"login": format!("org{n}")})).collect();
    let fake = Fake::default()
        .says("{viewer{", json!({"viewer": {"login": "me", "organizations": {"nodes": orgs}}}))
        .says("repositoryOwner", json!({"repositoryOwner": {"repositories": {"nodes": []}}}));
    let slow = Slow(fake, AtomicUsize::new(0), AtomicUsize::new(0));
    list(&slow).unwrap();
    assert_eq!(slow.0.asked().len(), 14);
    assert!(slow.2.load(SeqCst) <= 5, "{} at once", slow.2.load(SeqCst));
}

#[test]
fn review_signals_and_draft_are_parsed_from_pulse_without_extra_requests() {
    let (mut fake, mut saved) = first();
    let cases = [
        (false, "APPROVED", json!([{"requestedReviewer": {"login": "other"}}]), false),
        (true, "CHANGES_REQUESTED", json!([{"requestedReviewer": {"login": "Me"}}]), true),
        // A team, and a reviewer that may not be seen.
        (
            false,
            "REVIEW_REQUIRED",
            json!([{"requestedReviewer": {}}, {"requestedReviewer": null}]),
            false,
        ),
        (false, "", json!([]), false),
    ];
    for (draft, decision, reviewers, requested) in cases {
        let expected = match decision {
            "APPROVED" => Some(Review::Approved),
            "CHANGES_REQUESTED" => Some(Review::ChangesRequested),
            "REVIEW_REQUIRED" => Some(Review::ReviewRequired),
            _ => None,
        };
        let decision = json!(decision);
        let checks = checks_with_review(1, "SUCCESS", "SUCCESS", draft, decision, reviewers);
        fake = fake.says("rateLimit", pulse("aaaaaaa1", NOW - 100, vec![checks]));
        refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
        let asked = fake.asked();
        assert_eq!(asked.len(), 1);
        let fields =
            "reviewDecision reviewRequests(first:10){nodes{requestedReviewer{... on User{login}}}}";
        assert!(asked[0].contains(fields), "{}", asked[0]);
        let pr = find(&saved, Kind::Pr, "1");
        assert_eq!(pr.draft, draft);
        assert_eq!(pr.review, expected);
        assert_eq!(pr.review_requested, requested);
        assert_eq!(saved.board.spaces[0].repos[0].ready.is_empty(), draft);
    }

    // A transition back to null/empty/false clears prior values and reports a change.
    let fake = fake.says(
        "rateLimit",
        pulse(
            "aaaaaaa1",
            NOW - 100,
            vec![checks_with_review(
                1,
                "SUCCESS",
                "SUCCESS",
                true,
                json!("CHANGES_REQUESTED"),
                json!([{"requestedReviewer": {"login": "me"}}]),
            )],
        ),
    );
    refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    let fake = fake.says(
        "rateLimit",
        pulse(
            "aaaaaaa1",
            NOW - 100,
            vec![checks_with_review(1, "SUCCESS", "SUCCESS", false, Value::Null, json!([]))],
        ),
    );
    assert!(refresh(&fake, &mut saved, NOW + 180, &mut |_, _| {}).unwrap().changed);
    let pr = find(&saved, Kind::Pr, "1");
    assert!(!pr.draft && pr.review.is_none() && !pr.review_requested);
}

#[test]
fn listing_refresh_preserves_pulse_review_signals_until_closed() {
    let (fake, mut saved) = first();
    let fake = fake.says(
        "rateLimit",
        pulse(
            "aaaaaaa1",
            NOW - 100,
            vec![checks_with_review(
                1,
                "SUCCESS",
                "SUCCESS",
                false,
                json!("CHANGES_REQUESTED"),
                json!([{"requestedReviewer": {"login": "me"}}]),
            )],
        ),
    );
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();

    // Bump lastPull so listing() runs and overwrites the open PR while pulse omits it.
    let mut draft_pr = pull(1, NOW + 90, None, "you");
    draft_pr["isDraft"] = json!(true);
    let mut partial = pulse("aaaaaaa1", NOW + 90, vec![]);
    partial["r0"]["pullRequests"]["totalCount"] = json!(1);
    let mut fake = fake
        .says("rateLimit", partial)
        .says("pullRequests(first:40", page("pullRequests", vec![draft_pr]));
    fake.answers.insert(0, ("pullRequests(states:OPEN,first:100", Err(Fault::Offline)));
    let report = refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    assert_eq!(report.failed.len(), 1);
    let pr = find(&saved, Kind::Pr, "1");
    assert!(pr.draft, "draft from listing should be stored");
    assert_eq!(pr.ci, Some(Ci::Success));
    assert_eq!(pr.review, Some(Review::ChangesRequested));
    assert!(pr.review_requested);

    // Closing the PR resets pulse-only fields.
    let fake = fake.says("rateLimit", pulse("aaaaaaa1", NOW + 150, vec![])).says(
        "pullRequests(first:40",
        page("pullRequests", vec![pull(1, NOW + 150, Some(NOW + 150), "you")]),
    );
    refresh(&fake, &mut saved, NOW + 180, &mut |_, _| {}).unwrap();
    let pr = find(&saved, Kind::Pr, "1");
    assert_eq!(pr.closed, Some(NOW + 150));
    assert_eq!(pr.ci, None);
    assert_eq!(pr.review, None);
    assert!(!pr.review_requested);
}

#[test]
fn initial_sync_stores_draft_from_listing() {
    let mut draft_pr = pull(1, NOW - 100, None, "you");
    draft_pr["isDraft"] = json!(true);
    let history = json!({"repository": {"defaultBranchRef": {"target": {"history": {
        "pageInfo": {"hasNextPage": false},
        "nodes": [{"oid": "aaaaaaa1", "messageHeadline": "feat: one", "committedDate": iso(NOW - 40_000), "author": {"name": "Me", "user": {"login": "me"}}}],
    }}}}});
    let release = json!({"tagName": "v1", "name": "", "publishedAt": iso(NOW - 50_000), "isDraft": false, "author": {"login": "robot", "__typename": "Bot"}});
    let fake = Fake::default()
        .says("rateLimit", pulse("aaaaaaa1", NOW - 100, vec![]))
        .says("pullRequests(states:OPEN", page("pullRequests", vec![draft_pr.clone()]))
        .says("pullRequests(first:40", page("pullRequests", vec![draft_pr]))
        .says("issues(", page("issues", vec![]))
        .says("history(", history)
        .says("releases(", page("releases", vec![release]))
        .says("compare(headRef", json!({"repository": {"ref": {"compare": {"aheadBy": 1}}}}))
        .says("search(", json!({"recent": {"nodes": []}, "open": {"nodes": []}}));
    let mut saved = Saved { me: "me".into(), ..Saved::new(NOW) };
    saved.arrange(&picks());
    refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    assert!(find(&saved, Kind::Pr, "1").draft);
}

#[test]
fn a_session_fault_in_a_worker_stops_the_remaining_repos() {
    for fault in [Fault::LoggedOut, Fault::Limited, Fault::Offline] {
        let (mut fake, mut saved) = many();
        fake.answers.insert(0, ("pullRequests(states:OPEN,first:40", Err(fault.clone())));
        let report = refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
        let asked = fake.asked();
        let worker_calls = asked.iter().filter(|q| !q.contains("rateLimit")).count();
        assert!(worker_calls <= 5, "expected <= 5 worker calls for {fault:?}, got {worker_calls}");
        assert!(!asked.iter().any(|q| q.contains("search(")), "elsewhere() should be skipped");
        assert!(
            report.failed.iter().any(|(_, f)| *f == fault),
            "expected {fault:?} in {:?}",
            report.failed
        );
    }
}

/// `many`, read once, and then every main branch fails and the first `changed` repos have PR news.
fn failing(changed: usize) -> (Fake, Saved) {
    let (fake, mut saved) = many();
    refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    fake.asked();
    let mut answer = fake.answers[0].1.clone().unwrap();
    for n in 0..25 {
        let repo = &mut answer[format!("r{n}")];
        repo["defaultBranchRef"] = json!({"target": {"statusCheckRollup": {"state": "FAILURE"}}});
        if n < changed {
            repo["lastPull"] = json!({"nodes": [{"updatedAt": iso(NOW)}]});
        }
    }
    let fake = fake.says("rateLimit", answer);
    (fake.says("pullRequests(first:40", page("pullRequests", vec![])), saved)
}

#[test]
fn after_a_session_fault_every_repo_still_takes_what_the_pulse_brought() {
    let (fake, mut saved) = failing(5);
    let mut answer = fake.answers[0].1.clone().unwrap();
    answer["r20"] = Value::Null;
    let fake = fake.says("rateLimit", answer).fails("pullRequests(first:40", Fault::Limited);
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    let repos = &saved.board.spaces[0].repos;
    assert_eq!(repos.iter().filter(|r| r.main_failing).count(), 19);
    assert_eq!(report.failed.iter().filter(|(_, f)| *f == Fault::Limited).count(), 5);
    assert!(report.failed.contains(&("me/repo20".into(), Fault::Gone)), "{report:?}");
}

#[test]
fn a_repo_that_stops_every_refresh_is_read_after_the_rest() {
    let (mut fake, mut saved) = failing(25);
    fake.answers.insert(1, ("name:\"repo0\"", Err(Fault::Offline)));
    for later in 1..=3 {
        refresh(&fake, &mut saved, NOW + later * 60, &mut |_, _| {}).unwrap();
    }
    let behind: Vec<_> = saved.marks.iter().filter(|(_, mark)| mark.prs.is_empty()).collect();
    assert!(behind.len() == 1 && behind[0].0 == "me/repo0", "{behind:?}");
}

#[test]
fn a_session_fault_is_not_hidden_by_what_failed_before_it() {
    let boom = Fault::Other("boom".into());
    for (query, before, after) in [
        ("compare(headRef", boom.clone(), Fault::Limited),
        (ALERT_PAGES, boom, Fault::LoggedOut),
        ("compare(headRef", Fault::Offline, Fault::LoggedOut),
    ] {
        let (mut fake, mut saved) = first();
        saved.mine_at = 0;
        let mut answer = pulse("bbbbbbb2", NOW - 100, vec![checks(1, "FAILURE", "FAILURE")]);
        answer["r0"]["pullRequests"]["totalCount"] = json!(2);
        answer["r0"]["vulnerabilityAlerts"] = json!({"totalCount": 31, "nodes": low(1..=30)});
        fake = fake
            .says("rateLimit", answer)
            .says("/compare/", json!({"status": "diverged", "total_commits": 0, "commits": []}))
            .says(ALERT_PAGES, alert_page(30, low(1..=30), None))
            .fails(query, before);
        fake.answers.insert(0, ("pullRequests(states:OPEN,first:100", Err(after.clone())));
        let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
        assert_eq!(report.failed, [("me/app".to_string(), after)]);
        // What the first question brought is kept, fault or not.
        assert_eq!(find(&saved, Kind::Pr, "1").ci, Some(Ci::Failure));
        assert!(!fake.asked().iter().any(|q| q.contains("search(")), "elsewhere() is skipped");
    }
}

fn vuln(number: usize, severity: &str) -> Value {
    json!({
        "number": number,
        "securityAdvisory": {"summary": format!("Advisory {number}")},
        "securityVulnerability": {
            "severity": severity,
            "package": {"name": format!("pkg-{number}")},
            "firstPatchedVersion": {"identifier": "1.2.3"},
        },
    })
}

fn low(numbers: std::ops::RangeInclusive<usize>) -> Vec<Value> {
    numbers.map(|n| vuln(n, "LOW")).collect()
}

/// The first 30 alerts of a repo that says it has more.
fn alerts(total: usize) -> Value {
    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "FAILURE", "FAILURE")]);
    answer["r0"]["vulnerabilityAlerts"] = json!({"totalCount": total, "nodes": low(1..=30)});
    answer
}

/// A page of the list, and where the next one starts.
fn alert_page(total: usize, nodes: Vec<Value>, next: Option<&str>) -> Value {
    let info = json!({"hasNextPage": next.is_some(), "endCursor": next});
    json!({"repository": {"vulnerabilityAlerts": {
        "totalCount": total, "pageInfo": info, "nodes": nodes,
    }}})
}

/// How many pages of alerts were asked for since the last time.
fn alert_pages(fake: &Fake) -> usize {
    fake.asked().iter().filter(|q| q.contains(ALERT_PAGES)).count()
}

const ALERT_PAGES: &str = "vulnerabilityAlerts(states:OPEN,first:100";

#[test]
fn alerts_past_the_first_page_are_read_and_sorted() {
    let (fake, mut saved) = first();
    let mut all = low(1..=34);
    all.push(vuln(35, "CRITICAL"));
    // One that GitHub leaves out still counts.
    all.push(Value::Null);
    let fake = fake.says("rateLimit", alerts(36)).says(ALERT_PAGES, alert_page(36, all, None));
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!((repo.alerts.len(), repo.alerts_total), (35, Some(36)));
    assert_eq!((repo.alerts[0].severity, repo.alerts[0].number), (Severity::Critical, Some(35)));
}

#[test]
fn alerts_past_the_most_read_are_counted() {
    let (fake, mut saved) = first();
    let fake = fake
        .says("rateLimit", alerts(240))
        .fails("after:\"c200\"", Fault::Offline)
        .says("after:\"c100\"", alert_page(240, low(101..=200), Some("c200")))
        .says(ALERT_PAGES, alert_page(240, low(1..=100), Some("c100")));
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!((repo.alerts.len(), repo.alerts_total), (200, Some(240)));
    assert_eq!(alert_pages(&fake), 2);

    // More opened after they were counted.
    let fake = fake
        .says("rateLimit", alerts(190))
        .says("after:\"c100\"", alert_page(210, low(101..=200), Some("c200")))
        .says(ALERT_PAGES, alert_page(210, low(1..=100), Some("c100")));
    refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!((repo.alerts.len(), repo.alerts_total), (200, Some(210)));
}

#[test]
fn alerts_that_fail_halfway_keep_the_ones_there_were() {
    let (fake, mut saved) = first();
    let fake = fake.says("rateLimit", alerts(50)).fails(ALERT_PAGES, Fault::Offline);
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report.failed.iter().any(|(_, f)| *f == Fault::Offline), "{report:?}");
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!((repo.alerts.len(), repo.alerts_total), (30, Some(50)));
    assert_eq!(find(&saved, Kind::Pr, "1").ci, Some(Ci::Failure), "checks are still read");

    let mut all = low(1..=50);
    all[34] = vuln(35, "CRITICAL");
    let fake = fake.says(ALERT_PAGES, alert_page(50, all, None));
    refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!((repo.alerts.len(), repo.alerts_total), (50, None));

    // A new one comes first, and the pages after it do not.
    let mut answer = alerts(51);
    answer["r0"]["vulnerabilityAlerts"]["nodes"][29] = vuln(51, "HIGH");
    let fake = fake.says("rateLimit", answer).fails(ALERT_PAGES, Fault::Offline);
    refresh(&fake, &mut saved, NOW + 180, &mut |_, _| {}).unwrap();
    let repo = &saved.board.spaces[0].repos[0];
    let worst: Vec<_> = repo.alerts.iter().take(2).map(|a| a.number).collect();
    assert_eq!(worst, [Some(35), Some(51)]);
    // Some of the old ones may be fixed by now, so they never add up to the whole list.
    assert_eq!((repo.alerts.len(), repo.alerts_total), (50, Some(51)));
}

#[test]
fn alerts_read_before_a_page_fails_are_kept() {
    let (fake, mut saved) = first();
    let mut read = low(1..=100);
    read[59] = vuln(60, "CRITICAL");
    let fake = fake
        .says("rateLimit", alerts(150))
        .fails("after:\"c100\"", Fault::Offline)
        .says(ALERT_PAGES, alert_page(150, read, Some("c100")));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!((repo.alerts.len(), repo.alerts_total), (100, Some(150)));
    assert_eq!(repo.alerts[0].number, Some(60));

    // All that were counted came, and the page that did not come has more.
    let fake = fake
        .says("rateLimit", alerts(100))
        .says(ALERT_PAGES, alert_page(100, low(1..=100), Some("c100")));
    refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!((repo.alerts.len(), repo.alerts_total), (100, Some(101)));
}

#[test]
fn old_alerts_do_not_push_out_the_ones_just_read() {
    let (fake, mut saved) = first();
    let old: Vec<_> = (101..=300).map(|n| vuln(n, "HIGH")).collect();
    let fake = fake.says("rateLimit", alerts(200)).says(ALERT_PAGES, alert_page(200, old, None));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert_eq!(saved.board.spaces[0].repos[0].alerts.len(), 200);

    let fake = fake.says("rateLimit", alerts(35)).fails(ALERT_PAGES, Fault::Offline);
    refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    let repo = &saved.board.spaces[0].repos[0];
    let read = repo.alerts.iter().filter(|a| a.number <= Some(30)).count();
    assert_eq!((read, repo.alerts.len(), repo.alerts_total), (30, 34, Some(35)));
}

#[test]
fn alert_pages_are_read_again_only_when_something_says_so() {
    let (fake, mut saved) = first();
    let mut all = low(1..=34);
    all.push(vuln(35, "CRITICAL"));
    let mut fake =
        fake.says("rateLimit", alerts(35)).says(ALERT_PAGES, alert_page(35, all.clone(), None));
    let mut pages = |fake: &Fake, at: i64| {
        refresh(fake, &mut saved, NOW + at, &mut |_, _| {}).unwrap();
        let repo = &saved.board.spaces[0].repos[0];
        let mut numbers: Vec<_> = repo.alerts.iter().filter_map(|a| a.number).collect();
        let worst = numbers[0];
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), repo.alerts.len(), "none is twice");
        (alert_pages(fake), numbers.len(), worst, repo.alerts_total)
    };
    assert_eq!(pages(&fake, 60), (1, 35, 35, None));
    assert_eq!(pages(&fake, 120), (0, 35, 35, None), "nothing changed");

    // The first ones come anyway, so what they say now is kept.
    let mut answer = alerts(35);
    answer["r0"]["vulnerabilityAlerts"]["nodes"][4] = vuln(5, "CRITICAL");
    fake = fake.says("rateLimit", answer);
    assert_eq!(pages(&fake, 180), (0, 35, 5, None));

    fake = fake.says("rateLimit", alerts(35));
    assert_eq!(pages(&fake, 60 + 599), (0, 35, 35, None));
    assert_eq!(pages(&fake, 60 + 600), (1, 35, 35, None), "ten minutes passed");

    all.push(vuln(36, "LOW"));
    fake = fake.says("rateLimit", alerts(36)).says(ALERT_PAGES, alert_page(36, all.clone(), None));
    assert_eq!(pages(&fake, 720), (1, 36, 35, None), "the count changed");

    // One closed and another opened.
    let mut answer = alerts(36);
    answer["r0"]["vulnerabilityAlerts"]["nodes"][29] = vuln(37, "LOW");
    all[29] = vuln(37, "LOW");
    fake = fake.says("rateLimit", answer).says(ALERT_PAGES, alert_page(36, all.clone(), None));
    assert_eq!(pages(&fake, 780), (1, 36, 35, None), "one is new");
    assert_eq!(pages(&fake, 840), (0, 36, 35, None));

    fake = fake.says("rateLimit", alerts(37)).fails(ALERT_PAGES, Fault::Offline);
    assert_eq!(pages(&fake, 900), (1, 36, 35, Some(37)));
    assert_eq!(pages(&fake, 960), (1, 36, 35, Some(37)), "the last time failed");
}

#[test]
fn alerts_are_counted_when_their_pages_are_read() {
    // One closed after the first count: what was read is the whole list.
    let (fake, mut saved) = first();
    let fake =
        fake.says("rateLimit", alerts(36)).says(ALERT_PAGES, alert_page(35, low(1..=35), None));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!((repo.alerts.len(), repo.alerts_total), (35, None));
    assert_eq!(alert_pages(&fake), 1);
    let fake = fake.says("rateLimit", alerts(35));
    refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    assert_eq!(alert_pages(&fake), 0, "the same count as in the pages");

    // One that GitHub leaves out is missing, but asking again at once does not bring it.
    let mut all = low(1..=35);
    all.push(Value::Null);
    let fake = fake.says("rateLimit", alerts(36)).says(ALERT_PAGES, alert_page(36, all, None));
    for asked in [1, 0] {
        refresh(&fake, &mut saved, NOW + 180, &mut |_, _| {}).unwrap();
        let repo = &saved.board.spaces[0].repos[0];
        assert_eq!((repo.alerts.len(), repo.alerts_total), (35, Some(36)));
        assert_eq!(alert_pages(&fake), asked);
    }

    // One that opens between two pages may be on neither.
    let (fake, mut saved) = first();
    let fake = fake
        .says("rateLimit", alerts(151))
        .says("after:\"c100\"", alert_page(151, low(101..=150), None))
        .says(ALERT_PAGES, alert_page(150, low(1..=100), Some("c100")));
    for _ in 0..2 {
        refresh(&fake, &mut saved, NOW + 240, &mut |_, _| {}).unwrap();
        assert_eq!(saved.board.spaces[0].repos[0].alerts_total, Some(151));
        assert_eq!(alert_pages(&fake), 2, "read again at once");
    }
}

#[test]
fn a_closed_alert_does_not_hide_the_one_that_took_its_place() {
    let (fake, mut saved) = first();
    let fake =
        fake.says("rateLimit", alerts(35)).says(ALERT_PAGES, alert_page(35, low(1..=35), None));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();

    let mut answer = alerts(35);
    answer["r0"]["vulnerabilityAlerts"]["nodes"] = json!(low(2..=31));
    let mut all = low(2..=35);
    all.push(vuln(36, "CRITICAL"));
    let fake = fake.says("rateLimit", answer).says(ALERT_PAGES, alert_page(35, all, None));
    refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    let alerts = &saved.board.spaces[0].repos[0].alerts;
    assert_eq!((alerts.len(), alerts[0].number), (35, Some(36)));
    assert!(alerts.iter().all(|a| a.number != Some(1)), "{alerts:?}");
}

#[test]
fn alerts_left_out_by_worse_ones_do_not_ask_for_the_pages_again() {
    let (fake, mut saved) = first();
    let high = |numbers: std::ops::RangeInclusive<usize>| numbers.map(|n| vuln(n, "HIGH"));
    let mut one = low(1..=30);
    one.extend(high(31..=99));
    one.push(Value::Null);
    let mut fake = fake
        .says("rateLimit", alerts(300))
        .says("after:\"c100\"", alert_page(300, high(101..=200).collect(), Some("c200")))
        .says("after:\"c200\"", alert_page(300, high(201..=300).collect(), None))
        .says(ALERT_PAGES, alert_page(300, one, Some("c100")));
    let mut pages = |fake: &Fake, at: i64| {
        refresh(fake, &mut saved, NOW + at, &mut |_, _| {}).unwrap();
        let repo = &saved.board.spaces[0].repos[0];
        assert_eq!((repo.alerts.len(), repo.alerts_total), (200, Some(300)));
        (alert_pages(fake), repo.alerts[0].number)
    };
    assert_eq!(pages(&fake, 60), (3, Some(31)));
    assert_eq!(pages(&fake, 120), (0, Some(31)));

    // In another order they are the same, and one that is now urgent takes its place.
    let mut answer = alerts(300);
    let nodes = answer["r0"]["vulnerabilityAlerts"]["nodes"].as_array_mut().unwrap();
    nodes[4] = vuln(5, "CRITICAL");
    nodes.reverse();
    fake = fake.says("rateLimit", answer);
    assert_eq!(pages(&fake, 180), (0, Some(5)));
}

#[test]
fn a_board_from_before_reads_its_alert_pages_once() {
    let (fake, mut saved) = first();
    let fake =
        fake.says("rateLimit", alerts(35)).says(ALERT_PAGES, alert_page(35, low(1..=35), None));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    let mut old = serde_json::to_value(&saved).unwrap();
    let mark = old["marks"]["me/app"].as_object_mut().unwrap();
    assert!(mark.remove("alerts_at").is_some() && mark.remove("alerts").is_some());
    let mut saved: Saved = serde_json::from_value(old).unwrap();
    fake.asked();
    for asked in [1, 0] {
        refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
        assert_eq!(alert_pages(&fake), asked);
        assert_eq!(saved.board.spaces[0].repos[0].alerts.len(), 35);
    }
}

#[test]
fn graphql_strings_are_escaped_and_non_numeric_ids_rejected() {
    let fake = Fake::default()
        .says("release(", json!({"repository": {"release": null}}))
        .says("it:issue", json!({"repository": {"it": null}}));
    let mut bad_issue = find(&first().1, Kind::Pr, "1").clone();
    bad_issue.kind = Kind::Issue;
    bad_issue.id = "1){__schema{types{name}}}".into();
    assert_eq!(fetch(&fake, "me", "app", &bad_issue, NOW), Err(Fault::Gone));
    assert!(fake.asked().is_empty(), "non-numeric issue ID must not reach GraphQL");

    let mut weird_release = find(&first().1, Kind::Release, "v1").clone();
    weird_release.id = "v1\"\\n".into();
    assert_eq!(fetch(&fake, "me\"x", "app\\y", &weird_release, NOW), Err(Fault::Gone));
    let query = fake.asked().remove(0);
    assert!(query.contains(r#"owner:"me\"x""#), "{query}");
    assert!(query.contains(r#"name:"app\\y""#), "{query}");
    assert!(query.contains(r#"tagName:"v1\"\\n""#), "{query}");
}

/// An open PR, green and without conflicts, from `head` to `base`.
fn on(number: usize, base: &str, head: &str, position: Option<usize>) -> Value {
    let mut pr = checks(number, "SUCCESS", "SUCCESS");
    (pr["baseRefName"], pr["headRefName"]) = (json!(base), json!(head));
    let into = if position == Some(1) { base } else { "main" };
    pr["stackEntry"] = json!(position.map(|n| {
        json!({"position": n, "stack": {"number": 7, "size": 3, "baseRefName": into}})
    }));
    pr
}

#[test]
fn only_what_goes_straight_to_the_default_branch_is_ready() {
    let (fake, mut saved) = first();
    let mut fork = on(5, "main", "a", None);
    fork["isCrossRepository"] = json!(true);
    let open = vec![
        on(3, "main", "c", Some(3)),
        on(2, "a", "b", Some(2)),
        on(1, "main", "a", Some(1)),
        on(4, "release/v2", "fix", None),
        fork,
    ];
    let pulls = (1..=5).map(|n| pull(n, NOW - 50, None, "you")).collect();
    let fake = fake
        .says("rateLimit", pulse("aaaaaaa1", NOW - 50, open))
        .says("pullRequests(first:40", page("pullRequests", pulls));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    let mut ready = saved.board.spaces[0].repos[0].ready.clone();
    ready.sort();
    assert_eq!(ready, ["1", "5"]);
    let top = find(&saved, Kind::Pr, "3").stack.unwrap();
    assert_eq!((top.number, top.position, top.size), (7, 3, 3));
    assert_eq!(find(&saved, Kind::Pr, "1").head_ref.as_deref(), Some("a"));
    assert_eq!(find(&saved, Kind::Pr, "5").head_ref, None, "the branch of a fork is another one");
}

#[test]
fn a_branch_merged_before_does_not_hold_back_what_goes_into_it() {
    for (fork, ready) in [(false, vec!["10", "11"]), (true, vec!["10"])] {
        let (fake, mut saved) = first();
        let open = vec![
            on(10, "main", "develop", None),
            on(11, "develop", "a", Some(1)),
            on(12, "develop", "b", None),
        ];
        let mut before = pull(9, NOW - 50, Some(NOW - 50), "you");
        before["headRefName"] = json!("develop");
        before["isCrossRepository"] = json!(fork);
        let mut pulls = vec![before];
        pulls.extend((10..=12).map(|n| pull(n, NOW - 50, None, "you")));
        let fake = fake
            .says("rateLimit", pulse("aaaaaaa1", NOW - 50, open))
            .says("pullRequests(states:OPEN", page("pullRequests", pulls[1..].to_vec()))
            .says("pullRequests(first:40", page("pullRequests", pulls));
        refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
        assert!(question(&fake, "pullRequests(first:40").contains("headRefName isCrossRepository"));
        let mut found = saved.board.spaces[0].repos[0].ready.clone();
        found.sort();
        assert_eq!(found, ready, "fork: {fork}");
    }
}

#[test]
fn what_goes_straight_to_the_base_of_its_stack_is_ready() {
    let (_, mut saved) = first();
    // GitHub moves the next one to that base when the bottom merges, and keeps its position.
    let cases = [
        ("release/v2", Some(1), true),
        ("below", Some(2), false),
        ("release/v2", Some(2), true),
        ("release/v2", None, false),
    ];
    for (n, (base, position, ready)) in (1..).zip(cases) {
        let mut pr = on(1, base, "a", position);
        if position.is_some() {
            pr["stackEntry"]["stack"]["baseRefName"] = json!("release/v2");
        }
        let fake = Fake::default().says("rateLimit", pulse("aaaaaaa1", NOW - 100, vec![pr]));
        refresh(&fake, &mut saved, NOW + 60 * n, &mut |_, _| {}).unwrap();
        let found = !saved.board.spaces[0].repos[0].ready.is_empty();
        assert_eq!(found, ready, "{base} {position:?}");
    }
}

#[test]
fn a_branch_that_outlived_a_merge_is_remembered_when_the_merge_is_forgotten() {
    let (fake, mut saved) = first();
    let feature = on(11, "develop", "b", None);
    let merged = |number, head: &str| {
        let mut pr = pull(number, NOW - 50, Some(NOW - 50), "you");
        pr["headRefName"] = json!(head);
        pr
    };
    let chained = on(12, "b", "c", None);
    let open = [11, 12].map(|n| pull(n, NOW - 50, None, "you"));
    let pulls = [vec![merged(9, "develop"), merged(8, "gone")], open.to_vec()].concat();
    let fake = fake
        .says("rateLimit", pulse("aaaaaaa1", NOW - 50, vec![feature.clone(), chained]))
        .says("pullRequests(states:OPEN", page("pullRequests", pulls[2..].to_vec()))
        .says("pullRequests(first:40", page("pullRequests", pulls));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    let lasting = &saved.board.spaces[0].repos[0].lasting;
    assert!(lasting.iter().eq(["develop"]), "{lasting:?}");

    let later = NOW + 100 * 86_400;
    let mut release = on(10, "main", "develop", None);
    release["mergeable"] = json!("CONFLICTING");
    let pulls = vec![pull(10, later, None, "you"), pull(11, NOW - 50, None, "you")];
    let fake = fake
        .says("rateLimit", pulse("aaaaaaa1", later, vec![release, feature]))
        .says("pullRequests(states:OPEN", page("pullRequests", pulls.clone()))
        .says("pullRequests(first:40", page("pullRequests", pulls));
    let mut saved: Saved = serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
    refresh(&fake, &mut saved, later + 60, &mut |_, _| {}).unwrap();
    let repo = &saved.board.spaces[0].repos[0];
    assert!(repo.items.iter().all(|i| i.id != "9"), "its merge is forgotten");
    let order: Vec<_> = repo.merge_order().iter().map(|o| o.pr.id.clone()).collect();
    assert_eq!(order, ["11", "10"]);
}

#[test]
fn a_refresh_that_fails_halfway_keeps_what_a_pr_is_built_on() {
    let (fake, mut saved) = first();
    let fake = fake.says("rateLimit", pulse("aaaaaaa1", NOW - 100, vec![on(1, "a", "b", Some(2))]));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    let known = find(&saved, Kind::Pr, "1").clone();
    assert!(known.stack.is_some() && known.base_ref.is_some() && known.head_ref.is_some());
    let mut moved = pulse("aaaaaaa1", NOW - 50, vec![on(1, "a", "b", Some(2))]);
    moved["r0"]["issues"]["totalCount"] = json!(1);
    let fake = fake
        .says("rateLimit", moved)
        .says("pullRequests(first:40", page("pullRequests", vec![pull(1, NOW - 50, None, "you")]))
        .fails("issues(", Fault::Offline);
    let report = refresh(&fake, &mut saved, NOW + 120, &mut |_, _| {}).unwrap();
    assert_eq!(report.failed.len(), 1, "{report:?}");
    let now = find(&saved, Kind::Pr, "1");
    assert_ne!(now.updated, known.updated, "the PR was read again");
    assert_eq!(
        (&now.base_ref, &now.head_ref, now.stack),
        (&known.base_ref, &known.head_ref, known.stack)
    );
}

#[test]
fn a_stack_that_changes_is_noticed_without_a_new_date() {
    let (fake, mut saved) = first();
    let mut fake =
        fake.says("rateLimit", pulse("aaaaaaa1", NOW - 100, vec![on(1, "a", "b", Some(2))]));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(find(&saved, Kind::Pr, "1").stack.is_some());
    assert!(saved.board.spaces[0].repos[0].ready.is_empty());
    // The one below merged, and then the stack was undone.
    for (later, position) in [(120, Some(2)), (180, None)] {
        let open = vec![on(1, "main", "b", position)];
        fake = fake.says("rateLimit", pulse("aaaaaaa1", NOW - 100, open));
        refresh(&fake, &mut saved, NOW + later, &mut |_, _| {}).unwrap();
        assert_eq!(find(&saved, Kind::Pr, "1").stack.map(|s| s.position), position);
        assert_eq!(saved.board.spaces[0].repos[0].ready, ["1"]);
    }
}

#[test]
fn your_prs_elsewhere_keep_draft_and_review() {
    let (fake, mut saved) = first();
    let theirs = json!({
        "__typename": "PullRequest", "number": 7, "title": "Theirs", "body": "",
        "createdAt": iso(NOW - 100), "updatedAt": iso(NOW - 100), "closedAt": null,
        "author": {"login": "me", "__typename": "User"},
        "repository": {"name": "lib", "owner": {"login": "them"}},
        "isDraft": true, "reviewDecision": "CHANGES_REQUESTED",
    });
    let mut gone = theirs.clone();
    gone["number"] = json!(6);
    gone["closedAt"] = json!(iso(NOW - 50));
    let found = json!({"recent": {"nodes": [gone]}, "open": {"nodes": [theirs]}});
    let fake = fake.says("search(", found);
    saved.mine_at = 0;
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    let asked = fake.asked();
    let search = asked.iter().find(|q| q.contains("search(")).unwrap();
    assert!(search.contains("isDraft reviewDecision"), "{search}");
    let seen = |id| {
        let pr = saved.board.spaces[0].repos[1].items.iter().find(|i| i.id == id).unwrap();
        (pr.draft, pr.review)
    };
    assert_eq!(seen("7"), (true, Some(Review::ChangesRequested)));
    assert_eq!(seen("6"), (true, None), "a closed one keeps no review, as on the board");
}

#[test]
fn a_review_request_past_the_first_page_is_matched_to_who_asked_the_pulse() {
    let (fake, mut saved) = first();
    let mine = json!([{"requestedReviewer": {"login": "me"}}]);
    let checks = checks_with_review(1, "SUCCESS", "SUCCESS", false, Value::Null, mine);
    let mut partial = pulse("aaaaaaa1", NOW - 100, vec![]);
    partial["r0"]["pullRequests"]["totalCount"] = json!(1);
    let mut fake = fake.says("rateLimit", partial);
    let rest = "nodes{number isDraft mergeable";
    fake.answers.insert(0, (rest, Ok(page("pullRequests", vec![checks]))));
    refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(find(&saved, Kind::Pr, "1").review_requested);
    // The overflow does not say who answers, so it asks nothing that depends on it.
    assert!(!question(&fake, rest).contains("viewerLatest"));
}

#[test]
fn a_listing_cut_short_does_not_leave_a_draft_ready_to_merge() {
    let (fake, mut saved) = first();
    assert_eq!(saved.board.spaces[0].repos[0].ready, ["1"]);
    let mut draft_pr = pull(1, NOW + 90, None, "you");
    draft_pr["isDraft"] = json!(true);
    let mut cut = page("pullRequests", vec![draft_pr]);
    cut["repository"]["pullRequests"]["pageInfo"] = json!({"hasNextPage": true, "endCursor": "c"});
    let mut fake = fake
        .says("rateLimit", pulse("aaaaaaa1", NOW + 90, vec![]))
        .says("pullRequests(first:40", cut);
    fake.answers.insert(0, ("after:\"c\"", Err(Fault::Offline)));
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert_eq!(report.failed.len(), 1);
    assert!(find(&saved, Kind::Pr, "1").draft);
    assert!(saved.board.spaces[0].repos[0].ready.is_empty());
}

#[test]
fn many_open_prs_make_the_groups_smaller() {
    let one = find(&first().1, Kind::Pr, "1").clone();
    // Ten repos fit one question with 15 open PRs each, and five do with 30.
    for (open, questions) in [(15, 3), (30, 5)] {
        let (fake, mut saved) = many();
        for repo in &mut saved.board.spaces[0].repos {
            repo.items.extend((1..=open).map(|n| Item { id: n.to_string(), ..one.clone() }));
        }
        refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
        assert_eq!(pulses(&fake), questions, "{open} open PRs each");
    }
}

/// GitHub with quiet repos, which gives up on those that `left` says of the ones asked together
/// at each minute: on all of the question when they are all of them.
struct Weighs {
    fake: Fake,
    left: fn(i64, &[usize]) -> Vec<usize>,
    fault: Fault,
    minute: i64,
    /// Requests, where `gh` sends again each question that fails whole.
    sent: AtomicUsize,
    /// Requests until nothing more is answered, and why.
    pause: (usize, Fault),
}

impl Weighs {
    fn new(repos: usize, left: fn(i64, &[usize]) -> Vec<usize>) -> (Self, Saved) {
        let (fake, saved) = quiet(repos);
        let fault = Fault::Other("gh: HTTP 502".into());
        let sent = AtomicUsize::new(0);
        (Self { fake, left, fault, minute: 0, sent, pause: (usize::MAX, Fault::Limited) }, saved)
    }

    /// The requests of one refresh, and whether it ended well.
    fn refresh(&mut self, saved: &mut Saved, minute: i64) -> (usize, bool) {
        self.minute = minute;
        *self.sent.get_mut() = 0;
        let well = refresh(self, saved, NOW + 60 * minute, &mut |_, _| {}).is_ok();
        (*self.sent.get_mut(), well)
    }
}

impl Source for Weighs {
    fn graphql(&self, query: &str) -> Result<Value, Fault> {
        if !query.contains("rateLimit") {
            return self.fake.graphql(query);
        }
        if self.sent.fetch_add(1, SeqCst) >= self.pause.0 {
            return Err(self.pause.1.clone());
        }
        let asked: Vec<usize> = query
            .split(" r")
            .filter_map(|part| part.split_once(":repository")?.0.parse().ok())
            .collect();
        let left = (self.left)(self.minute, &asked);
        if !left.is_empty() && left.len() == asked.len() {
            self.sent.fetch_add(1, SeqCst);
            return Err(self.fault.clone());
        }
        let mut answer = pulse("", NOW, vec![]);
        for n in asked {
            answer[format!("r{n}")] = match left.contains(&n) {
                true => "Resource limits for this query exceeded.".into(),
                false => nothing(),
            };
        }
        Ok(answer)
    }
    fn rest(&self, path: &str) -> Result<String, Fault> {
        self.fake.rest(path)
    }
    fn picture(&self, _: &str) -> Result<Vec<u8>, Fault> {
        unreachable!()
    }
}

fn past(most: usize, repos: &[usize]) -> Vec<usize> {
    if repos.len() > most { repos.to_vec() } else { vec![] }
}

#[test]
fn remembering_heavy_questions_never_costs_clearly_more_than_forgetting_them() {
    type Case = (&'static str, usize, fn(i64, &[usize]) -> Vec<usize>, usize);
    // The most it may cost, in percent of asking in groups of ten at every refresh.
    let cases: [Case; 8] = [
        ("more than five are too many", 100, |_, repos| past(5, repos), 25),
        ("more than three are too many", 25, |_, repos| past(3, repos), 50),
        ("only the first seven are answered", 100, |_, r| r.iter().skip(7).copied().collect(), 55),
        (
            "one in ten only does well alone",
            100,
            |_, r| r.iter().filter(|n| r.len() > 1 && *n % 10 == 0).copied().collect(),
            100,
        ),
        ("three bad minutes", 100, |at, r| past(if at < 3 { 1 } else { 10 }, r), 103),
        ("three bad minutes, few repos", 25, |at, r| past(if at < 3 { 1 } else { 10 }, r), 103),
        ("ten bad minutes", 100, |at, r| past(if at < 10 { 1 } else { 10 }, r), 110),
        ("every other minute is bad", 25, |at, r| past(if at % 2 == 0 { 1 } else { 10 }, r), 100),
    ];
    for (name, repos, left, percent) in cases {
        let total = |remembers: bool| -> usize {
            let (mut source, mut saved) = Weighs::new(repos, left);
            let minute = |at| {
                if !remembers {
                    saved.narrow.clear();
                }
                let (sent, well) = source.refresh(&mut saved, at);
                assert!(well);
                sent
            };
            (0..300).map(minute).sum()
        };
        let (with, without) = (total(true), total(false));
        println!("{name}: {without} -> {with}");
        assert!(with * 100 <= without * percent, "{name}: {with} against {without}");
    }
}

#[test]
fn what_was_too_heavy_is_known_after_a_refresh_that_stops() {
    let (mut source, mut saved) = Weighs::new(10, |_, repos| past(5, repos));
    // It stops while the repos are asked about one by one.
    source.pause.0 = 7;
    assert_eq!([0, 1].map(|at| source.refresh(&mut saved, at).1), [false; 2]);
    // Hours without an answer say nothing of the size.
    source.pause.0 = 0;
    assert_eq!([60, 120, 180].map(|at| source.refresh(&mut saved, at).1), [false; 3]);
    source.pause.0 = usize::MAX;
    // Two groups of five, a try with all ten, and five again.
    let sent = [181, 182, 183].map(|at| source.refresh(&mut saved, at).0);
    assert_eq!(sent, [2, 13, 2]);
    // A clock that goes back does not hold the larger groups.
    source.left = |_, _| vec![];
    assert_eq!([-900, -899].map(|at| source.refresh(&mut saved, at).0), [2, 1]);
}

#[test]
fn a_fault_that_is_not_of_weight_keeps_the_groups() {
    let part = Fault::Other("GitHub left part of the answer out".into());
    for fault in [Fault::Offline, Fault::Limited, Fault::LoggedOut, Fault::Sso, part] {
        let (mut source, mut saved) = Weighs::new(25, |at, r| past(if at < 3 { 1 } else { 10 }, r));
        source.fault = fault.clone();
        let sent = [0, 1, 2, 3].map(|at| source.refresh(&mut saved, at).0);
        assert_eq!(sent[3], 3, "{fault}");
    }
}

#[test]
fn repos_that_fail_alone_do_not_shrink_the_group_they_were_in() {
    let (mut fake, mut saved) = many();
    for (at, bad) in [(0, 3), (1, 4)] {
        breaks(&mut fake, &[bad]);
        refresh(&fake, &mut saved, NOW + at, &mut |_, _| {}).unwrap();
    }
    fake.asked();
    refresh(&fake, &mut saved, NOW + 2, &mut |_, _| {}).unwrap();
    // Three groups with the rest, and each of the two alone.
    assert_eq!(pulses(&fake), 5);
}

#[test]
fn a_repo_that_fails_alone_keeps_the_group_when_the_refresh_stops_after_it() {
    let (mut source, mut saved) = Weighs::new(10, |at, repos| match at {
        0..3 => past(5, repos),
        3 if repos.contains(&3) => repos.to_vec(),
        _ => vec![],
    });
    // Ten go together again at the last one, which stops just after the fourth repo fails alone.
    let sent = [0, 1, 2].map(|at| source.refresh(&mut saved, at).0);
    assert_eq!(sent, [13, 13, 2]);
    source.pause.0 = 8;
    assert!(!source.refresh(&mut saved, 3).1 && saved.stuck.len() == 1);
    source.pause.0 = usize::MAX;
    assert_eq!(source.refresh(&mut saved, 4).0, 2, "nine together and the one that failed");
}

#[test]
fn when_github_is_down_repos_that_go_alone_are_not_blamed() {
    let (mut source, mut saved) = Weighs::new(10, |_, repos| past(1, repos));
    for at in 0..6 {
        source.refresh(&mut saved, at);
    }
    source.pause = (0, source.fault.clone());
    assert_eq!(source.refresh(&mut saved, 6), (2, false), "a repo and who asks");
    assert!(saved.stuck.is_empty());
    source.pause.0 = usize::MAX;
    assert_eq!(source.refresh(&mut saved, 7).0, 10, "each was going alone");
}
