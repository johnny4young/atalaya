use crate::{
    columns::{COUNT, Columns},
    icons::Icon,
    palette::Tone,
};
use atalaya_core::{Clock, Column, Delta, Item, Kind, Level, Period, Repo, Sort, Space, View};
use gpui_kit::{FontWeight, SharedString};

pub const CHIP: f32 = 25.;
const CHIPS: usize = 8;
/// Room for the five CI states with their counts, kept free so columns stay put when one appears.
const ALL_STATES: f32 = 190.;

/// A value that remembers when it last changed, so only that change is animated.
#[derive(Clone, PartialEq, Debug)]
pub struct Live<T> {
    pub value: T,
    /// Refresh that changed it; 0 when it never did.
    pub id: u64,
    pub grew: bool,
}

impl<T: PartialEq> Live<T> {
    fn new(value: T, before: Option<&Live<T>>, refresh: u64, grew: bool) -> Self {
        match before {
            Some(b) if b.value == value => Self { value, id: b.id, grew: b.grew },
            Some(_) => Self { value, id: refresh, grew },
            None => Self { value, id: 0, grew },
        }
    }
}

pub type Mark = (Icon, Tone);

pub struct Cell {
    pub count: usize,
    pub text: Live<SharedString>,
    pub opened: Live<SharedString>,
    pub closed: Live<SharedString>,
}

pub struct Chip {
    pub key: SharedString,
    pub mark: Live<Mark>,
    pub count: Option<Live<SharedString>>,
    pub label: SharedString,
}

pub struct Row {
    /// `None` is the totals row.
    pub repo: Option<SharedString>,
    pub name: SharedString,
    pub name_w: f32,
    pub mark: Option<Live<Mark>>,
    pub tone: Tone,
    pub reason: Live<SharedString>,
    pub more: Live<SharedString>,
    pub all_reasons: SharedString,
    pub status_w: f32,
    pub cells: [Cell; Column::COUNT],
    pub chips: Vec<Chip>,
    pub release: SharedString,
    pub release_tone: Tone,
    pub last_commit: SharedString,
    /// Row it slid from, and the refresh that moved it.
    pub from: usize,
    pub moved: u64,
}

/// Everything the board shows, worked out once per change instead of once per frame.
pub struct Frame {
    pub rows: Vec<Row>,
    pub widths: Widths,
    /// Room the release tag takes inside its column.
    pub release: f32,
    /// Room kept for CI states that no PR has now.
    pub spare: f32,
    pub needed: [f32; COUNT],
}

pub struct Input<'a> {
    pub space: &'a Space,
    pub clock: &'a Clock,
    pub period: Period,
    pub sort: Sort,
    pub reversed: bool,
    pub refresh: u64,
    pub before: Option<&'a Frame>,
    pub measure: &'a dyn Fn(&str, f32, FontWeight) -> f32,
}

/// Parts of a number cell, the same in every row.
#[derive(Clone, Copy)]
pub struct Widths {
    pub pill: f32,
    pub opened: [f32; Column::COUNT],
    pub closed: [f32; Column::COUNT],
}

impl Widths {
    pub fn cell(&self, column: Column) -> f32 {
        let (opened, closed) = (self.opened[slot(column)], self.closed[slot(column)]);
        match column {
            Column::Commits | Column::Merged => self.pill,
            Column::Unreleased => self.pill + 6. + opened,
            _ => self.pill + 6. + opened + closed,
        }
    }
}

impl Frame {
    pub fn new(input: Input) -> Self {
        let Input { space, clock, period, sort, reversed, refresh, before, measure } = input;
        let order = space.order(sort, reversed, clock, period);
        let mut rows = vec![totals(&input, before.and_then(|f| f.rows.first()))];
        for (n, &index) in order.iter().enumerate() {
            let repo = &space.repos[index];
            let was = before.and_then(|f| {
                let same = |r: &Row| r.repo.as_ref().is_some_and(|name| *name == repo.name);
                f.rows.iter().position(same).map(|i| (i, &f.rows[i]))
            });
            let mut row = repo_row(&input, repo, was.map(|w| w.1));
            (row.from, row.moved) = match was {
                Some((i, _)) if i != n + 1 => (i, refresh),
                Some((_, w)) => (w.from, w.moved),
                None => (n + 1, 0),
            };
            rows.push(row);
        }

        let widest = |f: &dyn Fn(&Row) -> f32| rows.iter().map(f).fold(0., f32::max);
        let bold = FontWeight::SEMIBOLD;
        let pill = widest(&|r| {
            r.cells.iter().map(|c| measure(&c.text.value, 16., bold)).fold(0., f32::max)
        });
        // Never narrower than two digits, so a first change does not push the columns.
        let changes = |weight: FontWeight, text: &dyn Fn(&Cell) -> SharedString| {
            let least = measure("+99", 13., weight);
            Column::ALL.map(|c| {
                widest(&|r| measure(&text(&r.cells[slot(c)]), 13., weight)).max(least) + 5.
            })
        };
        let widths = Widths {
            pill: (pill + 18.).max(50.),
            opened: changes(bold, &|c| c.opened.value.clone()),
            closed: changes(FontWeight::NORMAL, &|c| c.closed.value.clone()),
        };
        let release = widest(&|r| measure(&r.release, 13., FontWeight::NORMAL)) + 4.;
        // The sort arrow falls in the margin between two titles; only the last one has none.
        let head = |text: &str| measure(text, 13., FontWeight::NORMAL) + 20.;
        let chips = widest(&|r| chips_width(r, measure));
        let mut needed = [0.; COUNT];
        needed[0] = widest(&|r| r.name_w).max(110.) + 8.;
        needed[1] = widest(&|r| r.status_w) + 8.;
        for (i, column) in Column::ALL.into_iter().enumerate() {
            let extra = match column {
                Column::Prs => chips.max(ALL_STATES) + 4.,
                Column::Unreleased => release,
                _ => 0.,
            };
            needed[i + 2] = (widths.cell(column) + extra).max(head(clock.lang.column(column))) + 8.;
        }
        needed[COUNT - 1] = widest(&|r| measure(&r.last_commit, 13., FontWeight::NORMAL) + 20.)
            .max(head(clock.lang.last_commit()) + 18.);
        Self { rows, widths, release, spare: (ALL_STATES - chips).max(0.), needed }
    }

    pub fn row_of(&self, repo: Option<&str>) -> Option<usize> {
        self.rows.iter().position(|r| r.repo.as_deref() == repo)
    }

    /// Where the selection box goes: x, y, width and height inside the rows area.
    /// Collaborations have no cell of their own.
    pub fn place(&self, at: (usize, View), columns: &Columns, row_h: f32) -> Option<[f32; 4]> {
        let (index, view) = at;
        let row = &self.rows[index];
        let (x, w, h) = match view {
            View::History => (columns.x[0], row.name_w, row_h.min(40.) - 4.),
            View::Status => {
                (columns.x[1], row.status_w.min(columns.w[1] - 8.), row_h.min(40.) - 4.)
            }
            View::Column(c) => (columns.x[2 + slot(c)], self.widths.cell(c), 30.),
            View::Shared => return None,
        };
        Some([x, index as f32 * row_h + (row_h - h) / 2., w, h])
    }
}

pub fn slot(column: Column) -> usize {
    Column::ALL.iter().position(|c| *c == column).expect("every column is listed")
}

fn chips_width(row: &Row, measure: &dyn Fn(&str, f32, FontWeight) -> f32) -> f32 {
    let one = |c: &Chip| match &c.count {
        Some(n) => 18. + 3. + measure(&n.value, 13., FontWeight::NORMAL) + 8.,
        None => CHIP,
    };
    row.chips.iter().map(one).sum()
}

fn cells(
    input: &Input,
    before: Option<&Row>,
    of: impl Fn(Column) -> (usize, Delta, bool),
) -> [Cell; Column::COUNT] {
    Column::ALL.map(|column| {
        let (count, delta, known) = of(column);
        let was = before.map(|r| &r.cells[slot(column)]);
        let sign = |sign: &str, n: usize| match n {
            0 => SharedString::default(),
            n => format!("{sign}{n}").into(),
        };
        let text = if known { count.to_string().into() } else { "–".into() };
        let grew = was.is_none_or(|w| count >= w.count);
        Cell {
            count,
            text: Live::new(text, was.map(|w| &w.text), input.refresh, grew),
            opened: Live::new(sign("+", delta.opened), was.map(|w| &w.opened), input.refresh, true),
            closed: Live::new(sign("−", delta.closed), was.map(|w| &w.closed), input.refresh, true),
        }
    })
}

fn totals(input: &Input, before: Option<&Row>) -> Row {
    let Input { space, clock, period, refresh, measure, .. } = *input;
    let repos = space.own();
    let lang = clock.lang;
    let levels: Vec<Level> = repos.iter().map(|r| Level::of(&r.signals(clock))).collect();
    let say = |level, text: &str| {
        let n = levels.iter().filter(|l| **l == level).count();
        (n > 0).then(|| format!("{n} {text}"))
    };
    let parts: Vec<_> = [say(Level::Bad, lang.failing()), say(Level::Attention, lang.to_check())]
        .into_iter()
        .flatten()
        .collect();
    let reason = if parts.is_empty() { lang.up_to_date().into() } else { parts.join(", ") };
    let status_w = 34. + measure(&reason, 14., FontWeight::NORMAL) + 12.;

    let open: Vec<_> = repos.iter().flat_map(Repo::open_prs).map(|i| (Icon::of(i), i)).collect();
    let kinds = [Icon::Bad, Icon::Running, Icon::Conflict, Icon::Cancelled, Icon::Ok];
    let chips = kinds.into_iter().filter_map(|icon| {
        let of: Vec<_> = open.iter().filter(|m| m.0.0 == icon).collect();
        let ((_, tone), first) = **of.first()?;
        let key: SharedString = format!("{icon:?}").into();
        let was = before.and_then(|r| r.chips.iter().find(|c| c.key == key));
        let count = Live::new(
            of.len().to_string().into(),
            was.and_then(|w| w.count.as_ref()),
            refresh,
            true,
        );
        Some(Chip {
            key,
            mark: Live::new((icon, tone), was.map(|w| &w.mark), refresh, true),
            count: Some(count),
            label: lang.state(first).into(),
        })
    });
    Row {
        repo: None,
        name: lang.all().into(),
        name_w: measure(lang.all(), 15., FontWeight::SEMIBOLD) + 20.,
        mark: None,
        tone: Tone::Ink,
        all_reasons: reason.clone().into(),
        reason: Live::new(reason.into(), before.map(|r| &r.reason), refresh, true),
        more: Live::new(SharedString::default(), None, refresh, true),
        status_w,
        cells: cells(input, before, |column| {
            let count = repos.iter().map(|r| r.count(column, period)).sum();
            let delta = repos.iter().fold(Delta::default(), |d, r| d + r.delta(column, period));
            (count, delta, true)
        }),
        chips: chips.collect(),
        release: SharedString::default(),
        release_tone: Tone::Muted,
        last_commit: SharedString::default(),
        from: 0,
        moved: 0,
    }
}

fn repo_row(input: &Input, repo: &Repo, before: Option<&Row>) -> Row {
    let Input { clock, period, refresh, measure, .. } = *input;
    let signals = repo.signals(clock);
    let level = Level::of(&signals);
    let (mark, tone, plain) = match level {
        Level::Bad => ((Icon::Bad, Tone::Bad), Tone::Bad, ""),
        _ if repo.is_running() => {
            let tone = if level == Level::Good { Tone::Ink } else { Tone::Attention };
            ((Icon::Running, Tone::Running), tone, clock.lang.ci_running())
        }
        Level::Attention => ((Icon::Attention, Tone::Attention), Tone::Attention, ""),
        Level::Good => ((Icon::Ok, Tone::Ok), Tone::Ink, clock.lang.up_to_date()),
    };
    let reason = signals.first().map_or(plain.to_string(), |s| s.1.clone());
    let more = match signals.len() {
        0 | 1 => String::new(),
        n => clock.lang.more(n - 1),
    };
    let mut status_w = 8. + 18. + 8. + measure(&reason, 14., FontWeight::NORMAL) + 12.;
    if !more.is_empty() {
        status_w += 7. + measure(&more, 13., FontWeight::NORMAL);
    }

    let mut prs: Vec<&Item> = repo.items.iter().filter(|i| i.is_open(Kind::Pr)).collect();
    prs.sort_by_key(|p| p.ci);
    let chips = prs.into_iter().take(CHIPS).map(|pr| {
        let key: SharedString = pr.id.clone().into();
        let (icon, tone) = Icon::of(pr);
        let what = clock.lang.state(pr);
        let was = before.and_then(|r| r.chips.iter().find(|c| c.key == key));
        Chip {
            mark: Live::new((icon, tone), was.map(|w| &w.mark), refresh, true),
            count: None,
            label: format!("#{} {}: {what}", pr.id, pr.title).into(),
            key,
        }
    });
    let all: Vec<_> = signals.iter().map(|s| s.1.as_str()).collect();
    Row {
        repo: Some(repo.name.clone().into()),
        name: repo.name.clone().into(),
        name_w: measure(&repo.name, 15., FontWeight::SEMIBOLD) + 20.,
        mark: Some(Live::new(mark, before.and_then(|r| r.mark.as_ref()), refresh, true)),
        tone,
        all_reasons: if all.is_empty() { reason.clone() } else { all.join(", ") }.into(),
        reason: Live::new(reason.into(), before.map(|r| &r.reason), refresh, true),
        more: Live::new(more.into(), before.map(|r| &r.more), refresh, true),
        status_w,
        cells: cells(input, before, |column| {
            let known = column != Column::Unreleased || repo.release.is_some();
            (repo.count(column, period), repo.delta(column, period), known)
        }),
        chips: chips.collect(),
        release: repo.release.clone().unwrap_or_default().into(),
        release_tone: if repo.release_pending { Tone::Attention } else { Tone::Muted },
        last_commit: repo.last_commit.map(|t| clock.age(t)).unwrap_or_default().into(),
        from: 0,
        moved: 0,
    }
}
