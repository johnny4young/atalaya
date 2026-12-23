use crate::{Clock, Level};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Snapshot {
    pub now: i64,
    pub last_visit: i64,
    pub spaces: Vec<Space>,
}

#[derive(Deserialize)]
pub struct Space {
    pub name: String,
    pub owner: String,
    pub repos: Vec<Repo>,
}

#[derive(Deserialize)]
pub struct Repo {
    pub name: String,
    pub main_failing: bool,
    pub release: Option<String>,
    pub released_at: Option<i64>,
    pub ahead: usize,
    pub release_pending: bool,
    pub last_commit: Option<i64>,
    pub ready: Vec<String>,
    pub alerts_on: bool,
    pub alerts: Vec<Alert>,
    pub batches: Vec<Batch>,
    pub items: Vec<Item>,
}

#[derive(Deserialize)]
pub struct Alert {
    pub package: String,
    pub severity: Severity,
    pub fixed_in: Option<String>,
    pub title: String,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Moderate,
    Low,
}

/// Issues opened together, minutes apart.
#[derive(Deserialize)]
pub struct Batch {
    pub at: i64,
    pub ids: Vec<String>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Pr,
    Issue,
    Commit,
    Release,
}

/// Declared in the order lists show them: what needs a look comes first.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Ci {
    Failure,
    Pending,
    Cancelled,
    Success,
}

#[derive(Deserialize)]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub opened: i64,
    pub touched: i64,
    #[serde(default)]
    pub closed: Option<i64>,
    #[serde(default)]
    pub merged: bool,
    #[serde(default)]
    pub ci: Option<Ci>,
    #[serde(default)]
    pub conflict: bool,
    #[serde(default)]
    pub labels: Vec<String>,
    /// Lines added plus removed.
    #[serde(default)]
    pub size: usize,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub images: usize,
    #[serde(default)]
    pub unchecked: usize,
}

impl Item {
    pub fn is_open(&self, kind: Kind) -> bool {
        self.kind == kind && self.closed.is_none()
    }
    pub fn is_bug(&self) -> bool {
        self.labels.iter().any(|l| l == "bug")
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
    Done,
    Unreleased,
}

impl Column {
    pub const ALL: [Column; 5] =
        [Column::Prs, Column::Issues, Column::Bugs, Column::Done, Column::Unreleased];

    pub fn title(self) -> &'static str {
        match self {
            Column::Prs => "PRs",
            Column::Issues => "Issues",
            Column::Bugs => "Bugs",
            Column::Done => "Terminado",
            Column::Unreleased => "Sin publicar",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum View {
    Status,
    Column(Column),
    History,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Since {
    #[default]
    LastVisit,
    Today,
    Week,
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

impl Repo {
    pub fn holds(&self, item: &Item, column: Column, from: i64) -> bool {
        match column {
            Column::Prs => item.is_open(Kind::Pr),
            Column::Issues => item.is_open(Kind::Issue),
            Column::Bugs => item.is_open(Kind::Issue) && item.is_bug(),
            Column::Done => {
                matches!(item.kind, Kind::Pr | Kind::Issue)
                    && item.closed.is_some_and(|t| t >= from)
            }
            Column::Unreleased => {
                item.kind == Kind::Commit && self.released_at.is_none_or(|t| item.touched > t)
            }
        }
    }

    pub fn count(&self, column: Column, from: i64) -> usize {
        match column {
            Column::Unreleased => self.ahead,
            _ => self.items.iter().filter(|i| self.holds(i, column, from)).count(),
        }
    }

    /// What opened and closed since `from`.
    pub fn delta(&self, column: Column, from: i64) -> Delta {
        let count = |f: &dyn Fn(&Item) -> bool| self.items.iter().filter(|i| f(i)).count();
        let kind = match column {
            Column::Done => return Delta::default(),
            Column::Unreleased if self.ahead == 0 => return Delta::default(),
            Column::Unreleased => {
                let opened = count(&|i| self.holds(i, column, from) && i.opened >= from);
                return Delta { opened, closed: 0 };
            }
            Column::Prs => Kind::Pr,
            Column::Issues | Column::Bugs => Kind::Issue,
        };
        let counts = |i: &Item| i.kind == kind && (column != Column::Bugs || i.is_bug());
        Delta {
            opened: count(&|i| counts(i) && i.opened >= from),
            closed: count(&|i| counts(i) && i.closed.is_some_and(|t| t >= from)),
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
    /// Row order. Ties always fall back to status, so what is broken stays on top.
    pub fn order(&self, sort: Sort, reversed: bool, clock: &Clock, from: i64) -> Vec<usize> {
        let status: Vec<(Level, usize)> = self
            .repos
            .iter()
            .map(|r| {
                let s = r.signals(clock);
                (Level::of(&s), usize::MAX - s.len())
            })
            .collect();
        let mut order: Vec<usize> = (0..self.repos.len()).collect();
        order.sort_by(|&a, &b| {
            let (x, y) = (&self.repos[a], &self.repos[b]);
            let main = match sort {
                Sort::Name => x.name.cmp(&y.name),
                Sort::Status => status[a].cmp(&status[b]),
                Sort::Column(c) => y.count(c, from).cmp(&x.count(c, from)),
                Sort::LastCommit => y.last_commit.cmp(&x.last_commit),
            };
            let main = if reversed { main.reverse() } else { main };
            main.then_with(|| status[a].cmp(&status[b]))
        });
        order
    }
}
