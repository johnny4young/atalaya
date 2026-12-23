/// Name, status, six numbers and last commit.
pub const COUNT: usize = 9;
const SHARES: [f32; COUNT] = [0., 1.2, 1.5, 1., 1., 1., 1., 1., 0.];

/// The icon and a short reason.
const STATUS_MIN: f32 = 130.;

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
}

/// Column positions shared by every row, so numbers line up.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Columns {
    pub x: [f32; COUNT],
    pub w: [f32; COUNT],
    pub shows_release: bool,
    pub shows_last_commit: bool,
    pub shows_words: bool,
}

impl Columns {
    /// Gives up one thing at a time until it fits, in the order of `Room`, with the last commit
    /// before the words. The status gives the rest: numbers are never cut.
    pub fn fit(total: f32, room: Room) -> Self {
        let mut needed = room.needed;
        let fits = |n: &[f32; COUNT]| n.iter().sum::<f32>() <= total;
        if !fits(&needed) {
            needed[1] -= room.second;
        }
        let shows_release = fits(&needed);
        if !shows_release {
            needed[COUNT - 2] -= room.release;
        }
        if !fits(&needed) {
            needed[2] -= room.spare;
        }
        let shows_last_commit = fits(&needed);
        if !shows_last_commit {
            needed[COUNT - 1] = 0.;
        }
        let shows_words = fits(&needed);
        if !shows_words {
            needed.iter_mut().zip(room.words).for_each(|(n, words)| *n -= words);
        }
        let over = needed.iter().sum::<f32>() - total;
        if over > 0. {
            needed[1] = (needed[1] - over).max(STATUS_MIN);
        }
        Self { shows_release, shows_last_commit, shows_words, ..Self::spread(total, needed) }
    }

    /// Splits what is left over between the flexible columns, never below what each one needs.
    fn spread(total: f32, needed: [f32; COUNT]) -> Self {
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
        for i in 1..COUNT {
            x[i] = (x[i - 1] + w[i - 1]).round();
        }
        Self { x, w, shows_release: true, shows_last_commit: true, shows_words: true }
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
    };

    #[test]
    fn fills_the_width_and_respects_what_each_needs() {
        let c = Columns::fit(1300., ROOM);
        assert!(c.shows_release && c.shows_last_commit && c.shows_words);
        assert!((c.w.iter().sum::<f32>() - 1300.).abs() < 0.1);
        assert!(c.w.iter().zip(ROOM.needed).all(|(w, n)| *w >= n));
    }

    #[test]
    fn a_narrow_board_drops_the_least_important_first() {
        let at = |total: f32| {
            let c = Columns::fit(total, ROOM);
            assert!(c.w.iter().sum::<f32>() <= total + 0.1, "{total}");
            (c.shows_release, c.shows_last_commit, c.shows_words)
        };
        assert_eq!(at(1170.), (true, true, true));
        assert_eq!(at(1130.), (false, true, true));
        assert_eq!(at(1000.), (false, false, true));
        assert_eq!(at(950.), (false, false, false));
        assert_eq!(at(890.), (false, false, false));
        assert!(Columns::fit(890., ROOM).w[1] < ROOM.needed[1] - ROOM.second);
    }
}
