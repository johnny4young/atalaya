//! Baseline comparison and tag routing for opt-in desktop notifications.
use crate::{Ci, Repo, Severity, Snapshot};
use std::collections::{HashMap, HashSet};

type RepoKey = (String, String);

/// Last observed state per own repo, used to emit only new transitions.
#[derive(Clone, Default, Debug)]
pub struct Baseline {
    repos: HashMap<RepoKey, RepoState>,
}

#[derive(Clone, Debug)]
struct RepoState {
    main_failing: bool,
    prs: HashMap<String, Option<Ci>>,
    /// Numbers of the Critical and High ones, once all of them were known.
    alerts: Option<HashSet<usize>>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Notice {
    MainFailing {
        owner: String,
        repo: String,
    },
    PrFailing {
        owner: String,
        repo: String,
        id: String,
        title: String,
    },
    HighAlert {
        owner: String,
        repo: String,
        number: usize,
        package: String,
        severity: Severity,
        title: String,
    },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum NoticeTarget<'a> {
    Repo { owner: &'a str, repo: &'a str },
    Pr { owner: &'a str, repo: &'a str, id: &'a str },
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Summary {
    pub main: usize,
    pub prs: usize,
    pub alerts: usize,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Coalesced<'a> {
    Single(&'a Notice),
    Many(Summary),
}

impl Notice {
    pub fn tag(&self) -> String {
        match self {
            Notice::MainFailing { owner, repo } => format!("repo:{owner}/{repo}"),
            Notice::PrFailing { owner, repo, id, .. } => format!("pr:{owner}/{repo}#{id}"),
            Notice::HighAlert { owner, repo, number, .. } => {
                format!("alert:{owner}/{repo}#{number}")
            }
        }
    }
}

impl RepoState {
    fn of(repo: &Repo, before: Option<&Self>) -> Self {
        let prs = repo.open_prs().map(|pr| (pr.id.clone(), pr.ci)).collect();
        let high = || repo.alerts.iter().filter(|a| is_high(a.severity)).map(|a| a.number);
        let whole = shows_alerts(repo) && repo.alerts_total.is_none();
        let alerts = whole.then(|| high().collect()).flatten().or_else(|| {
            // A list cut short forgets nothing: what it leaves out is still to be told apart.
            let mut known = before?.alerts.clone()?;
            known.extend(high().flatten());
            Some(known)
        });
        Self { main_failing: main_broke(repo), prs, alerts }
    }
}

impl Baseline {
    /// `failed` are the repos that were not read whole.
    pub fn advance(&mut self, snapshot: &Snapshot, failed: &HashSet<String>) {
        let failed: HashSet<String> = failed.iter().map(|k| k.to_ascii_lowercase()).collect();
        let mut next = HashMap::new();
        for (owner, repo) in own_repos(snapshot) {
            let key = repo_key(owner, repo.plain_name());
            let full = format!("{}/{}", key.0, key.1);
            // Block only a repo's first entry so partial initial reads never cause false alarms.
            let before = self.repos.get(&key);
            if failed.contains(&full) && before.is_none() {
                continue;
            }
            let state = RepoState::of(repo, before);
            next.insert(key, state);
        }
        self.repos = next;
    }
}

pub fn detect(baseline: &Baseline, snapshot: &Snapshot) -> Vec<Notice> {
    let mut notices = Vec::new();
    for (owner, repo) in own_repos(snapshot) {
        let name = repo.plain_name();
        let Some(prev) = baseline.repos.get(&repo_key(owner, name)) else { continue };
        if !prev.main_failing && main_broke(repo) {
            notices.push(Notice::MainFailing { owner: owner.into(), repo: name.into() });
        }
        for pr in repo.open_prs() {
            let was_failing = prev.prs.get(&pr.id).copied().flatten() == Some(Ci::Failure);
            if pr.ci == Some(Ci::Failure) && !was_failing {
                notices.push(Notice::PrFailing {
                    owner: owner.into(),
                    repo: name.into(),
                    id: pr.id.clone(),
                    title: pr.title.clone(),
                });
            }
        }
        let Some(known) = prev.alerts.as_ref().filter(|_| shows_alerts(repo)) else { continue };
        for alert in repo.alerts.iter().filter(|a| is_high(a.severity)) {
            if let Some(number) = alert.number.filter(|n| !known.contains(n)) {
                notices.push(Notice::HighAlert {
                    owner: owner.into(),
                    repo: name.into(),
                    number,
                    package: alert.package.clone(),
                    severity: alert.severity,
                    title: alert.title.clone(),
                });
            }
        }
    }
    notices
}

pub fn coalesce(notices: &[Notice]) -> Option<Coalesced<'_>> {
    match notices {
        [] => None,
        [one] => Some(Coalesced::Single(one)),
        many => {
            let mut summary = Summary::default();
            for notice in many {
                match notice {
                    Notice::MainFailing { .. } => summary.main += 1,
                    Notice::PrFailing { .. } => summary.prs += 1,
                    Notice::HighAlert { .. } => summary.alerts += 1,
                }
            }
            Some(Coalesced::Many(summary))
        }
    }
}

pub fn parse_tag(tag: &str) -> Option<NoticeTarget<'_>> {
    let alert = || tag.strip_prefix("alert:")?.split_once('#').map(|(full, _)| full);
    if let Some(full) = tag.strip_prefix("repo:").or_else(alert) {
        let (owner, repo) = split_repo(full)?;
        return Some(NoticeTarget::Repo { owner, repo });
    }
    if let Some(rest) = tag.strip_prefix("pr:") {
        let (full, id) = rest.split_once('#')?;
        let (owner, repo) = split_repo(full)?;
        let digits = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
        return digits.then_some(NoticeTarget::Pr { owner, repo, id });
    }
    None
}

fn split_repo(full: &str) -> Option<(&str, &str)> {
    let (owner, repo) = full.split_once('/')?;
    (!owner.is_empty() && !repo.is_empty() && !repo.contains('/')).then_some((owner, repo))
}

fn repo_key(owner: &str, repo: &str) -> RepoKey {
    (owner.to_ascii_lowercase(), repo.to_ascii_lowercase())
}

fn main_broke(repo: &Repo) -> bool {
    repo.main_failing && !repo.main_cancelled
}

fn shows_alerts(repo: &Repo) -> bool {
    repo.alerts_on && !repo.alerts_hidden
}

fn is_high(severity: Severity) -> bool {
    matches!(severity, Severity::Critical | Severity::High)
}

fn own_repos(snapshot: &Snapshot) -> impl Iterator<Item = (&str, &Repo)> {
    snapshot.spaces.iter().filter(|space| !space.is_all()).flat_map(|space| {
        space
            .own()
            .iter()
            .enumerate()
            .filter(|(_, repo)| !repo.unread)
            .map(move |(r, repo)| (space.owner_of(r), repo))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Alert, Item, Kind, Space};

    fn pr(id: &str, title: &str, ci: Option<Ci>) -> Item {
        Item {
            kind: Kind::Pr,
            id: id.into(),
            title: title.into(),
            by: None,
            opened: 10,
            touched: 10,
            updated: 10,
            closed: None,
            merged: false,
            ci,
            conflict: false,
            labels: vec![],
            size: 0,
            files: vec![],
            images: 0,
            unchecked: 0,
        }
    }

    fn alert(number: usize, severity: Severity) -> Alert {
        Alert {
            number: Some(number),
            package: "openssl".into(),
            severity,
            fixed_in: None,
            title: format!("alert {number}"),
        }
    }

    fn repo(name: &str) -> Repo {
        Repo {
            name: name.into(),
            owner: None,
            from: None,
            main_failing: false,
            main_cancelled: false,
            release: None,
            released_at: None,
            ahead: 0,
            release_pending: false,
            last_commit: None,
            ready: vec![],
            alerts_on: true,
            alerts_hidden: false,
            unread: false,
            alerts: vec![],
            alerts_total: None,
            batches: vec![],
            items: vec![],
        }
    }

    fn board(spaces: Vec<Space>) -> Snapshot {
        let mut s = Snapshot { now: 100, last_visit: 50, spaces };
        s.gather();
        s
    }

    fn baseline(snapshot: &Snapshot) -> Baseline {
        let mut baseline = Baseline::default();
        baseline.advance(snapshot, &HashSet::new());
        baseline
    }

    fn alone(repo: &Repo) -> Snapshot {
        board(vec![Space {
            name: "Personal".into(),
            owner: "ana".into(),
            repos: vec![repo.clone()],
        }])
    }

    fn alerts_told(baseline: &Baseline, repo: &Repo) -> Vec<String> {
        let title = |notice| match notice {
            Notice::HighAlert { title, .. } => title,
            other => panic!("{other:?}"),
        };
        detect(baseline, &alone(repo)).into_iter().map(title).collect()
    }

    #[test]
    fn first_run_and_unread_repos_are_silent() {
        let mut r = repo("api");
        r.main_failing = true;
        r.items.push(pr("1", "broken", Some(Ci::Failure)));
        r.alerts.push(alert(1, Severity::Critical));
        let mut unread = repo("new");
        unread.unread = true;
        unread.main_failing = true;
        let snap = board(vec![Space {
            name: "Personal".into(),
            owner: "ana".into(),
            repos: vec![r, unread],
        }]);

        let mut base = Baseline::default();
        assert!(detect(&base, &snap).is_empty(), "empty baseline emits nothing");
        base.advance(&snap, &HashSet::new());

        let mut next = snap.clone();
        next.spaces[0].repos[1].unread = false;
        assert!(detect(&base, &next).is_empty(), "first read of an unread repo is silent");
    }

    #[test]
    fn skips_collaborations_and_dedups_all_space() {
        let mut own = repo("app");
        let mut collab = repo("ext");
        collab.owner = Some("someone".into());
        let first = board(vec![
            Space {
                name: "Personal".into(),
                owner: "ana".into(),
                repos: vec![own.clone(), collab.clone()],
            },
            Space { name: "org".into(), owner: "org".into(), repos: vec![repo("app")] },
        ]);
        assert!(first.spaces[0].is_all());

        let mut base = baseline(&first);
        own.main_failing = true;
        collab.main_failing = true;
        let mut org_app = repo("app");
        org_app.main_failing = true;
        let next = board(vec![
            Space { name: "Personal".into(), owner: "ana".into(), repos: vec![own, collab] },
            Space { name: "org".into(), owner: "org".into(), repos: vec![org_app] },
        ]);

        let notices = detect(&base, &next);
        assert_eq!(
            notices,
            vec![
                Notice::MainFailing { owner: "ana".into(), repo: "app".into() },
                Notice::MainFailing { owner: "org".into(), repo: "app".into() },
            ]
        );
        base.advance(&next, &HashSet::new());
        assert!(detect(&base, &next).is_empty(), "repeat failure is suppressed");
    }

    #[test]
    fn detects_pr_transitions_new_failing_pr_and_reentry() {
        let mut r = repo("web");
        r.items.push(pr("1", "was passing", Some(Ci::Success)));
        r.items.push(pr("2", "already failing", Some(Ci::Failure)));
        let first =
            board(vec![Space { name: "Personal".into(), owner: "ana".into(), repos: vec![r] }]);
        let mut base = baseline(&first);

        let mut r2 = repo("web");
        r2.items.push(pr("1", "was passing", Some(Ci::Failure)));
        r2.items.push(pr("2", "already failing", Some(Ci::Failure)));
        r2.items.push(pr("3", "brand new failing", Some(Ci::Failure)));
        let second =
            board(vec![Space { name: "Personal".into(), owner: "ana".into(), repos: vec![r2] }]);
        assert_eq!(
            detect(&base, &second),
            vec![
                Notice::PrFailing {
                    owner: "ana".into(),
                    repo: "web".into(),
                    id: "1".into(),
                    title: "was passing".into()
                },
                Notice::PrFailing {
                    owner: "ana".into(),
                    repo: "web".into(),
                    id: "3".into(),
                    title: "brand new failing".into()
                },
            ]
        );
        base.advance(&second, &HashSet::new());

        let mut r3 = repo("web");
        r3.items.push(pr("1", "was passing", Some(Ci::Pending)));
        let third =
            board(vec![Space { name: "Personal".into(), owner: "ana".into(), repos: vec![r3] }]);
        base.advance(&third, &HashSet::new());

        let mut r4 = repo("web");
        r4.items.push(pr("1", "was passing", Some(Ci::Failure)));
        let fourth =
            board(vec![Space { name: "Personal".into(), owner: "ana".into(), repos: vec![r4] }]);
        assert_eq!(
            detect(&base, &fourth),
            vec![Notice::PrFailing {
                owner: "ana".into(),
                repo: "web".into(),
                id: "1".into(),
                title: "was passing".into()
            }]
        );
    }

    #[test]
    fn only_new_high_alerts_of_a_list_known_whole_notify() {
        let high = |numbers: std::ops::Range<usize>| -> Vec<Alert> {
            numbers.map(|n| alert(n, Severity::High)).collect()
        };
        let new_ones = |before: &Repo, after: &Repo| alerts_told(&baseline(&alone(before)), after);

        // Same package and title, and more than the first page GitHub gives.
        let before = Repo { alerts: high(0..40), ..repo("api") };
        let mut after = Repo { alerts: high(0..41), ..repo("api") };
        after.alerts.push(alert(50, Severity::Moderate));
        after.alerts.push(alert(51, Severity::Low));
        assert_eq!(new_ones(&before, &after), ["alert 40"]);
        assert!(new_ones(&after, &before).is_empty());

        let mut unnumbered = before.clone();
        unnumbered.alerts[0].number = None;
        for (why, unknown) in [
            ("off", Repo { alerts_on: false, ..repo("api") }),
            ("hidden", Repo { alerts_hidden: true, ..repo("api") }),
            ("cut short", Repo { alerts_total: Some(300), ..before.clone() }),
            ("kept without numbers", unnumbered),
        ] {
            assert!(new_ones(&unknown, &after).is_empty(), "{why}");
        }
    }

    #[test]
    fn an_alert_left_out_of_a_list_cut_short_notifies_when_it_is_read() {
        let of = |numbers: std::ops::Range<usize>| Repo {
            alerts: numbers.map(|n| alert(n, Severity::High)).collect(),
            ..repo("api")
        };
        let hidden = Repo { alerts_hidden: true, ..repo("api") };
        let cut = Repo { alerts_total: Some(42), ..of(0..41) };
        for (missed, told) in [(hidden, vec!["alert 40", "alert 41"]), (cut, vec!["alert 41"])] {
            let mut base = baseline(&alone(&of(0..40)));
            base.advance(&alone(&missed), &HashSet::new());
            assert_eq!(alerts_told(&base, &of(0..42)), told);
        }
    }

    #[test]
    fn a_cancelled_run_on_main_is_not_a_failure() {
        let good = repo("api");
        let cancelled = Repo { main_failing: true, main_cancelled: true, ..good.clone() };
        let failing = Repo { main_failing: true, ..good.clone() };
        let mut base = baseline(&alone(&good));
        assert!(detect(&base, &alone(&cancelled)).is_empty());
        base.advance(&alone(&cancelled), &HashSet::new());
        assert_eq!(
            detect(&base, &alone(&failing)),
            [Notice::MainFailing { owner: "ana".into(), repo: "api".into() }]
        );
    }

    #[test]
    fn failed_blocks_first_entry_but_allows_existing_repo_updates() {
        let mut base = Baseline::default();
        let r_new = repo("fresh");
        let r_mixed = repo("MyRepo");
        let mut r_old = repo("old");
        let first = board(vec![Space {
            name: "Personal".into(),
            owner: "ana".into(),
            repos: vec![r_new.clone(), r_mixed.clone(), r_old.clone()],
        }]);
        let mut failed = HashSet::new();
        failed.insert("ana/fresh".into());
        failed.insert("ana/MyRepo".into());
        base.advance(&first, &failed);

        let mut r_new_fail = r_new;
        r_new_fail.main_failing = true;
        let mut r_mixed_fail = r_mixed;
        r_mixed_fail.main_failing = true;
        r_old.main_failing = true;
        let second = board(vec![Space {
            name: "Personal".into(),
            owner: "ana".into(),
            repos: vec![r_new_fail, r_mixed_fail, r_old],
        }]);
        assert_eq!(
            detect(&base, &second),
            vec![Notice::MainFailing { owner: "ana".into(), repo: "old".into() }],
            "failed initial read did not baseline fresh or mixed-case MyRepo, while old still detects"
        );
        let mut failed_old = HashSet::new();
        failed_old.insert("ANA/old".into());
        failed_old.insert("ANA/myrepo".into());
        base.advance(&second, &failed_old);
        assert!(
            detect(&base, &second).is_empty(),
            "existing repos still advance on partial failure"
        );
    }

    #[test]
    fn removed_and_readded_repo_is_silent() {
        let first = board(vec![Space {
            name: "Personal".into(),
            owner: "ana".into(),
            repos: vec![repo("api")],
        }]);
        let mut base = baseline(&first);
        let empty =
            board(vec![Space { name: "Personal".into(), owner: "ana".into(), repos: vec![] }]);
        base.advance(&empty, &HashSet::new());

        let mut readded = repo("api");
        readded.main_failing = true;
        let back = board(vec![Space {
            name: "Personal".into(),
            owner: "ana".into(),
            repos: vec![readded],
        }]);
        assert!(detect(&base, &back).is_empty());
    }

    #[test]
    fn coalesces_and_round_trips_tags() {
        let m = Notice::MainFailing { owner: "ana".into(), repo: "api".into() };
        let p = Notice::PrFailing {
            owner: "ana".into(),
            repo: "api".into(),
            id: "7".into(),
            title: "fix".into(),
        };
        let a = Notice::HighAlert {
            owner: "ana".into(),
            repo: "api".into(),
            number: 3,
            package: "serde".into(),
            severity: Severity::Critical,
            title: "vuln".into(),
        };
        assert_eq!(coalesce(&[]), None);
        assert_eq!(coalesce(std::slice::from_ref(&m)), Some(Coalesced::Single(&m)));
        assert_eq!(
            coalesce(&[m.clone(), p.clone(), a.clone()]),
            Some(Coalesced::Many(Summary { main: 1, prs: 1, alerts: 1 }))
        );
        assert_eq!(parse_tag(&m.tag()), Some(NoticeTarget::Repo { owner: "ana", repo: "api" }));
        assert_eq!(
            parse_tag(&p.tag()),
            Some(NoticeTarget::Pr { owner: "ana", repo: "api", id: "7" })
        );
        assert_eq!(parse_tag(&a.tag()), Some(NoticeTarget::Repo { owner: "ana", repo: "api" }));
        assert_eq!(parse_tag("enabled"), None);
        assert_eq!(parse_tag("summary"), None);
        assert_eq!(a.tag(), "alert:ana/api#3", "two alerts of a repo do not replace each other");
        assert_eq!(parse_tag("repo:bad"), None);
        assert_eq!(parse_tag("pr:ana/api#"), None);
    }
}
