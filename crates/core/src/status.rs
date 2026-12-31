use crate::{Ci, Clock, Item, Kind, Repo, Severity};
use std::collections::HashMap;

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

fn build_deps(all: &[&Item], default_branch: Option<&str>) -> Vec<Vec<usize>> {
    let n = all.len();
    let mut adj = vec![Vec::new(); n];
    let mut by_stack: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
    let mut by_head: HashMap<&str, Vec<usize>> = HashMap::new();

    for (i, pr) in all.iter().enumerate() {
        if let Some(s) = pr.stack {
            by_stack.entry(s.number).or_default().push((s.position, i));
        }
        if let Some(head) = pr.head_ref.as_deref().filter(|s| !s.is_empty())
            && default_branch != Some(head)
            && pr.base_ref.as_deref() != Some(head)
        {
            by_head.entry(head).or_default().push(i);
        }
    }

    for members in by_stack.values_mut() {
        if members.len() < 2 {
            continue;
        }
        members.sort_unstable_by_key(|&(pos, _)| pos);
        let mut start = 0;
        let mut prev_group: Option<std::ops::Range<usize>> = None;
        while start < members.len() {
            let pos = members[start].0;
            let mut end = start + 1;
            while end < members.len() && members[end].0 == pos {
                end += 1;
            }
            if let Some(prev) = prev_group {
                if prev.len() == 1 || end - start == 1 {
                    for &(_, u) in &members[prev] {
                        for &(_, v) in &members[start..end] {
                            adj[u].push(v);
                        }
                    }
                } else {
                    // Virtual hub keeps edge count linear when adjacent stack positions tie.
                    let hub = adj.len();
                    adj.push(members[start..end].iter().map(|&(_, v)| v).collect());
                    for &(_, u) in &members[prev] {
                        adj[u].push(hub);
                    }
                }
            }
            prev_group = Some(start..end);
            start = end;
        }
    }

    for (child, pr) in all.iter().enumerate() {
        if let Some(base) = pr.base_ref.as_deref().filter(|s| !s.is_empty())
            && default_branch != Some(base)
            && let Some(parents) = by_head.get(base)
        {
            for &p in parents {
                if p != child {
                    adj[p].push(child);
                }
            }
        }
    }

    adj
}

fn tarjan_scc(adj: &[Vec<usize>]) -> (usize, Vec<usize>) {
    let n = adj.len();
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut tarjan_stack = Vec::new();
    let mut call_stack: Vec<(usize, usize)> = Vec::new();
    let mut scc = vec![usize::MAX; n];
    let mut next_index = 0usize;
    let mut scc_count = 0usize;

    for start in 0..n {
        if index[start] != usize::MAX {
            continue;
        }
        index[start] = next_index;
        low[start] = next_index;
        next_index += 1;
        tarjan_stack.push(start);
        on_stack[start] = true;
        call_stack.push((start, 0));

        while let Some((v, edge_i)) = call_stack.last_mut() {
            let v = *v;
            if *edge_i < adj[v].len() {
                let w = adj[v][*edge_i];
                *edge_i += 1;
                if index[w] == usize::MAX {
                    index[w] = next_index;
                    low[w] = next_index;
                    next_index += 1;
                    tarjan_stack.push(w);
                    on_stack[w] = true;
                    call_stack.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                call_stack.pop();
                if let Some(&(parent, _)) = call_stack.last() {
                    low[parent] = low[parent].min(low[v]);
                }
                if low[v] == index[v] {
                    while let Some(w) = tarjan_stack.pop() {
                        on_stack[w] = false;
                        scc[w] = scc_count;
                        if w == v {
                            break;
                        }
                    }
                    scc_count += 1;
                }
            }
        }
    }

    (scc_count, scc)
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
    let adj = build_deps(all, default_branch);
    if adj.iter().all(Vec::is_empty) {
        let mut out = subset.to_vec();
        out.sort_by_key(|pr| merge_rank(pr));
        return out;
    }

    let pos_in_all: HashMap<*const Item, usize> =
        all.iter().enumerate().map(|(i, &p)| (std::ptr::from_ref(p), i)).collect();
    let (scc_count, scc) = tarjan_scc(&adj);

    let mut dag = vec![Vec::new(); scc_count];
    for (u, neighbors) in adj.iter().enumerate() {
        let su = scc[u];
        for &w in neighbors {
            let sw = scc[w];
            if su != sw {
                dag[su].push(sw);
            }
        }
    }
    for neighbors in &mut dag {
        if neighbors.len() > 1 {
            neighbors.sort_unstable();
            neighbors.dedup();
        }
    }

    let mut in_subset = vec![Vec::new(); scc_count];
    let mut active_sccs = Vec::new();
    for (u, &pr) in subset.iter().enumerate() {
        let s = scc[pos_in_all[&std::ptr::from_ref(pr)]];
        if in_subset[s].is_empty() {
            active_sccs.push(s);
        }
        in_subset[s].push(u);
    }

    // Strict SCC reachability collapses cycles so dependents stay after them.
    let mut edges = vec![vec![]; n];
    let mut in_deg = vec![0usize; n];
    let mut seen = vec![0usize; scc_count];
    let mut stack = Vec::new();
    let mut stamp = 0usize;
    for s in active_sccs {
        if dag[s].is_empty() {
            continue;
        }
        stamp += 1;
        seen[s] = stamp;
        stack.extend(dag[s].iter().copied());
        while let Some(t) = stack.pop() {
            if seen[t] == stamp {
                continue;
            }
            seen[t] = stamp;
            if !in_subset[t].is_empty() {
                for &u in &in_subset[s] {
                    for &v in &in_subset[t] {
                        edges[u].push(v);
                        in_deg[v] += 1;
                    }
                }
            }
            stack.extend(dag[t].iter().copied());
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
