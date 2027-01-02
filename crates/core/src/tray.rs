//! System tray and menu bar summary derived from a board snapshot.
use crate::{Clock, Level, Snapshot};
use std::cmp::Reverse;

/// Maximum number of flagged repositories listed directly in the tray menu.
pub const MAX_TRAY_REPOS: usize = 8;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TrayRepo {
    pub owner: String,
    pub repo: String,
    pub level: Level,
    pub signals: usize,
    pub detail: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TraySummary {
    pub level: Level,
    pub bad: usize,
    pub attention: usize,
    pub repos: Vec<TrayRepo>,
    pub overflow: usize,
    pub badge: Option<String>,
    pub summary_text: String,
    pub tooltip: String,
}

impl TraySummary {
    pub fn from_snapshot(snapshot: &Snapshot, clock: &Clock) -> Self {
        let mut bad = 0;
        let mut attention = 0;
        let mut repos = Vec::new();
        for (owner, repo) in snapshot.own_repos() {
            let signals = repo.signals(clock);
            let level = Level::of(&signals);
            match level {
                Level::Bad => bad += 1,
                Level::Attention => attention += 1,
                Level::Good => continue,
            }
            let detail = signals.first().map(|s| s.text.clone()).unwrap_or_default();
            repos.push(TrayRepo {
                owner: owner.into(),
                repo: repo.plain_name().into(),
                level,
                signals: signals.len(),
                detail,
            });
        }
        repos.sort_by(|a, b| {
            (a.level, Reverse(a.signals), a.owner.to_ascii_lowercase(), a.repo.to_ascii_lowercase())
                .cmp(&(
                    b.level,
                    Reverse(b.signals),
                    b.owner.to_ascii_lowercase(),
                    b.repo.to_ascii_lowercase(),
                ))
        });
        let total = repos.len();
        repos.truncate(MAX_TRAY_REPOS);
        let overflow = total.saturating_sub(MAX_TRAY_REPOS);
        let level = if bad > 0 {
            Level::Bad
        } else if attention > 0 {
            Level::Attention
        } else {
            Level::Good
        };
        let badge = match (bad, attention) {
            (0, 0) => None,
            (b, 0) => Some(b.to_string()),
            (0, a) => Some(a.to_string()),
            (b, a) => Some(format!("{b}·{a}")),
        };
        let lang = clock.lang;
        let summary_text = match (bad, attention) {
            (0, 0) => lang.no_warnings().to_string(),
            (b, 0) => lang.repos_failing(b),
            (0, a) => lang.repos_to_check(a),
            (b, a) => format!("{} · {}", lang.repos_failing(b), lang.repos_to_check(a)),
        };
        let tooltip = format!("Atalaya — {summary_text}");
        Self { level, bad, attention, repos, overflow, badge, summary_text, tooltip }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Alert, Ci, Group, Item, Kind, Lang, Repo, Severity, Space};

    const NOW: i64 = 1_760_000_000;

    fn clock(lang: Lang) -> Clock {
        Clock::new(NOW, NOW - 3600, jiff::tz::TimeZone::UTC, lang)
    }

    fn repo(name: &str) -> Repo {
        Repo { alerts_hidden: false, unread: false, ..Repo::empty(name) }
    }

    fn space(owner: &str, repos: Vec<Repo>) -> Space {
        Space { name: owner.into(), owner: owner.into(), repos, group: false }
    }

    fn pr(id: &str, ci: Option<Ci>) -> Item {
        Item {
            kind: Kind::Pr,
            id: id.into(),
            title: format!("PR {id}"),
            by: None,
            opened: NOW - 60,
            touched: NOW,
            updated: NOW,
            closed: None,
            merged: false,
            draft: false,
            ci,
            review: None,
            review_requested: false,
            conflict: false,
            labels: vec![],
            size: 0,
            files: vec![],
            images: 0,
            unchecked: 0,
            base_ref: None,
            head_ref: None,
            stack: None,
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

    #[test]
    fn clean_board_has_good_level_no_badge_and_localized_no_warnings() {
        let snap = Snapshot {
            now: NOW,
            last_visit: NOW - 3600,
            spaces: vec![space("ana", vec![repo("api"), repo("web")])],
        };
        let en = TraySummary::from_snapshot(&snap, &clock(Lang::En));
        assert_eq!(en.level, Level::Good);
        assert_eq!((en.bad, en.attention, en.overflow), (0, 0, 0));
        assert_eq!(en.badge, None);
        assert!(en.repos.is_empty());
        assert_eq!(en.summary_text, "No warnings");
        assert_eq!(en.tooltip, "Atalaya — No warnings");

        let es = TraySummary::from_snapshot(&snap, &clock(Lang::Es));
        assert_eq!(es.summary_text, "Sin avisos");
        assert_eq!(es.tooltip, "Atalaya — Sin avisos");
    }

    #[test]
    fn counts_bad_and_attention_and_skips_virtual_collab_and_unread() {
        let mut failing = repo("api");
        failing.main_failing = true;
        let mut warn = repo("web");
        warn.release_pending = true;
        warn.ahead = 3;
        let mut unread = repo("new");
        unread.unread = true;
        unread.main_failing = true;
        let mut collab = repo("ext");
        collab.owner = Some("someone".into());
        collab.main_failing = true;
        let mut org_bad = repo("svc");
        org_bad.items.push(pr("1", Some(Ci::Failure)));

        let mut snap = Snapshot {
            now: NOW,
            last_visit: NOW - 3600,
            spaces: vec![
                space("ana", vec![failing, warn, unread, collab]),
                space("org", vec![org_bad]),
            ],
        };
        snap.gather();
        snap.gather_groups(&[Group {
            name: "Focus".into(),
            repos: vec!["ana/api".into(), "org/svc".into()],
        }]);
        assert!(snap.spaces.iter().any(Space::is_all));
        assert!(snap.spaces.iter().any(Space::is_group));

        let en = TraySummary::from_snapshot(&snap, &clock(Lang::En));
        assert_eq!(en.level, Level::Bad);
        assert_eq!((en.bad, en.attention), (2, 1));
        assert_eq!(en.badge.as_deref(), Some("2·1"));
        assert_eq!(en.summary_text, "2 projects failing · 1 project to check");
        assert_eq!(en.tooltip, "Atalaya — 2 projects failing · 1 project to check");
        assert_eq!(en.repos.len(), 3);

        let es = TraySummary::from_snapshot(&snap, &clock(Lang::Es));
        assert_eq!(es.badge.as_deref(), Some("2·1"));
        assert_eq!(es.summary_text, "2 proyectos con fallas · 1 proyecto por atender");
        assert_eq!(es.tooltip, "Atalaya — 2 proyectos con fallas · 1 proyecto por atender");
    }

    #[test]
    fn badge_formats_single_category_counts() {
        let mut bad = repo("api");
        bad.main_failing = true;
        let mut bad2 = repo("cli");
        bad2.items.push(pr("2", Some(Ci::Failure)));
        let snap_bad = Snapshot {
            now: NOW,
            last_visit: NOW - 3600,
            spaces: vec![space("ana", vec![bad, bad2])],
        };
        let s = TraySummary::from_snapshot(&snap_bad, &clock(Lang::En));
        assert_eq!(s.level, Level::Bad);
        assert_eq!(s.badge.as_deref(), Some("2"));
        assert_eq!(s.summary_text, "2 projects failing");

        let mut att1 = repo("a");
        att1.alerts.push(alert(1, Severity::High));
        let mut att2 = repo("b");
        att2.release_pending = true;
        att2.ahead = 2;
        let mut att3 = repo("c");
        att3.last_commit = Some(NOW - 20 * 86_400);
        let snap_att = Snapshot {
            now: NOW,
            last_visit: NOW - 3600,
            spaces: vec![space("ana", vec![att1, att2, att3])],
        };
        let s = TraySummary::from_snapshot(&snap_att, &clock(Lang::En));
        assert_eq!(s.level, Level::Attention);
        assert_eq!(s.badge.as_deref(), Some("3"));
        assert_eq!(s.summary_text, "3 projects to check");
    }

    #[test]
    fn sorts_worst_first_and_caps_at_max_tray_repos() {
        let mut repos = Vec::new();
        for i in 0..10 {
            let mut r = repo(&format!("r{i:02}"));
            if i == 5 {
                // Worst: Bad with 2 signals
                r.main_failing = true;
                r.items.push(pr("1", Some(Ci::Failure)));
            } else if i == 2 {
                // Bad with 1 signal
                r.main_failing = true;
            } else {
                // Attention with 1 signal
                r.release_pending = true;
                r.ahead = 1;
            }
            repos.push(r);
        }
        let snap = Snapshot { now: NOW, last_visit: NOW - 3600, spaces: vec![space("ana", repos)] };
        let s = TraySummary::from_snapshot(&snap, &clock(Lang::En));
        assert_eq!((s.bad, s.attention), (2, 8));
        assert_eq!(s.repos.len(), MAX_TRAY_REPOS);
        assert_eq!(s.overflow, 2);
        assert_eq!(s.repos[0].repo, "r05");
        assert_eq!(s.repos[0].level, Level::Bad);
        assert_eq!(s.repos[0].signals, 2);
        assert_eq!(s.repos[0].detail, "main is failing");
        assert_eq!(s.repos[1].repo, "r02");
        assert_eq!(s.repos[1].level, Level::Bad);
        assert_eq!(s.repos[1].signals, 1);
        assert_eq!(s.repos[2].repo, "r00");
        assert_eq!(s.repos[2].level, Level::Attention);
    }
}
