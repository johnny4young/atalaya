use crate::{Ci, Clock, Item, Kind, Repo, Severity};

const OLD_ISSUE_DAYS: i64 = 30;
const ASLEEP_DAYS: i64 = 14;

/// Worst first, so sorting by it puts what is broken on top.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Bad,
    Attention,
    Good,
}

/// Something that needs a look, with the PRs or issues it talks about.
#[derive(Clone, PartialEq, Debug)]
pub struct Signal {
    pub level: Level,
    pub text: String,
    pub ids: Vec<String>,
}

impl Level {
    pub fn of(signals: &[Signal]) -> Level {
        signals.iter().map(|s| s.level).min().unwrap_or(Level::Good)
    }
}

/// Two open PRs that change the same files, the easier one to merge first.
pub struct Clash<'a> {
    pub prs: [&'a Item; 2],
    pub files: Vec<&'a str>,
}

/// One PR in the suggested merge order, with the PRs and files it overlaps.
pub struct Overlap<'a> {
    pub pr: &'a Item,
    pub with: Vec<&'a str>,
    pub files: Vec<&'a str>,
}

/// Files every PR touches; sharing them says nothing about a real conflict.
fn is_noise(path: &str) -> bool {
    let p = path.to_lowercase();
    ["changelog", "locale", "localiz", ".xcstrings", "lock"].iter().any(|n| p.contains(n))
        || p.ends_with(".md")
}

pub(crate) fn merge_rank(pr: &Item) -> (bool, u8, usize) {
    let ci = match pr.ci {
        Some(Ci::Success) => 0,
        Some(Ci::Pending) => 1,
        _ => 2,
    };
    (pr.conflict, ci, pr.size)
}

impl Repo {
    pub fn failing_prs(&self) -> impl Iterator<Item = &Item> {
        self.open_prs().filter(|p| p.ci == Some(Ci::Failure))
    }

    /// Total open alerts when only a subset could be loaded.
    pub fn alerts_truncated(&self) -> Option<usize> {
        self.alerts_total.filter(|&total| total > self.alerts.len())
    }

    /// Nobody can tell whether it has alerts.
    pub fn hides_alerts(&self) -> bool {
        self.alerts_hidden && self.alerts.is_empty() && !self.unread
    }

    pub fn old_issues(&self, clock: &Clock) -> Vec<&Item> {
        let mut old: Vec<_> = self
            .items
            .iter()
            .filter(|i| i.is_open(Kind::Issue) && clock.now - i.opened > OLD_ISSUE_DAYS * 86_400)
            .collect();
        old.sort_by_key(|i| i.opened);
        old
    }

    pub fn clashes(&self) -> Vec<Clash<'_>> {
        let prs: Vec<_> = self.open_prs().filter(|p| !p.files.is_empty()).collect();
        let mut out = vec![];
        for (n, a) in prs.iter().enumerate() {
            for b in &prs[n + 1..] {
                let mut files: Vec<&str> = a
                    .files
                    .iter()
                    .filter(|f| !is_noise(f) && b.files.contains(f))
                    .map(String::as_str)
                    .collect();
                files.sort_unstable();
                files.dedup();
                if !files.is_empty() {
                    let mut pair = [*a, *b];
                    pair.sort_by_key(|p| merge_rank(p));
                    out.push(Clash { prs: pair, files });
                }
            }
        }
        out
    }

    /// PRs that clash with another one, in the suggested merge order, with peer ids and shared files.
    pub fn merge_order(&self) -> Vec<Overlap<'_>> {
        let clashes = self.clashes();
        let mut prs: Vec<&Item> = vec![];
        for pr in clashes.iter().flat_map(|c| c.prs) {
            if !prs.iter().any(|p| std::ptr::eq(*p, pr)) {
                prs.push(pr);
            }
        }
        prs.sort_by_key(|p| merge_rank(p));
        prs.into_iter()
            .map(|pr| {
                let mut with = vec![];
                let mut files = vec![];
                for c in &clashes {
                    let peer = match c.prs {
                        [a, b] if std::ptr::eq(a, pr) => Some(b.id.as_str()),
                        [a, b] if std::ptr::eq(b, pr) => Some(a.id.as_str()),
                        _ => None,
                    };
                    if let Some(id) = peer {
                        with.push(id);
                        files.extend(c.files.iter().copied());
                    }
                }
                files.sort_unstable();
                files.dedup();
                Overlap { pr, with, files }
            })
            .collect()
    }

    /// Everything that needs a look, most urgent first.
    pub fn signals(&self, clock: &Clock) -> Vec<Signal> {
        let lang = clock.lang;
        let ids = |items: &[&Item]| items.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        let bad = |text, ids| Signal { level: Level::Bad, text, ids };
        let mut out = vec![];
        if self.main_failing {
            out.push(bad(lang.main_failing().into(), vec![]));
        }
        let failing: Vec<_> = self.failing_prs().collect();
        if !failing.is_empty() {
            out.push(bad(lang.prs_failing(failing.len()), ids(&failing)));
        }
        let truncated = self.alerts_truncated();
        let high = self.alerts.iter().filter(|a| a.severity <= Severity::High).count();
        let mut attention = |text, ids| out.push(Signal { level: Level::Attention, text, ids });
        if high > 0 {
            let text = match truncated {
                Some(total) => {
                    format!("{} ({})", lang.high_alerts(high), lang.of(self.alerts.len(), total))
                }
                None => lang.high_alerts(high),
            };
            attention(text, vec![]);
        }
        let overlap: Vec<_> = self.merge_order().into_iter().map(|o| o.pr).collect();
        if !overlap.is_empty() {
            attention(lang.prs_overlap(overlap.len()), ids(&overlap));
        }
        if self.release_pending {
            attention(lang.unreleased(self.ahead), vec![]);
        }
        let old = self.old_issues(clock);
        if !old.is_empty() {
            attention(lang.issues_over_30_days(old.len()), ids(&old));
        }
        if self.last_commit.is_some_and(|t| clock.now - t > ASLEEP_DAYS * 86_400) {
            attention(lang.asleep().into(), vec![]);
        }
        if high == 0 {
            if let Some(total) = truncated {
                attention(lang.alerts_of(self.alerts.len(), total), vec![]);
            } else if !self.alerts.is_empty() {
                attention(lang.alerts(self.alerts.len()), vec![]);
            }
        }
        out
    }
}
