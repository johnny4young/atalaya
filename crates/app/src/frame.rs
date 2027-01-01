use crate::{
    columns::{BoardColumn, COUNT, Columns, Room},
    icons::Icon,
    palette::Tone,
    theme::{icon, text},
};
use atalaya_core::{Clock, Column, Delta, Level, Period, Repo, Sort, Space, View};
use gpui_kit::{FontWeight, SharedString};

/// A dot between two reasons, with the gap at each side.
const SEPARATOR: f32 = 17.;
/// Every way an open PR can stand, what is broken first.
pub const STATES: [Icon; 6] =
    [Icon::Bad, Icon::Running, Icon::Conflict, Icon::Cancelled, Icon::PrOpen, Icon::Ok];
/// Room for the five CI states with their counts, kept free so columns stay put when one appears.
const ALL_STATES: f32 = 180.;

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

/// The open PRs that stand the same way.
pub struct Chip {
    pub mark: Live<Mark>,
    pub count: Live<SharedString>,
    pub label: SharedString,
    /// The repo and the number of the only PR of the group, to open it straight away.
    pub one: Option<(String, String)>,
}

/// Everything that needs a look, as many in full as there is room for.
pub struct Status {
    pub reasons: Vec<(Live<SharedString>, Tone)>,
    /// What to say about the rest when only the first ones are written.
    pub rest: Vec<SharedString>,
    fits: Vec<f32>,
}

impl Status {
    fn new(input: &Input, before: Option<&Status>, reasons: Vec<(String, Tone)>) -> Self {
        let measure = |text: &str| (input.measure)(text, text::MD, FontWeight::NORMAL);
        let (mut rest, mut fits, mut width) = (vec![], vec![], 32. + 12.);
        for (n, (text, _)) in reasons.iter().enumerate() {
            width += measure(text) + if n > 0 { SEPARATOR } else { 0. };
            let left = reasons.len() - n - 1;
            let more = if left > 0 { input.clock.lang.warnings(left) } else { String::new() };
            fits.push(width + if left > 0 { SEPARATOR + measure(&more) } else { 0. });
            rest.push(more.into());
        }
        let live = |(n, (text, tone)): (usize, (String, Tone))| {
            let was = before.and_then(|b| b.reasons.get(n)).map(|r| &r.0);
            (Live::new(text.into(), was, input.refresh, true), tone)
        };
        Self { reasons: reasons.into_iter().enumerate().map(live).collect(), rest, fits }
    }

    /// How many reasons fit, and the width they take. None when even one has to be cut.
    pub fn fit(&self, room: f32) -> Option<(usize, f32)> {
        (0..self.fits.len()).rev().find(|&n| self.fits[n] <= room).map(|n| (n + 1, self.fits[n]))
    }

    /// Width with this many reasons in full, or with all when there are fewer.
    fn width(&self, reasons: usize) -> f32 {
        self.fits[reasons.min(self.fits.len()) - 1]
    }

    pub fn all(&self) -> String {
        let all: Vec<_> = self.reasons.iter().map(|r| r.0.value.as_ref()).collect();
        all.join(", ")
    }
}

pub struct Row {
    /// `None` is the totals row.
    pub repo: Option<SharedString>,
    pub name: SharedString,
    pub name_w: f32,
    pub mark: Option<Live<Mark>>,
    pub status: Status,
    pub cells: [Cell; Column::COUNT],
    pub chips: Vec<Chip>,
    pub release: SharedString,
    pub release_tone: Tone,
    pub last_commit: SharedString,
    /// Row it slid from, and the refresh that moved it.
    pub from: usize,
    pub moved: u64,
    /// Chosen but still not read: its zeros say nothing.
    pub unread: bool,
}

/// Everything the board shows, worked out once per change instead of once per frame.
pub struct Frame {
    pub rows: Vec<Row>,
    widths: Widths,
    /// The same without room for what each number is.
    tight: Widths,
    pub room: Room,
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
        let order = space.order(sort, reversed, clock, period, &[]);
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
            r.cells.iter().map(|c| measure(&c.text.value, text::LG, bold)).fold(0., f32::max)
        });
        let small = |text: &str| measure(text, text::XS, FontWeight::NORMAL);
        let lang = clock.lang;
        let first = small(lang.now()).max(small(lang.opened_in_period()));
        let pill = (pill + 16.).max(first + 12.);
        // Never narrower than its title, so a first change does not push the columns.
        let changes = |least: f32, text: &dyn Fn(&Cell) -> SharedString| {
            Column::ALL.map(|c| {
                let cell =
                    |r: &Row| measure(&text(&r.cells[slot(c)]), text::SM, FontWeight::NORMAL);
                widest(&cell).max(least) + 4.
            })
        };
        let with = |opened: f32, closed: f32| Widths {
            pill,
            opened: changes(opened, &|c| c.opened.value.clone()),
            closed: changes(closed, &|c| c.closed.value.clone()),
        };
        let widths = with(small(lang.opened_in_period()), small(lang.closed_in_it()));
        let least = measure("+99", text::SM, FontWeight::NORMAL);
        let tight = with(least, least);
        let release = widest(&|r| measure(&r.release, text::SM, FontWeight::NORMAL)) + 4.;
        // The sort arrow falls in the margin between two titles; only the last one has none.
        let head = |text: &str| measure(text, text::SM, FontWeight::NORMAL) + 12.;
        let chips = widest(&|r| chips_width(r, measure));
        let mut needed = [0.; COUNT];
        let mut last_title = [0.; COUNT];
        let project = BoardColumn::Project.index();
        let status = BoardColumn::Status.index();
        needed[project] = widest(&|r| r.name_w).max(110.) + 8.;
        needed[status] = widest(&|r| r.status.width(2)) + 8.;
        last_title[project] = head(clock.lang.project()) + 26.;
        last_title[status] = head(clock.lang.status()) + 26.;
        let second = needed[status] - widest(&|r| r.status.width(1)) - 8.;
        for column in Column::ALL {
            let index = BoardColumn::from_column(column).index();
            let extra = match column {
                Column::Prs => chips.max(ALL_STATES) + 4.,
                Column::Unreleased => release,
                _ => 0.,
            };
            let title = head(clock.lang.column(column));
            needed[index] = (widths.cell(column) + extra).max(title) + 8.;
            last_title[index] = title + 26.;
        }
        let last_head = head(clock.lang.last());
        let last_commit = BoardColumn::LastCommit.index();
        needed[last_commit] =
            widest(&|r| measure(&r.last_commit, text::SM, FontWeight::NORMAL) + 20.)
                .max(last_head + 8.);
        last_title[last_commit] = last_head + 26.;
        let mut words = [0.; COUNT];
        for column in Column::ALL {
            let index = BoardColumn::from_column(column).index();
            words[index] = (widths.cell(column) - tight.cell(column)).max(0.);
        }
        let spare = (ALL_STATES - chips).max(0.);
        let room = Room { needed, second, release, spare, words, last_title };
        Self { rows, widths, tight, room }
    }

    pub fn widths(&self, columns: &Columns) -> Widths {
        if columns.shows_words { self.widths } else { self.tight }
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
            View::History => (columns.x(BoardColumn::Project), row.name_w, row_h.min(40.) - 4.),
            View::Status => {
                let sw = columns.w(BoardColumn::Status);
                (
                    columns.x(BoardColumn::Status),
                    row.status.fit(sw - 8.).map_or(sw - 8., |f| f.1),
                    row_h.min(40.) - 4.,
                )
            }
            View::Column(c) => {
                (columns.x(BoardColumn::from_column(c)), self.widths(columns).cell(c), 30.)
            }
            View::Shared => return None,
        };
        Some([x, index as f32 * row_h + (row_h - h) / 2., w, h])
    }
}

pub fn slot(column: Column) -> usize {
    Column::ALL.iter().position(|c| *c == column).expect("every column is listed")
}

fn chips_width(row: &Row, measure: &dyn Fn(&str, f32, FontWeight) -> f32) -> f32 {
    let one = |c: &Chip| icon::LG + 3. + measure(&c.count.value, text::SM, FontWeight::NORMAL) + 6.;
    row.chips.iter().map(one).sum()
}

/// With all the repos together, a number alone does not say of which one.
fn chips(input: &Input, before: Option<&Row>, repos: &[Repo], all: bool) -> Vec<Chip> {
    let prs = repos.iter().flat_map(|r| r.open_prs().map(move |pr| (Icon::of(pr), pr, r)));
    let prs: Vec<_> = prs.collect();
    let group = |icon: Icon| {
        let of: Vec<_> = prs.iter().filter(|p| p.0.0 == icon).collect();
        let ((_, tone), first, repo) = **of.first()?;
        let was = before.and_then(|r| r.chips.iter().find(|c| c.mark.value.0 == icon));
        let count = of.len().to_string();
        let state = input.clock.lang.state(first);
        Some(Chip {
            mark: Live::new((icon, tone), was.map(|w| &w.mark), input.refresh, true),
            label: match of.len() {
                1 if all => format!("{} #{} {}: {state}", repo.name, first.id, first.title).into(),
                1 => format!("#{} {}: {state}", first.id, first.title).into(),
                n => format!("{n} {state}").into(),
            },
            count: Live::new(count.into(), was.map(|w| &w.count), input.refresh, true),
            one: (of.len() == 1).then(|| (repo.name.clone(), first.id.clone())),
        })
    };
    STATES.into_iter().filter_map(group).collect()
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
    let Input { space, clock, period, measure, .. } = *input;
    let repos = space.own();
    let lang = clock.lang;
    let levels: Vec<Level> = repos.iter().map(|r| Level::of(&r.signals(clock))).collect();
    let say = |level, text: &str| {
        let n = levels.iter().filter(|l| **l == level).count();
        (n > 0).then(|| format!("{n} {text}"))
    };
    let unread = repos.iter().filter(|r| r.unread).count();
    let unread = (unread > 0).then(|| format!("{unread} {}", lang.not_read().to_lowercase()));
    let parts: Vec<_> =
        [say(Level::Bad, lang.failing()), say(Level::Attention, lang.to_check()), unread]
            .into_iter()
            .flatten()
            .collect();
    let reason = if parts.is_empty() { lang.no_warnings().into() } else { parts.join(" · ") };
    let reasons = vec![(reason, Tone::Ink)];
    let chips = chips(input, before, repos, true);
    Row {
        repo: None,
        name: lang.all().into(),
        name_w: measure(lang.all(), text::BASE, FontWeight::SEMIBOLD) + 20.,
        mark: None,
        status: Status::new(input, before.map(|r| &r.status), reasons),
        cells: cells(input, before, |column| {
            let count = repos.iter().map(|r| r.count(column, period)).sum();
            let delta = repos.iter().fold(Delta::default(), |d, r| d + r.delta(column, period));
            (count, delta, true)
        }),
        chips,
        release: SharedString::default(),
        release_tone: Tone::Muted,
        last_commit: SharedString::default(),
        from: 0,
        moved: 0,
        unread: false,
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
        Level::Good if repo.unread => {
            ((Icon::Cancelled, Tone::Muted), Tone::Ink, clock.lang.not_read())
        }
        Level::Good => ((Icon::Ok, Tone::Ok), Tone::Ink, clock.lang.no_warnings()),
    };
    let tone_of = |level| if level == Level::Bad { Tone::Bad } else { Tone::Attention };
    let mut reasons: Vec<_> = signals.into_iter().map(|s| (s.text, tone_of(s.level))).collect();
    if reasons.is_empty() {
        reasons.push((plain.to_string(), Tone::Ink));
    } else if plain == clock.lang.ci_running() {
        // The spinning icon already says it.
        reasons[0].1 = tone;
    }
    Row {
        repo: Some(repo.name.clone().into()),
        name: repo.name.clone().into(),
        name_w: measure(&repo.name, text::BASE, FontWeight::SEMIBOLD) + 20.,
        mark: Some(Live::new(mark, before.and_then(|r| r.mark.as_ref()), refresh, true)),
        status: Status::new(input, before.map(|r| &r.status), reasons),
        cells: cells(input, before, |column| {
            let known = column != Column::Unreleased || repo.release.is_some();
            (repo.count(column, period), repo.delta(column, period), known)
        }),
        chips: chips(input, before, std::slice::from_ref(repo), false),
        release: repo.release.clone().unwrap_or_default().into(),
        release_tone: if repo.release_pending { Tone::Attention } else { Tone::Muted },
        last_commit: repo.last_commit.map(|t| clock.age(t)).unwrap_or_default().into(),
        from: 0,
        moved: 0,
        unread: repo.unread,
    }
}
