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
    let texts: Vec<_> = signals.iter().map(|s| s.text.as_str()).collect();
    let expected = ["2 PRs fallando", "1 alerta alta", "2 PRs se cruzan", "1 issue de +30 días"];
    assert_eq!(texts, expected);
    assert_eq!(signals[0].ids, ["320", "321"]);
    assert!(signals[1].ids.is_empty());
}

#[test]
fn numbers_and_changes_follow_the_period() {
    let (board, clock) = board();
    let repo = &board.spaces[0].repos[0];
    let visit = clock.period(Since::LastVisit);
    let week = clock.period(Since::ThisWeek);
    assert_eq!(repo.count(Column::Issues, visit), 20);
    assert_eq!(repo.delta(Column::Issues, visit), Delta { opened: 14, closed: 0 });
    assert_eq!(repo.count(Column::Merged, visit), 1);
    assert_eq!(repo.count(Column::Merged, week), 2);
}

#[test]
fn a_past_week_leaves_out_what_came_after() {
    let (board, clock) = board();
    let repo = &board.spaces[0].repos[0];
    let count = |column, since| repo.count(column, clock.period(since));
    let month = count(Column::Commits, Since::ThisMonth);
    let weeks = count(Column::Commits, Since::ThisWeek) + count(Column::Commits, Since::LastWeek);
    assert!(0 < count(Column::Commits, Since::LastWeek) && weeks < month);
    assert!(count(Column::Commits, Since::LastMonth) > 0);
}

#[test]
fn every_view_lists_what_its_number_says() {
    let (board, clock) = board();
    let mut checked = 0;
    for space in &board.spaces {
        for since in Since::ALL {
            let period = clock.period(since);
            for column in Column::ALL {
                let view = View::Column(column);
                // Open every fold, then count what is listed.
                let folded = lines(space, None, view, since, &clock, &HashSet::new()).into_iter();
                let keys = folded.filter_map(|l| match l {
                    Line::Section { key, .. } if key != "closed" => Some(key),
                    _ => None,
                });
                let all = lines(space, None, view, since, &clock, &keys.collect());
                let closed = |l: &&Line| matches!(l, Line::Section { key, .. } if key == "closed");
                let shown = all.iter().take_while(|l| !closed(l));
                let listed = shown.filter(|l| matches!(l, Line::Item { .. })).count();
                let total: usize = space.own().iter().map(|r| r.count(column, period)).sum();
                assert_eq!(listed, total, "{} {column:?} {since:?}", space.name);
                checked += listed;
            }
        }
    }
    assert!(checked > 0);
}

#[test]
fn every_repo_fits_in_one_space() {
    let (mut board, _) = board();
    let twin = board.spaces[0].repos[0].clone();
    board.spaces[1].repos.insert(0, twin);
    let parts = board.clone();
    board.gather();
    board.gather();
    assert_eq!(board.spaces[1..], parts.spaces, "the others stay as they were");

    let all = &board.spaces[0];
    let own: usize = parts.spaces.iter().map(|s| s.own().len()).sum();
    let every: usize = parts.spaces.iter().map(|s| s.repos.len()).sum();
    assert_eq!((all.own().len(), all.repos.len()), (own, every));
    let twins: Vec<_> = all.own().iter().filter(|r| r.plain_name() == "almacen").collect();
    assert_eq!([&twins[0].name, &twins[1].name], ["ejemplo/almacen", "taller/almacen"]);

    let id = &twins[1].open_prs().next().unwrap().id;
    let (r, i) = all.find("taller", "almacen", id).unwrap();
    let url = format!("https://github.com/taller/almacen/pull/{id}");
    let line = Line::Item { repo: r, item: i, rank: None, note: String::new(), files: vec![] };
    assert!(atalaya_core::list_markdown(&[line], all).contains(&url));

    board.spaces.truncate(2);
    board.gather();
    assert!(!board.spaces[0].is_all(), "one owner needs no other space");
}

#[test]
fn collaborations_tell_people_from_bots_and_count_my_work_elsewhere() {
    let (board, clock) = board();
    let space = &board.spaces[0];
    let since = Since::ThisMonth;
    let period = clock.period(since);
    assert_eq!(space.shared(None, period), 4);
    assert_eq!(space.shared(Some("almacen"), period), 3);
    let seen: Vec<_> = lines(space, None, View::Shared, since, &clock, &HashSet::new())
        .into_iter()
        .filter_map(|l| match l {
            Line::Section { title, count, .. } => Some((title, count.unwrap())),
            _ => None,
        })
        .collect();
    let expected = [("revisora", 2), ("visitante", 1), ("Lo mío en otros repos", 1), ("Bots", 1)];
    assert_eq!(seen, expected.map(|(name, n)| (name.to_string(), n)));
}

#[test]
fn empty_groups_leave_spaces_unchanged() {
    let (mut board, _) = board();
    let before = board.spaces.clone();
    board.gather_groups(&[]);
    assert_eq!(board.spaces, before);

    board.gather();
    let with_all = board.spaces.clone();
    board.gather_groups(&[]);
    assert_eq!(board.spaces, with_all);
}

#[test]
fn gather_and_gather_groups_are_idempotent() {
    let (mut single, _) = board();
    single.spaces.truncate(1);
    let owner = single.spaces[0].owner.clone();
    let repo = single.spaces[0].repos[0].name.clone();
    let groups = vec![Group { name: "Focus".into(), repos: vec![format!("{owner}/{repo}")] }];

    single.gather();
    single.gather_groups(&groups);
    let first = single.spaces.clone();
    single.gather();
    single.gather_groups(&groups);
    assert_eq!(single.spaces, first);
    assert_eq!(single.spaces.len(), 2);
    assert!(!single.spaces[0].is_all());
    assert!(!single.spaces[0].is_group());
    assert!(single.spaces[1].is_group() && single.spaces[1].is_virtual());
    assert_eq!(single.spaces[1].name, "Focus");

    let (mut multi, _) = board();
    multi.gather();
    multi.gather_groups(&groups);
    let first_multi = multi.spaces.clone();
    multi.gather();
    multi.gather_groups(&groups);
    assert_eq!(multi.spaces, first_multi);
    assert!(multi.spaces[0].is_all());
    assert!(!multi.spaces[1].is_virtual());
    assert!(!multi.spaces[2].is_virtual());
    assert!(multi.spaces.last().unwrap().is_group());
}

#[test]
fn group_disambiguates_twins_and_sets_canonical_keys() {
    let (mut board, _) = board();
    let twin = board.spaces[0].repos[0].clone();
    board.spaces[1].repos.insert(0, twin);
    let other = board.spaces[0].repos[1].name.clone();
    let groups = vec![Group {
        name: "Core".into(),
        repos: vec!["ejemplo/almacen".into(), "taller/almacen".into(), format!("ejemplo/{other}")],
    }];
    board.gather();
    board.gather_groups(&groups);

    let all = &board.spaces[0];
    let all_twins: Vec<_> =
        (0..all.own().len()).filter(|&i| all.repos[i].plain_name() == "almacen").collect();
    assert_eq!(all.key_of(all_twins[0]), "ejemplo/almacen");
    assert_eq!(all.key_of(all_twins[1]), "taller/almacen");

    let group = board.spaces.last().unwrap();
    assert!(group.is_group());
    assert_eq!(group.owner, "");
    let names: Vec<_> = group.repos.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["ejemplo/almacen", "taller/almacen", other.as_str()]);
    assert_eq!(group.repos[0].from.as_deref(), Some("ejemplo"));
    assert_eq!(group.repos[1].from.as_deref(), Some("taller"));
    assert_eq!(group.repos[2].from.as_deref(), Some("ejemplo"));
    assert_eq!(group.owner_of(0), "ejemplo");
    assert_eq!(group.owner_of(1), "taller");
    assert_eq!(group.key_of(0), "ejemplo/almacen");
    assert_eq!(group.key_of(1), "taller/almacen");
}

#[test]
fn groups_skip_blanks_deduplicate_and_keep_empty_groups() {
    let (mut board, _) = board();
    let collab = Repo { owner: Some("outsider".into()), ..Repo::empty("ext") };
    board.spaces[0].repos.push(collab);
    let r0 = board.spaces[0].repos[0].name.clone();
    let r1 = board.spaces[0].repos[1].name.clone();
    let o0 = board.spaces[0].owner.clone();

    let groups = vec![
        Group { name: "   ".into(), repos: vec![format!("{o0}/{r0}")] },
        Group {
            name: " Work ".into(),
            repos: vec![
                format!("  {}/{r1} ", o0.to_uppercase()),
                format!("{o0}/{r0}"),
                format!("{}/{r1}", o0.to_lowercase()),
                "outsider/ext".into(),
                "missing/repo".into(),
                "malformed".into(),
            ],
        },
        Group { name: "work".into(), repos: vec![format!("{o0}/{r0}")] },
        Group { name: "Empty".into(), repos: vec!["missing/none".into()] },
    ];
    board.gather_groups(&groups);

    let added: Vec<_> = board.spaces.iter().filter(|s| s.is_group()).collect();
    assert_eq!(added.len(), 2);
    assert_eq!(added[0].name, "Work");
    assert!(!added[0].is_all());
    let matched: Vec<_> = added[0].repos.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(matched, [r1.as_str(), r0.as_str()]);
    assert_eq!(added[1].name, "Empty");
    assert!(added[1].repos.is_empty());
}

#[test]
fn group_with_null_repos_deserializes_to_empty() {
    let group: Group = serde_json::from_str(r#"{"name":"x","repos":null}"#).unwrap();
    assert_eq!(group, Group { name: "x".into(), repos: vec![] });
}

#[test]
fn groups_skip_collisions_with_all_and_real_spaces() {
    let (mut board, _) = board();
    let real_name = board.spaces[0].name.clone();
    let real_owner = board.spaces[1].owner.clone();
    let groups = vec![
        Group { name: "All".into(), repos: vec![] },
        Group { name: real_name.to_uppercase(), repos: vec![] },
        Group { name: real_owner.to_uppercase(), repos: vec![] },
        Group { name: "Custom".into(), repos: vec![] },
    ];
    board.gather();
    board.gather_groups(&groups);

    let added: Vec<_> =
        board.spaces.iter().filter(|s| s.is_group()).map(|s| s.name.as_str()).collect();
    assert_eq!(added, ["Custom"]);
}

#[test]
fn pinned_repos_stay_first_across_sorts_and_twin_spaces() {
    let (mut board, clock) = board();
    let twin = board.spaces[0].repos[0].clone();
    board.spaces[1].repos.insert(0, twin);
    let period = clock.period(Since::ThisMonth);

    let groups = vec![Group {
        name: "Mix".into(),
        repos: vec![
            "ejemplo/almacen".into(),
            "taller/almacen".into(),
            format!("ejemplo/{}", board.spaces[0].repos[1].name),
            format!("taller/{}", board.spaces[1].repos[1].name),
        ],
    }];
    board.gather();
    board.gather_groups(&groups);

    let sorts = std::iter::once(Sort::Name)
        .chain(std::iter::once(Sort::Status))
        .chain(std::iter::once(Sort::LastCommit))
        .chain(Column::ALL.into_iter().map(Sort::Column))
        .collect::<Vec<_>>();

    let one_pin = ["  TALLER/almacen  ".to_string()];
    for space in [&board.spaces[0], &board.spaces[2], board.spaces.last().unwrap()] {
        for &sort in &sorts {
            for reversed in [false, true] {
                let order = space.order(sort, reversed, &clock, period, &one_pin);
                let first_key = space.key_of(order[0]);
                assert_eq!(
                    first_key, "taller/almacen",
                    "space={} sort={sort:?} reversed={reversed}",
                    space.name
                );
                let rest: Vec<_> = order[1..].iter().map(|&i| space.key_of(i)).collect();
                assert!(!rest.contains(&"taller/almacen".into()));
                if space.is_virtual() {
                    assert!(rest.contains(&"ejemplo/almacen".into()));
                }
            }
        }
    }

    // Two pinned and two unpinned repos preserve the sort order inside each partition.
    let group = board.spaces.last().unwrap();
    let two_pins = [group.key_of(3), group.key_of(1)];
    for &sort in &sorts {
        for reversed in [false, true] {
            let base = group.order(sort, reversed, &clock, period, &[]);
            let pinned = group.order(sort, reversed, &clock, period, &two_pins);
            let expected: Vec<_> = base
                .iter()
                .copied()
                .filter(|&i| i == 1 || i == 3)
                .chain(base.iter().copied().filter(|&i| i != 1 && i != 3))
                .collect();
            assert_eq!(pinned, expected, "sort={sort:?} reversed={reversed}");
        }
    }
}

#[test]
fn status_overlap_lines_keep_shared_files_and_markdown_lists_them() {
    let (board, clock) = board();
    let space = &board.spaces[0];
    let shown =
        lines(space, Some("almacen"), View::Status, Since::LastVisit, &clock, &HashSet::new());
    let ranked: Vec<_> = shown
        .iter()
        .filter_map(|l| match l {
            Line::Item { repo, item, rank: Some(rank), files, .. } => {
                Some((*rank, space.repos[*repo].items[*item].id.as_str(), files.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        ranked,
        vec![
            (1, "322", vec!["src/stock.rs".to_string()]),
            (2, "320", vec!["src/stock.rs".to_string()]),
        ]
    );
    let md = list_markdown(&shown, space);
    assert!(md.contains("(`src/stock.rs`)"), "{md}");
}

#[test]
fn list_markdown_escapes_backticks_and_edge_spaces_in_shared_files() {
    let (board, _) = board();
    let space = &board.spaces[0];
    let line = Line::Item {
        repo: 0,
        item: 0,
        rank: Some(1),
        note: String::new(),
        files: vec!["src/`foo`.rs".into(), " weird ".into(), "`edge`".into()],
    };
    let md = list_markdown(&[line], space);
    assert!(md.contains("(``src/`foo`.rs``, `  weird  `, `` `edge` ``)"), "{md}");
}
