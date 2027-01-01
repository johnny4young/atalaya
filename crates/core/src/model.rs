use crate::{Clock, Level};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Snapshot {
    pub now: i64,
    pub last_visit: i64,
    pub spaces: Vec<Space>,
}

/// Treats explicit JSON `null` the same as a missing field.
pub fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(default)]
pub struct Group {
    pub name: String,
    #[serde(deserialize_with = "null_as_default")]
    pub repos: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Space {
    pub name: String,
    pub owner: String,
    pub repos: Vec<Repo>,
    /// Virtual space created from user-defined groups; never persisted as a real owner space.
    #[serde(skip)]
    pub group: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Repo {
    pub name: String,
    /// Set when it belongs to someone else: it holds only what I sent there and stays off the board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Its owner in the space with every repo, where they are of several.
    #[serde(skip)]
    pub from: Option<String>,
    pub main_failing: bool,
    pub release: Option<String>,
    pub released_at: Option<i64>,
    pub ahead: usize,
    pub release_pending: bool,
    pub last_commit: Option<i64>,
    pub ready: Vec<String>,
    pub alerts_on: bool,
    /// Without permission GitHub answers that there are none. A board that does not say it was
    /// kept before this was asked.
    #[serde(default = "yes")]
    pub alerts_hidden: bool,
    /// Chosen but still not read, so having nothing says nothing.
    #[serde(default)]
    pub unread: bool,
    pub alerts: Vec<Alert>,
    /// Open alerts on GitHub, when there are more than the ones loaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alerts_total: Option<usize>,
    pub batches: Vec<Batch>,
    pub items: Vec<Item>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Alert {
    /// GitHub's alert number within the repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<usize>,
    pub package: String,
    pub severity: Severity,
    pub fixed_in: Option<String>,
    pub title: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Moderate,
    Low,
}

/// Issues opened together, minutes apart.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Batch {
    pub at: i64,
    pub ids: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Pr,
    Issue,
    Commit,
    Release,
}

/// Declared in the order lists show them: what needs a look comes first.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Ci {
    Failure,
    Pending,
    Cancelled,
    Success,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    /// Who did it, when it was not me. Bots end in `[bot]`, as GitHub writes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub opened: i64,
    pub touched: i64,
    /// Last change of any kind on GitHub, comments included. 0 when it is not known.
    #[serde(default, skip_serializing_if = "never")]
    pub updated: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<i64>,
    #[serde(default, skip_serializing_if = "no")]
    pub merged: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<Ci>,
    #[serde(default, skip_serializing_if = "no")]
    pub conflict: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// Lines added plus removed.
    #[serde(default, skip_serializing_if = "zero")]
    pub size: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "zero")]
    pub images: usize,
    #[serde(default, skip_serializing_if = "zero")]
    pub unchecked: usize,
}

fn no(b: &bool) -> bool {
    !b
}

fn never(t: &i64) -> bool {
    *t == 0
}

fn zero(n: &usize) -> bool {
    *n == 0
}

impl Item {
    pub fn is_open(&self, kind: Kind) -> bool {
        self.kind == kind && self.closed.is_none()
    }
    pub fn is_bug(&self) -> bool {
        self.labels.iter().any(|l| l == "bug")
    }
    /// Someone else's, and not a bot's.
    pub fn by_person(&self) -> Option<&str> {
        self.by.as_deref().filter(|by| !by.ends_with("[bot]"))
    }
    /// Opened or closed inside the period.
    pub fn moved(&self, period: Period) -> bool {
        period.holds(self.opened) || self.closed.is_some_and(|t| period.holds(t))
    }
    /// The moment that matters for the item: when it closed, or when it last changed.
    pub fn when(&self) -> i64 {
        self.closed.unwrap_or(self.touched)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Column {
    Prs,
    Issues,
    Bugs,
    Commits,
    Merged,
    Unreleased,
}

impl Column {
    pub const COUNT: usize = 6;
    pub const ALL: [Column; Self::COUNT] = [
        Column::Prs,
        Column::Issues,
        Column::Bugs,
        Column::Commits,
        Column::Merged,
        Column::Unreleased,
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum View {
    Status,
    Column(Column),
    History,
    /// What others did in my repos, and what I did in theirs.
    Shared,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Since {
    #[default]
    LastVisit,
    Today,
    /// The last 24 hours.
    Day,
    ThisWeek,
    LastWeek,
    ThisMonth,
    LastMonth,
}

impl Since {
    pub const ALL: [Since; 7] = [
        Since::LastVisit,
        Since::Today,
        Since::Day,
        Since::ThisWeek,
        Since::LastWeek,
        Since::ThisMonth,
        Since::LastMonth,
    ];
}

/// From `from` up to, but not including, `to`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Period {
    pub from: i64,
    pub to: i64,
}

impl Period {
    pub fn holds(self, t: i64) -> bool {
        (self.from..self.to).contains(&t)
    }

    /// Runs until now, so what it holds is new.
    pub fn is_open(self) -> bool {
        self.to == i64::MAX
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Name,
    Status,
    Column(Column),
    LastCommit,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Delta {
    pub opened: usize,
    pub closed: usize,
}

impl std::ops::Add for Delta {
    type Output = Delta;
    fn add(self, o: Delta) -> Delta {
        Delta { opened: self.opened + o.opened, closed: self.closed + o.closed }
    }
}

fn yes() -> bool {
    true
}

impl Snapshot {
    /// Puts first a space with the repos of all the others, when there are several.
    /// Call `gather_groups` after `gather` so custom groups stay appended at the end.
    pub fn gather(&mut self) {
        self.spaces.retain(|s| !s.is_virtual());
        if self.spaces.len() < 2 {
            return;
        }
        let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for space in &self.spaces {
            for repo in space.own() {
                *counts.entry(repo.name.as_str()).or_default() += 1;
            }
        }
        let own = self.spaces.iter().flat_map(|s| s.own().iter().map(move |r| (s, r)));
        let mut repos: Vec<Repo> = own
            .map(|(space, repo)| {
                let twice = counts[repo.name.as_str()] > 1;
                let name = match twice {
                    true => format!("{}/{}", space.owner, repo.name),
                    false => repo.name.clone(),
                };
                Repo { name, from: Some(space.owner.clone()), ..repo.clone() }
            })
            .collect();
        repos.extend(self.spaces.iter().flat_map(|s| &s.repos[s.own().len()..]).cloned());
        self.spaces
            .insert(0, Space { name: String::new(), owner: String::new(), repos, group: false });
    }

    /// Appends materialized custom group spaces after `All` and real owner spaces.
    ///
    /// Never call `gather` or `gather_groups` on a persisted `Saved.board`; `Space.group` is
    /// skipped by serde and would reset to `false` on reload.
    pub fn gather_groups(&mut self, groups: &[Group]) {
        self.spaces.retain(|s| !s.is_group());
        if groups.is_empty() {
            return;
        }
        let mut by_key: HashMap<String, (String, &Repo)> = HashMap::new();
        for space in self.spaces.iter().filter(|s| !s.is_virtual()) {
            for (i, repo) in space.own().iter().enumerate() {
                by_key.insert(space.key_of(i), (space.owner.clone(), repo));
            }
        }
        let mut seen_groups = HashSet::from(["all".to_string()]);
        for space in self.spaces.iter().filter(|s| !s.is_virtual()) {
            seen_groups.insert(space.name.to_lowercase());
            seen_groups.insert(space.owner.to_lowercase());
        }
        let mut added = Vec::new();
        for group in groups {
            let name = group.name.trim();
            if name.is_empty() || !seen_groups.insert(name.to_lowercase()) {
                continue;
            }
            let mut seen_repos = HashSet::new();
            let mut matched = Vec::new();
            for raw in &group.repos {
                let key = raw.trim().to_lowercase();
                if !key.contains('/') {
                    continue;
                }
                if let Some((owner, repo)) = by_key.get(&key)
                    && seen_repos.insert(key)
                {
                    matched.push((owner.clone(), *repo));
                }
            }
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for (_, repo) in &matched {
                *counts.entry(repo.name.as_str()).or_default() += 1;
            }
            let repos = matched
                .into_iter()
                .map(|(owner, repo)| {
                    let name = match counts[repo.name.as_str()] > 1 {
                        true => format!("{owner}/{}", repo.name),
                        false => repo.name.clone(),
                    };
                    Repo { name, from: Some(owner), ..repo.clone() }
                })
                .collect();
            added.push(Space { name: name.to_string(), owner: String::new(), repos, group: true });
        }
        self.spaces.extend(added);
    }
}

impl Repo {
    /// Its name on GitHub, without the owner that tells two apart.
    pub fn plain_name(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or_default()
    }

    pub fn holds(&self, item: &Item, column: Column, period: Period) -> bool {
        match column {
            Column::Prs => item.is_open(Kind::Pr),
            Column::Issues => item.is_open(Kind::Issue),
            Column::Bugs => item.is_open(Kind::Issue) && item.is_bug(),
            Column::Commits => item.kind == Kind::Commit && period.holds(item.opened),
            Column::Merged => item.merged && item.closed.is_some_and(|t| period.holds(t)),
            Column::Unreleased => {
                item.kind == Kind::Commit && self.released_at.is_some_and(|t| item.touched > t)
            }
        }
    }

    pub fn count(&self, column: Column, period: Period) -> usize {
        match column {
            Column::Unreleased => self.ahead,
            _ => self.items.iter().filter(|i| self.holds(i, column, period)).count(),
        }
    }

    /// What opened and closed in the period.
    pub fn delta(&self, column: Column, period: Period) -> Delta {
        let count = |f: &dyn Fn(&Item) -> bool| self.items.iter().filter(|i| f(i)).count();
        let kind = match column {
            Column::Commits | Column::Merged => return Delta::default(),
            Column::Unreleased if self.ahead == 0 => return Delta::default(),
            Column::Unreleased => {
                let opened = count(&|i| self.holds(i, column, period) && period.holds(i.opened));
                return Delta { opened, closed: 0 };
            }
            Column::Prs => Kind::Pr,
            Column::Issues | Column::Bugs => Kind::Issue,
        };
        let counts = |i: &Item| i.kind == kind && (column != Column::Bugs || i.is_bug());
        Delta {
            opened: count(&|i| counts(i) && period.holds(i.opened)),
            closed: count(&|i| counts(i) && i.closed.is_some_and(|t| period.holds(t))),
        }
    }

    pub fn open_prs(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| i.is_open(Kind::Pr))
    }

    pub fn is_running(&self) -> bool {
        self.open_prs().any(|p| p.ci == Some(Ci::Pending))
    }
}

impl Space {
    /// The one with every repo. It has no name of its own, because that depends on the language.
    pub fn is_all(&self) -> bool {
        self.name.is_empty()
    }

    pub fn is_group(&self) -> bool {
        self.group
    }

    pub fn is_virtual(&self) -> bool {
        self.is_all() || self.is_group()
    }

    /// Canonical lowercase `owner/repo` key, safe for disambiguated twins in virtual spaces.
    pub fn key_of(&self, repo: usize) -> String {
        format!("{}/{}", self.owner_of(repo), self.repos[repo].plain_name()).to_lowercase()
    }

    /// The repos of the board; the ones after them belong to someone else.
    pub fn own(&self) -> &[Repo] {
        let n = self.repos.iter().take_while(|r| r.owner.is_none()).count();
        &self.repos[..n]
    }

    pub fn owner_of(&self, repo: usize) -> &str {
        let repo = &self.repos[repo];
        repo.owner.as_deref().or(repo.from.as_deref()).unwrap_or(&self.owner)
    }

    /// PRs and issues that others moved in my repos, or in one of them, and mine in other repos.
    pub fn shared(&self, repo: Option<&str>, period: Period) -> usize {
        let counts = |r: &Repo, i: &Item| {
            let ours = r.owner.is_some() || i.by_person().is_some();
            ours && matches!(i.kind, Kind::Pr | Kind::Issue) && i.moved(period)
        };
        let repos = match repo {
            Some(name) => self.own().iter().filter(|r| r.name == name).collect(),
            None => self.repos.iter().collect::<Vec<_>>(),
        };
        repos.iter().map(|r| r.items.iter().filter(|i| counts(r, i)).count()).sum()
    }

    /// Row order. Pinned repos stay on top; ties fall back to status so what is broken surfaces.
    pub fn order(
        &self,
        sort: Sort,
        reversed: bool,
        clock: &Clock,
        period: Period,
        pinned: &[String],
    ) -> Vec<usize> {
        let own = self.own();
        let pinned_set: HashSet<String> = if pinned.is_empty() {
            HashSet::new()
        } else {
            pinned.iter().map(|k| k.trim().to_lowercase()).filter(|k| k.contains('/')).collect()
        };
        let is_pinned: Vec<bool> = (0..own.len())
            .map(|i| !pinned_set.is_empty() && pinned_set.contains(&self.key_of(i)))
            .collect();
        let status: Vec<(Level, usize)> = own
            .iter()
            .map(|r| {
                let s = r.signals(clock);
                (Level::of(&s), usize::MAX - s.len())
            })
            .collect();
        let mut order: Vec<usize> = (0..status.len()).collect();
        order.sort_by(|&a, &b| {
            let (x, y) = (&self.repos[a], &self.repos[b]);
            let main = match sort {
                Sort::Name => x.name.cmp(&y.name),
                Sort::Status => status[a].cmp(&status[b]),
                Sort::Column(c) => y.count(c, period).cmp(&x.count(c, period)),
                Sort::LastCommit => y.last_commit.cmp(&x.last_commit),
            };
            let main = if reversed { main.reverse() } else { main };
            is_pinned[b].cmp(&is_pinned[a]).then(main).then_with(|| status[a].cmp(&status[b]))
        });
        order
    }
}
