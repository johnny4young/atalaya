use atalaya_core::{Ci, Item, Kind, Severity, Snapshot, iso, oldest_shown};
use atalaya_github::{Fault, Pick, Saved, Source, fetch, list, refresh};
use serde_json::{Value, json};
use std::sync::Mutex;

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
    json!({
        "number": number, "isDraft": false, "mergeable": "MERGEABLE",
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
    for fault in [Fault::Gone, Fault::Other("gh: HTTP 502".into())] {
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

/// A board of 25 quiet repos never read, which takes three questions.
fn many() -> (Fake, Saved) {
    let mut answer = pulse("", NOW, vec![]);
    for n in 0..25 {
        answer[format!("r{n}")] = json!({
            "viewerPermission": "ADMIN", "issues": {"totalCount": 0},
            "pullRequests": {"totalCount": 0, "nodes": []},
        });
    }
    let fake = Fake::default()
        .says("rateLimit", answer)
        .says("pullRequests(states:OPEN", page("pullRequests", vec![]))
        .says("issues(", page("issues", vec![]))
        .says("search(", json!({"recent": {"nodes": []}, "open": {"nodes": []}}));
    let mut saved = Saved { me: "me".into(), ..Saved::new(NOW) };
    let repos = (0..25).map(|n| format!("repo{n}")).collect();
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
    let (mut fake, mut saved) = many();
    let fault = Fault::Other("gh: HTTP 502".into());
    fake.answers.insert(0, ("name:\"repo13\"", Err(fault.clone())));
    let report = refresh(&fake, &mut saved, NOW, &mut |_, _| {}).unwrap();
    assert_eq!(report.failed, [("me/repo13".to_string(), fault)]);
    assert_eq!(saved.marks.values().filter(|m| m.whole).count(), 24);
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
    let fake = Fake::default()
        .says("it:pullRequest", json!({"repository": {"it": {
            "author": {"login": "me"}, "body": "Text", "bodyHTML": "", "updatedAt": iso(NOW), "additions": 1, "deletions": 0,
            "comments": {"nodes": [said("Nice"), said("  ")]}, "reviews": {"nodes": []},
            "reviewThreads": {"nodes": [{"path": "a.rs", "comments": {"nodes": [said("Here")]}}]},
            "statusCheckRollup": {"contexts": {"nodes": [{"name": "test", "conclusion": "FAILURE", "databaseId": 7, "annotations": {"nodes": []}}]}},
        }}}))
        .says("/pulls/1/files", json!([{"filename": "a.rs", "additions": 1, "deletions": 0, "patch": "+a"}]))
        .says("/actions/jobs/7/logs", json!("one\n##[error]two"));
    let (_, saved) = first();
    let (detail, _) = fetch(&fake, "me", "app", find(&saved, Kind::Pr, "1"), NOW + 9).unwrap();
    assert_eq!((detail.author.as_str(), detail.as_of), ("me", NOW));
    let comments: Vec<_> =
        detail.comments.iter().map(|c| (c.body.as_str(), c.path.as_deref())).collect();
    assert_eq!(comments, [("Nice", None), ("Here", Some("a.rs"))]);
    assert_eq!(detail.failures[0].notes, ["one\n##[error]two"]);
    assert_eq!(detail.files[0].patch, "+a");
    let asked = fake.asked().remove(0);
    assert!(asked.contains("reviews(last:") && asked.contains("reviewThreads(last:"));
    // It would take the place of the text that was stored.
    let fake = fake.says("release(", json!({"repository": {"release": null}}));
    let release = find(&saved, Kind::Release, "v1");
    assert_eq!(fetch(&fake, "me", "app", release, NOW).unwrap_err(), Fault::Gone);
}

#[test]
fn the_list_has_every_owner_and_page() {
    let repo = |name: &str| json!({"name": name, "isPrivate": true, "isArchived": false, "isFork": false, "pushedAt": iso(NOW), "createdAt": iso(NOW)});
    let fake = Fake::default()
        .says("{viewer{", json!({"viewer": {"login": "me", "organizations": {"nodes": [{"login": "team"}]}}}))
        .says("after:\"p2\"", json!({"repositoryOwner": {"repositories": {"pageInfo": {"hasNextPage": false}, "nodes": [repo("old")]}}}))
        .says("\"me\"", json!({"repositoryOwner": {"repositories": {"pageInfo": {"hasNextPage": true, "endCursor": "p2"}, "nodes": [repo("app")]}}}))
        .says("\"team\"", json!({"repositoryOwner": {"repositories": {"pageInfo": {"hasNextPage": false}, "nodes": [repo("web")]}}}));
    let (me, all) = list(&fake).unwrap();
    assert_eq!(me, "me");
    let names: Vec<_> = all.iter().map(|r| (r.owner.as_str(), r.name.as_str())).collect();
    assert_eq!(names, [("me", "app"), ("me", "old"), ("team", "web")]);
    // Taken as empty, the first run would start with no repos and never say why.
    let fake = fake.says("\"me\"", json!({"repositoryOwner": "a stumble"}));
    assert_eq!(list(&fake), Err(Fault::Other("a stumble".into())));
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

fn vuln_page(nodes: Vec<Value>, has_next: bool, cursor: &str) -> Value {
    json!({
        "repository": {
            "vulnerabilityAlerts": {
                "pageInfo": {"hasNextPage": has_next, "endCursor": cursor},
                "nodes": nodes,
            }
        }
    })
}

#[test]
fn alerts_beyond_30_are_paginated_and_sorted() {
    let (fake, mut saved) = first();
    let pulse_nodes: Vec<_> = (1..=30).map(|n| vuln(n, "LOW")).collect();
    let mut full_nodes: Vec<_> = (1..=34).map(|n| vuln(n, "LOW")).collect();
    full_nodes.push(vuln(35, "CRITICAL"));

    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    answer["r0"]["vulnerabilityAlerts"] = json!({
        "totalCount": 35,
        "pageInfo": {"hasNextPage": true, "endCursor": "c30"},
        "nodes": pulse_nodes,
    });
    let fake = fake
        .says("rateLimit", answer)
        .says("vulnerabilityAlerts(first:100,states:OPEN", vuln_page(full_nodes, false, ""));
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!(repo.alerts.len(), 35);
    assert_eq!(repo.alerts[0].severity, Severity::Critical);
    assert_eq!(repo.alerts[0].number, Some(35));
    assert_eq!(repo.alerts_total, None);
    let asked = fake.asked();
    assert!(
        asked[0].contains("totalCount")
            && asked[0].contains("pageInfo")
            && asked[0].contains("number"),
        "PULSE must request totalCount, pageInfo, and number: {}",
        asked[0]
    );
}

#[test]
fn alerts_above_cap_report_truncation() {
    let (fake, mut saved) = first();
    let pulse_nodes: Vec<_> = (1..=30).map(|n| vuln(n, "LOW")).collect();
    let page1: Vec<_> = (1..=100).map(|n| vuln(n, "LOW")).collect();
    let page2: Vec<_> = (101..=200).map(|n| vuln(n, "LOW")).collect();

    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    answer["r0"]["vulnerabilityAlerts"] = json!({
        "totalCount": 240,
        "pageInfo": {"hasNextPage": true, "endCursor": "c30"},
        "nodes": pulse_nodes,
    });
    let fake = fake
        .says("rateLimit", answer)
        .says("after:\"c100\"", vuln_page(page2, true, "c200"))
        .says("vulnerabilityAlerts(first:100,states:OPEN", vuln_page(page1, true, "c100"));
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!(repo.alerts.len(), 200);
    assert_eq!(repo.alerts_total, Some(240));
    let asked = fake.asked();
    assert!(
        asked.iter().all(|q| !q.contains("after:\"c200\"")),
        "page 3 must never be requested: {asked:?}"
    );
}

#[test]
fn failed_alert_pagination_keeps_pulse_alerts_and_records_total() {
    let (fake, mut saved) = first();
    let pulse_nodes: Vec<_> = (1..=30).map(|n| vuln(n, "LOW")).collect();
    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "FAILURE", "FAILURE")]);
    answer["r0"]["vulnerabilityAlerts"] = json!({
        "totalCount": 50,
        "pageInfo": {"hasNextPage": true, "endCursor": "c30"},
        "nodes": pulse_nodes,
    });
    let fake = fake
        .says("rateLimit", answer)
        .fails("vulnerabilityAlerts(first:100,states:OPEN", Fault::Offline);
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(
        report.failed.iter().any(|(_, f)| *f == Fault::Offline),
        "partial alert failure must be recorded: {report:?}"
    );
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!(repo.alerts.len(), 30);
    assert_eq!(repo.alerts_total, Some(50));
    assert_eq!(find(&saved, Kind::Pr, "1").ci, Some(Ci::Failure), "PR checks must still update");
}

#[test]
fn empty_or_repeating_cursor_stops_pagination() {
    let (fake, mut saved) = first();
    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    answer["r0"]["vulnerabilityAlerts"] = json!({
        "totalCount": 50,
        "pageInfo": {"hasNextPage": true, "endCursor": "c30"},
        "nodes": (1..=30).map(|n| vuln(n, "LOW")).collect::<Vec<_>>(),
    });
    let empty_fake = fake.says("rateLimit", answer.clone()).says(
        "vulnerabilityAlerts(first:100,states:OPEN",
        vuln_page(vec![vuln(1, "LOW")], true, ""),
    );
    let report = refresh(&empty_fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(
        report.failed.iter().any(|(_, f)| matches!(f, Fault::Other(_))),
        "empty cursor must fail cleanly: {report:?}"
    );
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!(repo.alerts.len(), 30);
    assert_eq!(repo.alerts_total, Some(50));

    let (fake2, mut saved2) = first();
    let repeat_fake = fake2
        .says("rateLimit", answer)
        .says("after:\"c1\"", vuln_page(vec![vuln(2, "LOW")], true, "c1"))
        .says(
            "vulnerabilityAlerts(first:100,states:OPEN",
            vuln_page(vec![vuln(1, "LOW")], true, "c1"),
        );
    let report2 = refresh(&repeat_fake, &mut saved2, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(
        report2.failed.iter().any(|(_, f)| matches!(f, Fault::Other(_))),
        "repeating cursor must fail cleanly: {report2:?}"
    );
    let repo2 = &saved2.board.spaces[0].repos[0];
    assert_eq!(repo2.alerts.len(), 30);
    assert_eq!(repo2.alerts_total, Some(50));
}

#[test]
fn alerts_growth_past_cap_keeps_truncation_when_pulse_total_was_stale() {
    let pulse_nodes: Vec<_> = (1..=30).map(|n| vuln(n, "LOW")).collect();
    let page1: Vec<_> = (1..=100).map(|n| vuln(n, "LOW")).collect();
    let page2: Vec<_> = (101..=200).map(|n| vuln(n, "LOW")).collect();

    // Case 1: pages omit totalCount, PULSE had stale 31, page 2 still has hasNextPage: true.
    let (fake, mut saved) = first();
    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    answer["r0"]["vulnerabilityAlerts"] = json!({
        "totalCount": 31,
        "pageInfo": {"hasNextPage": true, "endCursor": "c30"},
        "nodes": pulse_nodes,
    });
    let fake = fake
        .says("rateLimit", answer.clone())
        .says("after:\"c100\"", vuln_page(page2.clone(), true, "c200"))
        .says("vulnerabilityAlerts(first:100,states:OPEN", vuln_page(page1.clone(), true, "c100"));
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!(repo.alerts.len(), 200);
    assert!(
        repo.alerts_total.is_some_and(|t| t > 200),
        "truncation must not vanish when PULSE totalCount was stale: {:?}",
        repo.alerts_total
    );

    // Case 2: pages report refreshed totalCount: 205.
    let (fake2, mut saved2) = first();
    let mut p1 = vuln_page(page1, true, "c100");
    p1["repository"]["vulnerabilityAlerts"]["totalCount"] = json!(205);
    let mut p2 = vuln_page(page2, true, "c200");
    p2["repository"]["vulnerabilityAlerts"]["totalCount"] = json!(205);
    let fake2 = fake2
        .says("rateLimit", answer)
        .says("after:\"c100\"", p2)
        .says("vulnerabilityAlerts(first:100,states:OPEN", p1);
    let report2 = refresh(&fake2, &mut saved2, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report2.failed.is_empty(), "{report2:?}");
    let repo2 = &saved2.board.spaces[0].repos[0];
    assert_eq!(repo2.alerts.len(), 200);
    assert_eq!(repo2.alerts_total, Some(205));
}

#[test]
fn alerts_shrink_during_pagination_clears_stale_total() {
    let (fake, mut saved) = first();
    let pulse_nodes: Vec<_> = (1..=30).map(|n| vuln(n, "LOW")).collect();
    let full_nodes: Vec<_> = (1..=40).map(|n| vuln(n, "LOW")).collect();
    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    answer["r0"]["vulnerabilityAlerts"] = json!({
        "totalCount": 50,
        "pageInfo": {"hasNextPage": true, "endCursor": "c30"},
        "nodes": pulse_nodes,
    });
    let mut p1 = vuln_page(full_nodes, false, "");
    p1["repository"]["vulnerabilityAlerts"]["totalCount"] = json!(40);
    let fake = fake.says("rateLimit", answer).says("vulnerabilityAlerts(first:100,states:OPEN", p1);
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!(repo.alerts.len(), 40);
    assert_eq!(repo.alerts_total, None);
}

#[test]
fn failed_pagination_with_zero_pulse_total_and_has_next_reports_truncated() {
    let (fake, mut saved) = first();
    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    answer["r0"]["vulnerabilityAlerts"] = json!({
        "totalCount": 0,
        "pageInfo": {"hasNextPage": true, "endCursor": "c0"},
        "nodes": [],
    });
    let fake = fake
        .says("rateLimit", answer)
        .fails("vulnerabilityAlerts(first:100,states:OPEN", Fault::Offline);
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report.failed.iter().any(|(_, f)| *f == Fault::Offline), "{report:?}");
    let repo = &saved.board.spaces[0].repos[0];
    assert!(repo.alerts.is_empty());
    assert!(
        repo.alerts_total.is_some_and(|t| t > 0),
        "must not lose truncation when PULSE totalCount was 0 and hasNextPage was true: {:?}",
        repo.alerts_total
    );
    assert!(!repo.alerts_hidden);
}

#[test]
fn alerts_deduplicate_across_pages_and_preserve_truncation() {
    let (fake, mut saved) = first();
    let pulse_nodes: Vec<_> = (1..=30).map(|n| vuln(n, "LOW")).collect();
    let page1: Vec<_> = (1..=100).map(|n| vuln(n, "LOW")).collect();
    let page2 = vec![vuln(100, "LOW")];
    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    answer["r0"]["vulnerabilityAlerts"] = json!({
        "totalCount": 101,
        "pageInfo": {"hasNextPage": true, "endCursor": "c30"},
        "nodes": pulse_nodes,
    });
    let mut p1 = vuln_page(page1, true, "c100");
    p1["repository"]["vulnerabilityAlerts"]["totalCount"] = json!(101);
    let mut p2 = vuln_page(page2, false, "");
    p2["repository"]["vulnerabilityAlerts"]["totalCount"] = json!(101);
    let fake = fake
        .says("rateLimit", answer)
        .says("after:\"c100\"", p2)
        .says("vulnerabilityAlerts(first:100,states:OPEN", p1);
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!(repo.alerts.len(), 100);
    assert_eq!(repo.alerts_total, Some(101));
}

#[test]
fn empty_page_with_has_next_stops_pagination() {
    let (fake, mut saved) = first();
    let pulse_nodes: Vec<_> = (1..=30).map(|n| vuln(n, "LOW")).collect();
    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    answer["r0"]["vulnerabilityAlerts"] = json!({
        "totalCount": 50,
        "pageInfo": {"hasNextPage": true, "endCursor": "c30"},
        "nodes": pulse_nodes,
    });
    let fake = fake
        .says("rateLimit", answer)
        .says("after:\"c1\"", vuln_page(vec![], true, "c2"))
        .says("after:\"c2\"", vuln_page(vec![], true, "c2"))
        .says("vulnerabilityAlerts(first:100,states:OPEN", vuln_page(vec![], true, "c1"));
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(
        report.failed.iter().any(|(_, f)| matches!(f, Fault::Other(_))),
        "empty page with hasNextPage must stop cleanly: {report:?}"
    );
    let alert_pages =
        fake.asked().iter().filter(|q| q.contains("vulnerabilityAlerts(first:100")).count();
    assert_eq!(alert_pages, 1, "must stop on first empty page with hasNextPage: true");
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!(repo.alerts.len(), 30);
    assert_eq!(repo.alerts_total, Some(50));
}

#[test]
fn reader_with_nonzero_total_and_empty_nodes_is_not_hidden() {
    let (fake, mut saved) = first();
    let mut answer = pulse("aaaaaaa1", NOW - 100, vec![checks(1, "SUCCESS", "SUCCESS")]);
    answer["r0"]["viewerPermission"] = json!("READ");
    answer["r0"]["vulnerabilityAlerts"] = json!({
        "totalCount": 5,
        "pageInfo": {"hasNextPage": false},
        "nodes": [],
    });
    let fake = fake
        .says("rateLimit", answer)
        .fails("vulnerabilityAlerts(first:100,states:OPEN", Fault::Offline);
    let report = refresh(&fake, &mut saved, NOW + 60, &mut |_, _| {}).unwrap();
    assert!(report.failed.iter().any(|(_, f)| *f == Fault::Offline), "{report:?}");
    let repo = &saved.board.spaces[0].repos[0];
    assert_eq!(repo.alerts_total, Some(5));
    assert!(!repo.alerts_hidden);
}
