use atalaya_core::*;
use std::collections::HashSet;

fn board() -> (Snapshot, Clock) {
    let board: Snapshot =
        serde_json::from_str(include_str!("../../../fixtures/board.json")).unwrap();
    let clock = Clock::new(board.now, board.last_visit, jiff::tz::TimeZone::UTC, Lang::Es);
    (board, clock)
}

#[test]
fn a_repo_reports_its_signals_most_urgent_first() {
    let (board, clock) = board();
    let signals = board.spaces[0].repos[0].signals(&clock);
    let texts: Vec<_> = signals.iter().map(|s| s.1.as_str()).collect();
    let expected =
        ["2 PRs fallando", "1 alerta alta", "2 PRs se cruzan", "1 issue de hace +30 días"];
    assert_eq!(texts, expected);
}

#[test]
fn numbers_and_changes_follow_the_period() {
    let (board, clock) = board();
    let repo = &board.spaces[0].repos[0];
    let visit = clock.from(Since::LastVisit);
    let week = clock.from(Since::Week);
    assert_eq!(repo.count(Column::Issues, visit), 20);
    assert_eq!(repo.delta(Column::Issues, visit), Delta { opened: 14, closed: 0 });
    assert_eq!(repo.count(Column::Done, visit), 1);
    assert_eq!(repo.count(Column::Done, week), 7);
}

#[test]
fn every_view_lists_what_its_number_says() {
    let (board, clock) = board();
    let mut checked = 0;
    for space in &board.spaces {
        for since in [Since::LastVisit, Since::Today, Since::Week] {
            let from = clock.from(since);
            for column in Column::ALL {
                let view = View::Column(column);
                // Open every fold, then count what is listed.
                let folded = lines(space, None, view, from, &clock, &HashSet::new()).into_iter();
                let keys = folded.filter_map(|l| match l {
                    Line::Section { key, .. } => Some(key),
                    _ => None,
                });
                let all = lines(space, None, view, from, &clock, &keys.collect());
                let listed = all.iter().filter(|l| matches!(l, Line::Item { .. })).count();
                let total: usize = space.repos.iter().map(|r| r.count(column, from)).sum();
                assert_eq!(listed, total, "{} {column:?} {since:?}", space.name);
                checked += listed;
            }
        }
    }
    assert!(checked > 0);
}
