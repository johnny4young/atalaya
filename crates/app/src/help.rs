//! What a cell says in full sentences when the pointer rests on it.
use crate::{
    frame::Mark,
    icons::Icon,
    palette::{Palette, Tone},
    theme::{icon, text},
};
use atalaya_core::{Ci, Clock, Column, Item, Level, Repo, Since, Sort, Space, View};
use gpui_kit::{prelude::*, *};

/// Names written in a line before the rest is only counted.
const NAMES: usize = 6;

#[derive(PartialEq, Debug)]
pub struct Note {
    pub mark: Option<Mark>,
    pub text: String,
    pub quiet: bool,
}

#[derive(PartialEq, Debug)]
pub struct Help {
    pub title: String,
    pub notes: Vec<Note>,
}

struct Teller<'a> {
    repos: Vec<&'a Repo>,
    all: bool,
    since: Since,
    clock: &'a Clock,
}

/// None when the repo has just left the board.
pub fn cell(
    space: &Space,
    repo: Option<&str>,
    view: View,
    since: Since,
    clock: &Clock,
) -> Option<Help> {
    let teller = Teller::new(space, repo, since, clock)?;
    Some(match view {
        View::Column(column) => teller.column(column),
        _ => teller.status(),
    })
}

/// What a column counts and the rules behind its colours.
pub fn title(sort: Sort, since: Since, clock: &Clock) -> Help {
    let lang = clock.lang;
    let sign = |icon, tone, text: &str| marked(icon, tone, text.into());
    let when = when(since, clock);
    let moves = |closes| quiet(format!("{when}: {}", lang.moves(closes)));
    let say = |text: &str| plain(text.into());
    let warn = |text: &str| sign(Icon::Attention, Tone::Attention, text);
    let (title, notes) = match sort {
        Sort::Name => (lang.project(), vec![say(lang.about_project())]),
        Sort::Status => {
            let notes = vec![
                say(lang.about_status()),
                sign(Icon::Bad, Tone::Bad, lang.status_bad()),
                warn(lang.status_attention()),
                sign(Icon::Running, Tone::Running, lang.ci_running()),
                sign(Icon::Ok, Tone::Ok, lang.status_good()),
                sign(Icon::Cancelled, Tone::Muted, lang.not_read()),
            ];
            (lang.status(), notes)
        }
        Sort::LastCommit => (
            lang.last_commit(),
            vec![say(lang.about_last_commit()), warn(lang.asleep_is_warning())],
        ),
        Sort::Column(column) => {
            let notes = match column {
                Column::Prs => {
                    let mut notes = vec![
                        say(lang.about_prs()),
                        moves(true),
                        quiet(lang.closed_has_merged().into()),
                    ];
                    // In the order of `frame::STATES`.
                    notes.extend(
                        [
                            (Some(Ci::Failure), false),
                            (Some(Ci::Pending), false),
                            (None, true),
                            (Some(Ci::Cancelled), false),
                            (None, false),
                            (Some(Ci::Success), false),
                        ]
                        .map(|(ci, conflict)| {
                            let (icon, tone) = Icon::of_pr(ci, conflict);
                            let text = match (ci, conflict) {
                                (None, false) => lang.no_checks(),
                                _ => lang.standing_of(ci, conflict),
                            };
                            sign(icon, tone, text)
                        }),
                    );
                    notes
                }
                Column::Issues => {
                    vec![say(lang.about_issues()), moves(true), warn(lang.old_is_warning())]
                }
                Column::Bugs => {
                    vec![say(lang.about_bugs()), moves(true), say(lang.also_in_issues())]
                }
                Column::Commits => vec![say(lang.about_commits()), quiet(when)],
                Column::Merged => {
                    vec![say(lang.about_merged()), quiet(when), say(lang.also_closed())]
                }
                Column::Unreleased => vec![
                    say(lang.about_unreleased()),
                    moves(false),
                    warn(lang.amber_release()),
                    quiet(lang.dash_release().into()),
                ],
            };
            (lang.column(column), notes)
        }
    };
    Help { title: title.into(), notes }
}

/// The PRs behind one icon of a row.
pub fn state(space: &Space, repo: Option<&str>, icon: Icon, clock: &Clock) -> Option<Help> {
    Some(Teller::new(space, repo, Since::default(), clock)?.state(icon))
}

fn when(since: Since, clock: &Clock) -> String {
    match since {
        Since::Day => clock.lang.last_24_hours().into(),
        since => clock.named(since),
    }
}

fn marked(icon: Icon, tone: Tone, text: String) -> Note {
    Note { mark: Some((icon, tone)), text, quiet: false }
}

fn quiet(text: String) -> Note {
    Note { mark: None, text, quiet: true }
}

fn plain(text: String) -> Note {
    Note { mark: None, text, quiet: false }
}

impl<'a> Teller<'a> {
    fn new(space: &'a Space, repo: Option<&str>, since: Since, clock: &'a Clock) -> Option<Self> {
        let own = space.own().iter().filter(|r| repo.is_none_or(|name| r.name == name));
        let repos: Vec<_> = own.collect();
        let all = repo.is_none();
        (all || !repos.is_empty()).then_some(Self { repos, all, since, clock })
    }

    fn list(&self, names: Vec<String>) -> String {
        let left = names.len().saturating_sub(NAMES);
        let shown = names[..names.len() - left].join(", ");
        if left > 0 { format!("{shown} {}", self.clock.lang.more(left)) } else { shown }
    }

    /// In the totals a number alone does not say of which project.
    fn name(&self, repo: &Repo, id: &str) -> String {
        if self.all { format!("{} #{id}", repo.name) } else { format!("#{id}") }
    }

    fn prs(&self) -> impl Iterator<Item = (&'a Repo, &'a Item)> {
        self.repos.iter().flat_map(|r| r.open_prs().map(|pr| (*r, pr)))
    }

    fn status(&self) -> Help {
        let lang = self.clock.lang;
        let mark = |level| match level {
            Level::Bad => (Icon::Bad, Tone::Bad),
            Level::Attention => (Icon::Attention, Tone::Attention),
            Level::Good => (Icon::Ok, Tone::Ok),
        };
        let title = if self.all { lang.projects() } else { &self.repos[0].name };
        let mut notes = vec![];
        if self.all {
            for level in [Level::Bad, Level::Attention, Level::Good] {
                let of = |r: &&&Repo| {
                    Level::of(&r.signals(self.clock)) == level
                        && !(level == Level::Good && r.unread)
                };
                let names: Vec<_> = self.repos.iter().filter(of).map(|r| r.name.clone()).collect();
                let what = match (level, names.len()) {
                    (_, 0) => continue,
                    (Level::Bad, n) => lang.repos_failing(n),
                    (Level::Attention, n) => lang.repos_to_check(n),
                    (Level::Good, n) => format!("{n} {}", lang.no_warnings().to_lowercase()),
                };
                let text = format!("{what}: {}", self.list(names));
                notes.push(Note { mark: Some(mark(level)), text, quiet: false });
            }
        } else {
            for signal in self.repos[0].signals(self.clock) {
                let ids: Vec<_> = signal.ids.iter().map(|id| format!("#{id}")).collect();
                let text = match ids.len() {
                    0 => signal.text,
                    _ => format!("{}: {}", signal.text, self.list(ids)),
                };
                notes.push(Note { mark: Some(mark(signal.level)), text, quiet: false });
            }
            if self.repos[0].is_running() {
                let mark = Some((Icon::Running, Tone::Running));
                notes.push(Note { mark, text: lang.ci_running().into(), quiet: false });
            }
            if self.repos[0].unread {
                let mark = Some((Icon::Cancelled, Tone::Muted));
                notes.push(Note { mark, text: lang.not_read().into(), quiet: false });
            } else if self.repos[0].signals(self.clock).is_empty() {
                notes.push(Note {
                    mark: Some(mark(Level::Good)),
                    text: self.checked(),
                    quiet: false,
                });
                notes.extend(self.still_open());
            }
        }
        // A green sign must not pass for a check that nobody makes.
        let named = |unread: fn(&Repo) -> bool| -> Vec<String> {
            self.repos.iter().filter(|r| unread(r)).map(|r| r.name.clone()).collect()
        };
        let off = named(|r| !r.alerts_on && !r.alerts_hidden);
        let hidden = named(Repo::hides_alerts);
        let unread = if self.all { named(|r| r.unread) } else { vec![] };
        for (names, what) in
            [(unread, lang.not_read()), (off, lang.security_off()), (hidden, lang.alerts_hidden())]
        {
            if names.is_empty() {
                continue;
            }
            let who = if self.all { self.list(names) } else { lang.not_checked().into() };
            let mark = Some((Icon::Cancelled, Tone::Muted));
            notes.push(Note { mark, text: format!("{what}: {who}"), quiet: false });
        }
        let truncated = if self.all { named(|r| r.alerts_total.is_some()) } else { vec![] };
        if !truncated.is_empty() {
            let mark = Some((Icon::Attention, Tone::Attention));
            let text = format!("{}: {}", lang.alerts_incomplete(), self.list(truncated));
            notes.push(Note { mark, text, quiet: false });
        }
        Help { title: title.into(), notes }
    }

    /// What was looked at to say that a repo has no warnings.
    fn checked(&self) -> String {
        let lang = self.clock.lang;
        let mut all = vec![lang.no_failing_checks(), lang.no_overlaps(), lang.no_old_issues()];
        if self.repos[0].alerts_on && !self.repos[0].alerts_hidden {
            all.push(lang.no_alerts());
        }
        all.join(", ")
    }

    /// Work that waits without being a warning.
    fn still_open(&self) -> Vec<Note> {
        let lang = self.clock.lang;
        let period = self.clock.period(self.since);
        let count = |column| self.repos[0].count(column, period);
        let some = |n: usize, text: String| (n > 0).then(|| plain(text));
        let (prs, issues, bugs) = (count(Column::Prs), count(Column::Issues), count(Column::Bugs));
        let mut about = lang.open_issues(issues);
        if bugs > 0 {
            about = format!("{about}, {}", lang.are_bugs(bugs));
        }
        let ahead = count(Column::Unreleased);
        [
            some(prs, lang.open_prs(prs)),
            some(issues, about),
            some(ahead, lang.commits_unreleased(ahead)),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn column(&self, column: Column) -> Help {
        let lang = self.clock.lang;
        if !self.all && self.repos[0].unread {
            return Help { title: lang.not_read().into(), notes: vec![] };
        }
        let period = self.clock.period(self.since);
        let sum = |f: &dyn Fn(&Repo) -> usize| self.repos.iter().map(|r| f(r)).sum::<usize>();
        let count = sum(&|r| r.count(column, period));
        let opened = sum(&|r| r.delta(column, period).opened);
        let closed = sum(&|r| r.delta(column, period).closed);
        let when = when(self.since, self.clock);
        let some = |n: usize, text: String| (n > 0).then_some(text);
        let moved = |parts: Vec<Option<String>>| {
            let parts: Vec<_> = parts.into_iter().flatten().collect();
            let what = if parts.is_empty() { lang.no_changes().into() } else { parts.join(", ") };
            quiet(format!("{when}: {what}"))
        };
        let mut notes = vec![];
        let title = match column {
            Column::Prs => {
                let merged = sum(&|r| r.count(Column::Merged, period));
                let dropped = closed.saturating_sub(merged);
                notes.push(moved(vec![
                    some(opened, lang.came_in(opened)),
                    some(merged, lang.got_merged(merged)),
                    some(dropped, lang.got_dropped(dropped)),
                ]));
                for icon in crate::frame::STATES {
                    let of: Vec<_> = self.prs().filter(|(_, p)| Icon::of(p).0 == icon).collect();
                    let Some((_, first)) = of.first() else { continue };
                    let names = of.iter().map(|(r, p)| self.name(r, &p.id)).collect();
                    let text = format!("{}: {}", lang.state(first), self.list(names));
                    notes.push(Note { mark: Some(Icon::of(first)), text, quiet: false });
                }
                lang.open_prs(count)
            }
            Column::Issues | Column::Bugs => {
                notes.push(moved(vec![
                    some(opened, lang.came_in(opened)),
                    some(closed, lang.got_closed(closed)),
                ]));
                if column == Column::Bugs {
                    if count > 0 {
                        notes.push(plain(lang.also_in_issues().into()));
                    }
                    lang.open_bugs(count)
                } else {
                    let bugs = sum(&|r| r.count(Column::Bugs, period));
                    notes.extend(some(bugs, lang.are_bugs(bugs)).map(plain));
                    let old = sum(&|r| r.old_issues(self.clock).len());
                    let mark = Some((Icon::Attention, Tone::Attention));
                    let text = some(old, lang.issues_over_30_days(old));
                    notes.extend(text.map(|text| Note { mark, text, quiet: false }));
                    lang.open_issues(count)
                }
            }
            Column::Commits => {
                notes.push(quiet(when));
                lang.commits(count)
            }
            Column::Merged => {
                notes.push(quiet(when));
                lang.prs_merged(count)
            }
            Column::Unreleased => {
                if !self.all && self.repos[0].release.is_none() {
                    return Help { title: lang.no_releases().into(), notes };
                }
                notes.push(moved(vec![some(opened, lang.came_in(opened))]));
                if let ([repo], false) = (self.repos.as_slice(), self.all) {
                    let day = repo.released_at.map(|t| self.clock.day(t)).unwrap_or_default();
                    let version = repo.release.as_deref().unwrap_or_default();
                    notes.push(plain(lang.latest_release(version, &day)));
                    if repo.release_pending {
                        let mark = Some((Icon::Attention, Tone::Attention));
                        let known = repo.usual_days().is_some();
                        let text = if known { lang.release_due() } else { lang.worth_releasing() };
                        notes.push(Note { mark, text: text.into(), quiet: false });
                    }
                }
                lang.commits_unreleased(count)
            }
        };
        if self.all && column != Column::Prs {
            let mut by: Vec<_> =
                self.repos.iter().map(|r| (r.count(column, period), &r.name)).collect();
            by.retain(|r| r.0 > 0);
            by.sort_by_key(|r| std::cmp::Reverse(r.0));
            if !by.is_empty() {
                let names = by.iter().map(|(n, name)| format!("{name} {n}")).collect();
                notes.push(plain(self.list(names)));
            }
        }
        Help { title, notes }
    }

    fn state(&self, icon: Icon) -> Help {
        let lang = self.clock.lang;
        let of: Vec<_> = self.prs().filter(|(_, p)| Icon::of(p).0 == icon).collect();
        let mut notes: Vec<_> = of
            .iter()
            .take(NAMES)
            .map(|(r, p)| plain(format!("{} {}", self.name(r, &p.id), p.title)))
            .collect();
        if of.len() > NAMES {
            notes.push(quiet(lang.more(of.len() - NAMES)));
        }
        let title = of.first().map(|(_, p)| lang.state(p)).unwrap_or_default();
        Help { title: title.into(), notes }
    }
}

impl Help {
    pub fn draw(&self, p: Palette) -> Div {
        let note = |(i, note): (usize, &Note)| {
            div()
                .id(("help-note", i))
                .role(Role::Label)
                .aria_label(note.text.clone())
                .flex()
                .gap(px(8.))
                .children(note.mark.map(|(mark, tone)| {
                    div().flex_none().pt(px(2.)).child(mark.draw(icon::MD, p.tone(tone)))
                }))
                .child(
                    div()
                        .min_w_0()
                        .when(note.quiet, |d| d.text_color(p.mid))
                        .child(note.text.clone()),
                )
                .test_support()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .max_w(px(360.))
            .text_size(px(text::MD))
            .line_height(px(text::LINE))
            .text_color(p.ink)
            .child(
                div()
                    .text_size(px(text::BASE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title.clone()),
            )
            .children(self.notes.iter().enumerate().map(note))
    }
}

#[cfg(test)]
mod tests {
    use super::{Help, Since, Sort, View, cell, state, title};
    use crate::icons::Icon;
    use atalaya_core::{Clock, Column, Item, Kind, Lang, Repo, Snapshot};

    fn board(lang: Lang) -> (Snapshot, Clock) {
        let text = include_str!("../../../fixtures/board.json");
        let board: Snapshot = serde_json::from_str(text).unwrap();
        let clock = Clock::of(&board, lang);
        (board, clock)
    }

    fn say(help: Option<Help>) -> Vec<String> {
        let help = help.unwrap();
        [help.title].into_iter().chain(help.notes.into_iter().map(|n| n.text)).collect()
    }

    #[test]
    fn a_cell_is_said_in_full() {
        let (board, clock) = board(Lang::Es);
        let space = &board.spaces[0];
        let of = |view| say(cell(space, Some("almacen"), view, Since::ThisWeek, &clock));
        let prs = of(View::Column(Column::Prs));
        assert_eq!(prs[0], "3 PRs abiertos");
        assert!(prs[1].starts_with("Esta semana: ") && prs[1].contains("2 mergeados"), "{prs:?}");
        assert_eq!(prs[2..], ["CI falló: #320, #321", "CI cancelado: #322"]);
        let status = of(View::Status);
        assert_eq!(status[1], "2 PRs fallando: #320, #321");
        let bugs = of(View::Column(Column::Bugs));
        assert_eq!((&*bugs[0], &*bugs[2]), ("10 bugs abiertos", "También cuentan en Issues"));
        let release = of(View::Column(Column::Unreleased));
        assert_eq!(release[0], "12 commits sin publicar");
        assert!(release[2].starts_with("Último release: v1.8.0, "), "{release:?}");
    }

    #[test]
    fn a_zero_and_a_missing_release_are_said_too() {
        let (board, clock) = board(Lang::En);
        let space = &board.spaces[0];
        let of = |column| {
            say(cell(space, Some("girasol"), View::Column(column), Since::LastMonth, &clock))
        };
        assert_eq!(of(Column::Prs)[0], "0 open PRs");
        assert_eq!(of(Column::Unreleased), ["No releases yet"]);
    }

    #[test]
    fn no_warnings_says_what_was_checked_and_what_is_open() {
        let (mut board, clock) = board(Lang::En);
        let huerto = board.spaces[0].repos.iter().position(|r| r.name == "huerto").unwrap();
        board.spaces[0].repos[huerto].alerts_hidden = true;
        let checked = "No failing checks, no overlapping PRs, no issues over 30 days";
        let unseen = "Security alerts not visible: not checked";
        let status = |repo| say(cell(&board.spaces[0], repo, View::Status, Since::Today, &clock));
        let reader = status(Some("huerto"));
        assert_eq!((reader[1].as_str(), reader.last().unwrap().as_str()), (checked, unseen));
        board.spaces[0].repos[huerto].alerts_hidden = false;
        let of = |repo| say(cell(&board.spaces[0], repo, View::Status, Since::Today, &clock));
        let calm = of(Some("huerto"));
        assert_eq!(calm[1], format!("{checked}, no security alerts"));
        assert_eq!(calm[2..], ["9 open issues", "5 commits unreleased"]);
        let blind = of(Some("jardin"));
        assert_eq!(blind[1..], [checked, "Security alerts are off: not checked"]);
        assert_eq!(of(None).last().unwrap(), "Security alerts are off: jardin");
    }

    #[test]
    fn every_column_says_what_it_counts() {
        let (_, clock) = board(Lang::En);
        let mut sorts = vec![Sort::Name, Sort::Status, Sort::LastCommit];
        sorts.extend(Column::ALL.map(Sort::Column));
        for sort in sorts {
            let said = say(Some(title(sort, Since::ThisWeek, &clock)));
            assert!(said.len() > 1 && said.iter().all(|s| !s.is_empty()), "{sort:?}: {said:?}");
        }
        let issues = say(Some(title(Sort::Column(Column::Issues), Since::ThisWeek, &clock)));
        assert_eq!(issues[2], "This week: + new, − closed");
        let status = say(Some(title(Sort::Status, Since::ThisWeek, &clock)));
        assert!(status.contains(&"Not read yet".into()), "{status:?}");
    }

    #[test]
    fn a_repo_still_not_read_is_not_said_to_be_checked() {
        let (mut board, clock) = board(Lang::En);
        board.spaces[0].repos.insert(0, Repo::empty("nuevo"));
        let of = |repo| say(cell(&board.spaces[0], repo, View::Status, Since::Today, &clock));
        assert_eq!(of(Some("nuevo")), ["nuevo", "Not read yet"]);
        let ahead = View::Column(Column::Unreleased);
        let ahead = cell(&board.spaces[0], Some("nuevo"), ahead, Since::Today, &clock);
        assert_eq!(say(ahead), ["Not read yet"]);
        let all = of(None);
        assert!(all.contains(&"Not read yet: nuevo".into()), "{all:?}");
        assert!(all.iter().all(|s| !s.contains("no warnings: nuevo")), "{all:?}");
    }

    #[test]
    fn only_a_repo_with_a_rhythm_is_late() {
        let (mut board, clock) = board(Lang::En);
        let of = |board: &Snapshot| {
            let view = View::Column(Column::Unreleased);
            say(cell(&board.spaces[0], Some("cometa"), view, Since::Today, &clock)).pop().unwrap()
        };
        assert_eq!(of(&board), "With features or fixes to release");
        let cometa = board.spaces[0].repos.iter_mut().find(|r| r.name == "cometa").unwrap();
        let last = cometa.items.iter().find(|i| i.kind == Kind::Release).unwrap().clone();
        for days in [7, 14] {
            let touched = last.touched - days * 86_400;
            cometa.items.push(Item { id: format!("{days}"), touched, ..last.clone() });
        }
        assert_eq!(of(&board), "It usually gets a release sooner");
    }

    #[test]
    fn a_repo_that_left_the_board_has_nothing_to_say() {
        let (board, clock) = board(Lang::En);
        let space = &board.spaces[0];
        for view in [View::Status, View::Column(Column::Unreleased)] {
            assert_eq!(cell(space, Some("gone"), view, Since::Today, &clock), None);
        }
        assert_eq!(state(space, Some("gone"), Icon::Bad, &clock), None);
    }

    #[test]
    fn the_totals_name_the_project() {
        let (board, clock) = board(Lang::En);
        let space = &board.spaces[0];
        let failing = say(state(space, None, Icon::Bad, &clock));
        assert_eq!(failing[0], "CI failed");
        assert!(failing[1].starts_with("almacen #320 "), "{failing:?}");
        let status = say(cell(space, None, View::Status, Since::Today, &clock));
        assert!(status[1].contains("failing: almacen, brujula"), "{status:?}");
        let ahead = say(cell(space, None, View::Column(Column::Unreleased), Since::Day, &clock));
        assert!(ahead[1].starts_with("Last 24 hours: ") && ahead[2].starts_with("cometa 46, "));
    }

    #[test]
    fn truncated_alerts_explain_in_status_tooltip() {
        let (mut board, clock) = board(Lang::En);
        let huerto = board.spaces[0].repos.iter().position(|r| r.name == "huerto").unwrap();
        let repo = &mut board.spaces[0].repos[huerto];
        repo.alerts_hidden = false;
        repo.alerts = vec![];
        repo.alerts_total = Some(5);
        let single =
            say(cell(&board.spaces[0], Some("huerto"), View::Status, Since::Today, &clock));
        assert!(single.iter().any(|s| s == "0 of 5 alerts"), "{single:?}");
        assert!(single.iter().all(|s| !s.contains("no security alerts")), "{single:?}");

        let all = say(cell(&board.spaces[0], None, View::Status, Since::Today, &clock));
        assert!(all.iter().any(|s| s == "Incomplete security alerts: huerto"), "{all:?}");
    }
}
