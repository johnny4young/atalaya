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
    pub files: usize,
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

fn direct_dep(parent: &Item, child: &Item, default_branch: Option<&str>) -> bool {
    if let (Some(p), Some(c)) = (parent.stack, child.stack)
        && p.number == c.number
        && p.position < c.position
    {
        return true;
    }
    if let Some(base) = child.base_ref.as_deref().filter(|s| !s.is_empty())
        && default_branch != Some(base)
        && parent.head_ref.as_deref() == Some(base)
        && parent.base_ref.as_deref() != Some(base)
    {
        return true;
    }
    false
}

fn reachability(all: &[&Item], default_branch: Option<&str>) -> Vec<Vec<bool>> {
    let n = all.len();
    let mut reach = vec![vec![false; n]; n];
    for i in 0..n {
        for j in 0..n {
            if i != j && direct_dep(all[i], all[j], default_branch) {
                reach[i][j] = true;
            }
        }
    }
    for k in 0..n {
        for i in 0..n {
            if !reach[i][k] {
                continue;
            }
            for j in 0..n {
                if i != j && reach[k][j] {
                    reach[i][j] = true;
                }
            }
        }
    }
    reach
}

fn order_prs<'a>(
    subset: &[&'a Item],
    all: &[&'a Item],
    default_branch: Option<&str>,
) -> Vec<&'a Item> {
    let n = subset.len();
    if n <= 1 {
        return subset.to_vec();
    }
    let reach = reachability(all, default_branch);
    let idx: Vec<usize> = subset
        .iter()
        .map(|pr| all.iter().position(|a| std::ptr::eq(*a, *pr)).expect("own pr"))
        .collect();
    let mut edges = vec![vec![]; n];
    let mut in_deg = vec![0usize; n];
    for u in 0..n {
        for v in 0..n {
            // Strict precedence from reachability collapses cycles so dependents stay after them.
            if u != v && reach[idx[u]][idx[v]] && !reach[idx[v]][idx[u]] {
                edges[u].push(v);
                in_deg[v] += 1;
            }
        }
    }
    let mut done = vec![false; n];
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let next = (0..n)
            .filter(|&k| !done[k] && in_deg[k] == 0)
            .min_by_key(|&k| merge_rank(subset[k]))
            .expect("strict partial order is acyclic");
        done[next] = true;
        out.push(subset[next]);
        for &v in &edges[next] {
            in_deg[v] -= 1;
        }
    }
    out
}

impl Repo {
    pub fn failing_prs(&self) -> impl Iterator<Item = &Item> {
        self.open_prs().filter(|p| p.ci == Some(Ci::Failure))
    }

    pub fn is_stack_ready(&self, item: &Item) -> bool {
        let on_default = match (
            self.default_branch.as_deref().filter(|s| !s.is_empty()),
            item.base_ref.as_deref().filter(|s| !s.is_empty()),
        ) {
            (Some(def), Some(base)) => base == def,
            _ => true,
        };
        let bottom = item.stack.is_none_or(|s| {
            !self.open_prs().any(|other| {
                !std::ptr::eq(other, item)
                    && other.stack.is_some_and(|o| o.number == s.number && o.position < s.position)
            })
        });
        on_default && bottom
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

    fn ordered_clashes(&self) -> (Vec<&Item>, Vec<Clash<'_>>) {
        let all: Vec<_> = self.open_prs().collect();
        let prs: Vec<_> = all.iter().copied().filter(|p| !p.files.is_empty()).collect();
        let mut pairs = vec![];
        let mut unique: Vec<&Item> = vec![];
        for (n, a) in prs.iter().enumerate() {
            for b in &prs[n + 1..] {
                let files = a.files.iter().filter(|f| !is_noise(f) && b.files.contains(f)).count();
                if files > 0 {
                    pairs.push((*a, *b, files));
                    for pr in [*a, *b] {
                        if !unique.iter().any(|p| std::ptr::eq(*p, pr)) {
                            unique.push(pr);
                        }
                    }
                }
            }
        }
        let def = self.default_branch.as_deref().filter(|s| !s.is_empty());
        let ordered = order_prs(&unique, &all, def);
        let pos = |pr: &Item| ordered.iter().position(|p| std::ptr::eq(*p, pr)).expect("in order");
        let clashes = pairs
            .into_iter()
            .map(|(a, b, files)| {
                let pair = if pos(a) < pos(b) { [a, b] } else { [b, a] };
                Clash { prs: pair, files }
            })
            .collect();
        (ordered, clashes)
    }

    pub fn clashes(&self) -> Vec<Clash<'_>> {
        self.ordered_clashes().1
    }

    /// PRs that clash with another one, in the suggested merge order, with the ids they clash with.
    pub fn merge_order(&self) -> Vec<(&Item, Vec<&str>)> {
        let (ordered, clashes) = self.ordered_clashes();
        ordered
            .into_iter()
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
            attention(lang.high_alerts(high), vec![]);
        }
        let overlap: Vec<_> = self.merge_order().into_iter().map(|p| p.0).collect();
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
        if high == 0 && !self.alerts.is_empty() {
            attention(lang.alerts(self.alerts.len()), vec![]);
        }
        out
    }
}
