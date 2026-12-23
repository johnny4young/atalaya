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

impl Level {
    pub fn of(signals: &[(Level, String)]) -> Level {
        signals.iter().map(|s| s.0).min().unwrap_or(Level::Good)
    }
}

/// Two open PRs that change the same files, the easier one to merge first.
pub struct Clash<'a> {
    pub prs: [&'a Item; 2],
    pub files: usize,
}

pub(crate) fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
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
                let files = a.files.iter().filter(|f| !is_noise(f) && b.files.contains(f)).count();
                if files > 0 {
                    let mut pair = [*a, *b];
                    pair.sort_by_key(|p| merge_rank(p));
                    out.push(Clash { prs: pair, files });
                }
            }
        }
        out
    }

    /// PRs that clash with another one, in the suggested merge order, with the ids they clash with.
    pub fn merge_order(&self) -> Vec<(&Item, Vec<&str>)> {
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
                let with = clashes.iter().filter_map(|c| match c.prs {
                    [a, b] if std::ptr::eq(a, pr) => Some(b.id.as_str()),
                    [a, b] if std::ptr::eq(b, pr) => Some(a.id.as_str()),
                    _ => None,
                });
                (pr, with.collect())
            })
            .collect()
    }

    /// Everything that needs a look, most urgent first.
    pub fn signals(&self, clock: &Clock) -> Vec<(Level, String)> {
        let mut out = vec![];
        if self.main_failing {
            out.push((Level::Bad, "main está fallando".into()));
        }
        let failing = self.failing_prs().count();
        if failing > 0 {
            out.push((Level::Bad, plural(failing, "PR fallando", "PRs fallando")));
        }
        let high = self.alerts.iter().filter(|a| a.severity <= Severity::High).count();
        let mut attention = |text| out.push((Level::Attention, text));
        if high > 0 {
            attention(plural(high, "alerta alta", "alertas altas"));
        }
        let crossing = self.merge_order().len();
        if crossing > 0 {
            attention(format!("{crossing} PRs se cruzan"));
        }
        if self.release_pending {
            attention(format!("{} sin publicar", self.ahead));
        }
        let old = self.old_issues(clock).len();
        if old > 0 {
            attention(format!("{} de hace +30 días", plural(old, "issue", "issues")));
        }
        if self.last_commit.is_none_or(|t| clock.now - t > ASLEEP_DAYS * 86_400) {
            attention("Dormido".into());
        }
        if high == 0 && !self.alerts.is_empty() {
            attention(plural(self.alerts.len(), "alerta", "alertas"));
        }
        out
    }
}
