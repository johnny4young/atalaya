/// Name, status, six numbers and last commit.
pub const COUNT: usize = 9;
const SHARES: [f32; COUNT] = [0., 1.2, 1.5, 1., 1., 1., 1., 1., 0.];

/// The icon and a short reason.
const STATUS_MIN: f32 = 130.;

/// Column positions shared by every row, so numbers line up.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Columns {
    pub x: [f32; COUNT],
    pub w: [f32; COUNT],
    pub shows_release: bool,
    pub shows_last_commit: bool,
}

impl Columns {
    /// When it does not fit, the release tag goes first, then the room kept for CI states that
    /// are not there, then the last commit. The status gives the rest: numbers are never cut.
    pub fn fit(total: f32, mut needed: [f32; COUNT], release: f32, spare: f32) -> Self {
        let fits = |n: &[f32; COUNT]| n.iter().sum::<f32>() <= total;
        let shows_release = fits(&needed);
        if !shows_release {
            needed[COUNT - 2] -= release;
        }
        if !fits(&needed) {
            needed[2] -= spare;
        }
        let shows_last_commit = fits(&needed);
        if !shows_last_commit {
            needed[COUNT - 1] = 0.;
        }
        let over = needed.iter().sum::<f32>() - total;
        if over > 0. {
            needed[1] = (needed[1] - over).max(STATUS_MIN);
        }
        Self { shows_release, shows_last_commit, ..Self::spread(total, needed) }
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
        Self { x, w, shows_release: true, shows_last_commit: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_the_width_and_respects_what_each_needs() {
        let needed = [120., 200., 250., 130., 130., 60., 60., 160., 90.];
        let c = Columns::fit(1300., needed, 50., 40.);
        assert!(c.shows_release && c.shows_last_commit);
        assert!((c.w.iter().sum::<f32>() - 1300.).abs() < 0.1);
        assert!(c.w.iter().zip(needed).all(|(w, n)| *w >= n));
    }

    #[test]
    fn a_narrow_board_drops_the_least_important_first() {
        let needed = [120., 200., 250., 130., 130., 60., 60., 160., 90.];
        let c = Columns::fit(1160., needed, 50., 40.);
        assert!(!c.shows_release && c.shows_last_commit);
        let c = Columns::fit(1030., needed, 50., 40.);
        assert!(!c.shows_release && !c.shows_last_commit);
        assert!(c.w.iter().sum::<f32>() <= 1030.1);
        let c = Columns::fit(990., needed, 50., 40.);
        assert!(c.w[1] < needed[1] && c.w.iter().sum::<f32>() <= 990.1);
    }
}
