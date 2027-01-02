use crate::{Ci, Clock, Item, Kind, Repo, Severity};
use std::collections::HashSet;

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

/// Two open PRs that change the same files, in the suggested merge order.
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

    /// Whether `pr` is built on the branch of `other`, which then has to merge first.
    fn builds_on(&self, pr: &Item, other: &Item) -> bool {
        let stacked = matches!(
            (pr.stack, other.stack),
            (Some(a), Some(b)) if a.number == b.number && b.position < a.position
        );
        let chained = pr.base_ref.is_some()
            && pr.base_ref == other.head_ref
            && pr.base_ref != self.default_branch
            && !pr.base_ref.as_deref().is_some_and(|base| self.outlived(base));
        stacked || chained
    }

    /// Whether a PR of the branch was merged, so what goes into it now is not waiting for it.
    pub fn outlived(&self, branch: &str) -> bool {
        self.lasting.contains(branch)
            || self.items.iter().any(|i| i.merged && i.head_ref.as_deref() == Some(branch))
    }

    /// Whether it targets the default branch or the one its stack goes into, with no open PR
    /// under it.
    pub fn is_stack_ready(&self, pr: &Item) -> bool {
        let known = self.default_branch.is_some() && pr.base_ref.is_some();
        (!known || pr.stack.is_some_and(|s| s.on_base) || pr.base_ref == self.default_branch)
            && !self.open_prs().any(|other| self.builds_on(pr, other))
    }

    /// Open PRs, the easier one to merge first, but never before the ones it is built on.
    fn by_merge_order(&self) -> Vec<&Item> {
        let mut left: Vec<_> = self.open_prs().collect();
        left.sort_by_key(|pr| merge_rank(pr));
        let mut out = vec![];
        while !left.is_empty() {
            let below = |n: usize| left.iter().position(|other| self.builds_on(left[n], other));
            let free = (0..left.len()).find(|&n| below(n).is_none());
            let next = free.unwrap_or_else(|| {
                // Going down without end leads to branches that target each other: the easiest one.
                let down = std::iter::successors(Some(0), |&n| below(n));
                down.skip(left.len()).take(left.len()).min().unwrap_or(0)
            });
            out.push(left.remove(next));
        }
        out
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
        let order = self.by_merge_order();
        let sets: Vec<HashSet<&String>> = prs.iter().map(|p| p.files.iter().collect()).collect();
        let mut out = vec![];
        for (n, a) in prs.iter().enumerate() {
            for (b, theirs) in prs.iter().zip(&sets).skip(n + 1) {
                let mut files: Vec<&str> = a
                    .files
                    .iter()
                    .filter(|f| theirs.contains(f) && !is_noise(f))
                    .map(String::as_str)
                    .collect();
                files.sort_unstable();
                files.dedup();
                if !files.is_empty() {
                    let mut pair = [*a, *b];
                    pair.sort_by_key(|p| order.iter().position(|o| std::ptr::eq(*o, *p)));
                    out.push(Clash { prs: pair, files });
                }
            }
        }
        out
    }

    /// PRs that clash with another one, in the suggested merge order, with peer ids and shared files.
    pub fn merge_order(&self) -> Vec<Overlap<'_>> {
        let clashes = self.clashes();
        self.by_merge_order()
            .into_iter()
            .filter_map(|pr| {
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
                (!with.is_empty()).then_some(Overlap { pr, with, files })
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
        let high = self.alerts.iter().filter(|a| a.severity <= Severity::High).count();
        let mut attention = |text, ids| out.push(Signal { level: Level::Attention, text, ids });
        if high > 0 {
            let text = match self.alerts_total {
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
            if let Some(total) = self.alerts_total {
                attention(lang.alerts_of(self.alerts.len(), total), vec![]);
            } else if !self.alerts.is_empty() {
                attention(lang.alerts(self.alerts.len()), vec![]);
            }
        }
        out
    }
}
