use atalaya_core::{Column, Sort, View};

/// Name, status, six numbers and last commit.
pub const COUNT: usize = 9;
const SHARES: [f32; COUNT] = [0., 1.2, 1.5, 1., 1., 1., 1., 1., 0.];

/// The icon and a short reason.
const STATUS_MIN: f32 = 130.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BoardColumn {
    Project,
    Status,
    Prs,
    Issues,
    Bugs,
    Commits,
    Merged,
    Unreleased,
    LastCommit,
}

impl BoardColumn {
    pub const ALL: [Self; COUNT] = [
        Self::Project,
        Self::Status,
        Self::Prs,
        Self::Issues,
        Self::Bugs,
        Self::Commits,
        Self::Merged,
        Self::Unreleased,
        Self::LastCommit,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Status => "status",
            Self::Prs => "prs",
            Self::Issues => "issues",
            Self::Bugs => "bugs",
            Self::Commits => "commits",
            Self::Merged => "merged",
            Self::Unreleased => "unreleased",
            Self::LastCommit => "last_commit",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }

    pub const fn from_column(column: Column) -> Self {
        match column {
            Column::Prs => Self::Prs,
            Column::Issues => Self::Issues,
            Column::Bugs => Self::Bugs,
            Column::Commits => Self::Commits,
            Column::Merged => Self::Merged,
            Column::Unreleased => Self::Unreleased,
        }
    }

    pub const fn sort(self) -> Sort {
        match self {
            Self::Project => Sort::Name,
            Self::Status => Sort::Status,
            Self::Prs => Sort::Column(Column::Prs),
            Self::Issues => Sort::Column(Column::Issues),
            Self::Bugs => Sort::Column(Column::Bugs),
            Self::Commits => Sort::Column(Column::Commits),
            Self::Merged => Sort::Column(Column::Merged),
            Self::Unreleased => Sort::Column(Column::Unreleased),
            Self::LastCommit => Sort::LastCommit,
        }
    }

    pub const fn view(self) -> Option<View> {
        match self {
            Self::Project => Some(View::History),
            Self::Status => Some(View::Status),
            Self::Prs => Some(View::Column(Column::Prs)),
            Self::Issues => Some(View::Column(Column::Issues)),
            Self::Bugs => Some(View::Column(Column::Bugs)),
            Self::Commits => Some(View::Column(Column::Commits)),
            Self::Merged => Some(View::Column(Column::Merged)),
            Self::Unreleased => Some(View::Column(Column::Unreleased)),
            Self::LastCommit => None,
        }
    }

    /// Parses saved IDs, drops unknowns/duplicates, pins `Project` first, and appends missing.
    pub fn normalize(ids: Option<&[String]>) -> [Self; COUNT] {
        let mut out = Vec::with_capacity(COUNT);
        let mut seen = [false; COUNT];
        out.push(Self::Project);
        seen[Self::Project.index()] = true;
        if let Some(ids) = ids {
            for id in ids {
                if let Some(col) = Self::from_id(id)
                    && !seen[col.index()]
                {
                    seen[col.index()] = true;
                    out.push(col);
                }
            }
        }
        for col in Self::ALL {
            if !seen[col.index()] {
                out.push(col);
            }
        }
        out.try_into().expect("every column appears once")
    }
}

/// What each column needs, and what can be given up when the window is narrow.
#[derive(Clone, Copy)]
pub struct Room {
    pub needed: [f32; COUNT],
    /// A second reason in the status.
    pub second: f32,
    pub release: f32,
    /// Kept for CI states that no PR has now.
    pub spare: f32,
    /// The words over each number.
    pub words: [f32; COUNT],
    /// Title width with trailing space when a column sits rightmost.
    pub last_title: [f32; COUNT],
}

/// Column positions shared by every row, so numbers line up.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Columns {
    pub order: [BoardColumn; COUNT],
    /// The rightmost one on screen.
    pub last: BoardColumn,
    x: [f32; COUNT],
    w: [f32; COUNT],
    pub shows_release: bool,
    pub shows_last_commit: bool,
    pub shows_words: bool,
}

impl Columns {
    pub fn x(&self, col: BoardColumn) -> f32 {
        self.x[col.index()]
    }

    pub fn w(&self, col: BoardColumn) -> f32 {
        self.w[col.index()]
    }

    pub fn shows(&self, col: BoardColumn) -> bool {
        self.shows_last_commit || col != BoardColumn::LastCommit
    }

    /// The order if `dragged` is dropped at `x`. A hidden column keeps its neighbours.
    pub fn drop_order(&self, dragged: BoardColumn, x: f32) -> [BoardColumn; COUNT] {
        if dragged == BoardColumn::Project || !self.shows(dragged) {
            return self.order;
        }
        let shown = |&c: &BoardColumn| c != dragged && self.shows(c);
        let before = self.order.into_iter().take_while(|&c| c != dragged).filter(shown).last();
        let passed = |&c: &BoardColumn| shown(&c) && self.x(c) + self.w(c) / 2. < x;
        // Never before `Project`.
        let after = self.order.into_iter().rfind(passed).unwrap_or(BoardColumn::Project);
        if before == Some(after) {
            return self.order;
        }
        let mut order: Vec<_> = self.order.into_iter().filter(|&c| c != dragged).collect();
        let at = order.iter().position(|&c| c == after).map_or(1, |i| i + 1);
        order.insert(at, dragged);
        order.try_into().expect("every column appears once")
    }

    /// Gives up one thing at a time until it fits, in the order of `Room`, with the last commit
    /// before the words. The status gives the rest: numbers are never cut.
    pub fn fit(total: f32, room: Room, order: [BoardColumn; COUNT]) -> Self {
        let mut needed = room.needed;
        // Reserve trailing title space for the rightmost column before shedding decisions.
        let mut last = order[COUNT - 1];
        let keep_title = |needed: &mut [f32; COUNT], last: BoardColumn| {
            let i = last.index();
            needed[i] = needed[i].max(room.last_title[i]);
        };
        keep_title(&mut needed, last);
        let fits = |n: &[f32; COUNT]| n.iter().sum::<f32>() <= total;
        if !fits(&needed) {
            needed[BoardColumn::Status.index()] -= room.second;
        }
        let shows_release = fits(&needed);
        if !shows_release {
            needed[BoardColumn::Unreleased.index()] -= room.release;
            keep_title(&mut needed, last);
        }
        if !fits(&needed) {
            needed[BoardColumn::Prs.index()] -= room.spare;
        }
        let shows_last_commit = fits(&needed);
        if !shows_last_commit {
            needed[BoardColumn::LastCommit.index()] = 0.;
            if last == BoardColumn::LastCommit {
                last = order[COUNT - 2];
            }
            keep_title(&mut needed, last);
        }
        let shows_words = fits(&needed);
        if !shows_words {
            needed.iter_mut().zip(room.words).for_each(|(n, words)| *n -= words);
            // Reapply after word subtraction so the rightmost title is never clipped.
            keep_title(&mut needed, last);
        }
        let over = needed.iter().sum::<f32>() - total;
        if over > 0. {
            let status = BoardColumn::Status.index();
            needed[status] = (needed[status] - over).max(STATUS_MIN);
        }
        let spread = Self::spread(total, needed, order);
        Self { last, shows_release, shows_last_commit, shows_words, ..spread }
    }

    /// Splits what is left over between the flexible columns, never below what each one needs.
    fn spread(total: f32, needed: [f32; COUNT], order: [BoardColumn; COUNT]) -> Self {
        let mut w = needed;
        let mut flexible: Vec<usize> = (0..COUNT).filter(|&i| SHARES[i] > 0.).collect();
        loop {
            let taken: f32 = (0..COUNT).filter(|i| !flexible.contains(i)).map(|i| needed[i]).sum();
            let shares: f32 = flexible.iter().map(|&i| SHARES[i]).sum();
            let unit = (total - taken) / shares;
            let before = flexible.len();
            flexible.retain(|&i| unit * SHARES[i] >= needed[i]);
            if flexible.len() == before {
                flexible.iter().for_each(|&i| w[i] = unit * SHARES[i]);
                break;
            }
            if flexible.is_empty() {
                break;
            }
        }
        let mut x = [0.; COUNT];
        let mut cursor: f32 = 0.;
        for col in order {
            let i = col.index();
            x[i] = cursor.round();
            cursor += w[i];
        }
        let last = order[COUNT - 1];
        let (shows_release, shows_last_commit, shows_words) = (true, true, true);
        Self { order, last, x, w, shows_release, shows_last_commit, shows_words }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Room = Room {
        needed: [120., 200., 250., 130., 130., 60., 60., 160., 90.],
        second: 30.,
        release: 50.,
        spare: 40.,
        words: [0., 0., 20., 20., 20., 0., 0., 10., 0.],
        last_title: [100., 100., 80., 145., 90., 90., 110., 100., 90.],
    };

    #[test]
    fn fills_the_width_and_respects_what_each_needs() {
        let c = Columns::fit(1300., ROOM, BoardColumn::ALL);
        assert!(c.shows_release && c.shows_last_commit && c.shows_words);
        assert!((c.w.iter().sum::<f32>() - 1300.).abs() < 0.1);
        assert!(c.w.iter().zip(ROOM.needed).all(|(w, n)| *w >= n));
    }

    #[test]
    fn a_narrow_board_drops_the_least_important_first() {
        let at = |total: f32| {
            let c = Columns::fit(total, ROOM, BoardColumn::ALL);
            assert!(c.w.iter().sum::<f32>() <= total + 0.1, "{total}");
            (c.shows_release, c.shows_last_commit, c.shows_words)
        };
        assert_eq!(at(1170.), (true, true, true));
        assert_eq!(at(1130.), (false, true, true));
        assert_eq!(at(1000.), (false, false, true));
        assert_eq!(at(950.), (false, false, false));
        assert_eq!(at(890.), (false, false, false));
        assert!(Columns::fit(890., ROOM, BoardColumn::ALL).w[1] < ROOM.needed[1] - ROOM.second);
    }

    #[test]
    fn normalize_pins_project_drops_bad_ids_and_appends_missing() {
        assert_eq!(BoardColumn::normalize(None), BoardColumn::ALL);
        assert_eq!(BoardColumn::normalize(Some(&[])), BoardColumn::ALL);
        let raw = vec![
            "unknown".into(),
            "issues".into(),
            "project".into(),
            "issues".into(),
            "last_commit".into(),
        ];
        assert_eq!(
            BoardColumn::normalize(Some(&raw)),
            [
                BoardColumn::Project,
                BoardColumn::Issues,
                BoardColumn::LastCommit,
                BoardColumn::Status,
                BoardColumn::Prs,
                BoardColumn::Bugs,
                BoardColumn::Commits,
                BoardColumn::Merged,
                BoardColumn::Unreleased,
            ]
        );
    }

    #[test]
    fn drop_order_moves_columns_pins_project_and_preserves_hidden_last_commit() {
        let cols = Columns::fit(1300., ROOM, BoardColumn::ALL);
        let issues_past = cols.x(BoardColumn::Issues) + cols.w(BoardColumn::Issues) / 2. + 1.;
        let moved_right = cols.drop_order(BoardColumn::Prs, issues_past);
        assert_eq!(moved_right[2], BoardColumn::Issues);
        assert_eq!(moved_right[3], BoardColumn::Prs);

        let moved_left = Columns::fit(1300., ROOM, moved_right).drop_order(BoardColumn::Prs, -50.);
        assert_eq!(moved_left[0], BoardColumn::Project);
        assert_eq!(moved_left[1], BoardColumn::Prs);

        let unchanged = cols
            .drop_order(BoardColumn::Prs, cols.x(BoardColumn::Prs) + cols.w(BoardColumn::Prs) / 2.);
        assert_eq!(unchanged, BoardColumn::ALL);

        let pinned = cols.drop_order(BoardColumn::Project, 900.);
        assert_eq!(pinned, BoardColumn::ALL);

        let mut interior = BoardColumn::ALL;
        interior.swap(4, 8);
        let narrow = Columns::fit(1000., ROOM, interior);
        assert!(!narrow.shows_last_commit);
        let far_right = narrow.x(BoardColumn::Bugs) + narrow.w(BoardColumn::Bugs);
        let after = narrow.drop_order(BoardColumn::Prs, far_right);
        let hidden = after.iter().position(|&c| c == BoardColumn::LastCommit).unwrap();
        assert_eq!(
            (after[hidden - 1], after[hidden + 1]),
            (BoardColumn::Issues, BoardColumn::Commits),
            "a hidden column keeps its neighbours"
        );
        assert_eq!(after[0], BoardColumn::Project);
        assert_eq!(after.last(), Some(&BoardColumn::Prs));
    }

    #[test]
    fn a_column_dropped_where_it_was_changes_nothing() {
        let mut order = BoardColumn::ALL;
        order[2..].rotate_right(1);
        let narrow = Columns::fit(1000., ROOM, order);
        assert!(!narrow.shows_last_commit && order[2] == BoardColumn::LastCommit);
        let title = narrow.x(BoardColumn::Prs) + 20.;
        assert_eq!(narrow.drop_order(BoardColumn::Prs, title), order);
    }

    #[test]
    fn last_title_keeps_rightmost_visible_column_unclipped_even_without_words() {
        let mut merged_last = BoardColumn::ALL;
        merged_last.swap(6, 8);
        let c = Columns::fit(1000., ROOM, merged_last);
        assert!(!c.shows_last_commit);
        assert!(
            c.w(BoardColumn::Merged) >= ROOM.last_title[BoardColumn::Merged.index()],
            "Merged last: {}",
            c.w(BoardColumn::Merged)
        );

        let mut issues_last = BoardColumn::ALL;
        issues_last.swap(3, 8);
        let c = Columns::fit(950., ROOM, issues_last);
        assert!(!c.shows_last_commit && !c.shows_words);
        assert!(
            c.w(BoardColumn::Issues) >= ROOM.last_title[BoardColumn::Issues.index()],
            "Issues last without words: {}",
            c.w(BoardColumn::Issues)
        );
    }

    #[test]
    fn last_title_reserves_space_before_dropping_words_over_release() {
        let mut room = ROOM;
        room.last_title[BoardColumn::LastCommit.index()] = 108.;
        let c = Columns::fit(1175., room, BoardColumn::ALL);
        assert!(!c.shows_release && c.shows_last_commit && c.shows_words);
    }

    #[test]
    fn unreleased_last_keeps_last_title_when_release_hides() {
        let mut room = ROOM;
        room.last_title[BoardColumn::Unreleased.index()] = 140.;
        let mut unreleased_last = BoardColumn::ALL;
        unreleased_last.swap(BoardColumn::Unreleased.index(), 8);
        let c = Columns::fit(1150., room, unreleased_last);
        assert!(!c.shows_release && c.shows_last_commit && c.shows_words);
        assert!(
            c.w(BoardColumn::Unreleased) >= room.last_title[BoardColumn::Unreleased.index()],
            "Unreleased last without release: {}",
            c.w(BoardColumn::Unreleased)
        );
    }

    #[test]
    fn hidden_last_commit_in_interior_slot_leaves_no_gap() {
        let order = [
            BoardColumn::Project,
            BoardColumn::Status,
            BoardColumn::LastCommit,
            BoardColumn::Prs,
            BoardColumn::Issues,
            BoardColumn::Bugs,
            BoardColumn::Commits,
            BoardColumn::Merged,
            BoardColumn::Unreleased,
        ];
        let c = Columns::fit(1000., ROOM, order);
        assert!(!c.shows_last_commit);
        assert_eq!(c.w(BoardColumn::LastCommit), 0.);
        assert_eq!(
            c.x(BoardColumn::Prs),
            (c.x(BoardColumn::Status) + c.w(BoardColumn::Status)).round()
        );
    }
}
