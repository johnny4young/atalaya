/// Name, status, five numbers and last commit.
pub const COUNT: usize = 8;
const SHARES: [f32; COUNT] = [0., 1.2, 1.5, 1., 1., 1., 1., 0.];

/// Column positions shared by every row, so numbers line up.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Columns {
    pub x: [f32; COUNT],
    pub w: [f32; COUNT],
    pub shows_release: bool,
    pub shows_last_commit: bool,
}

impl Columns {
    /// In a narrow window the release tag goes first and the last commit second,
    /// so the numbers never get cut.
    pub fn fit(total: f32, mut needed: [f32; COUNT], release: f32) -> Self {
        let fits = |n: &[f32; COUNT]| n.iter().sum::<f32>() <= total;
        let shows_release = fits(&needed);
        if !shows_release {
            needed[6] -= release;
        }
        let shows_last_commit = fits(&needed);
        if !shows_last_commit {
            needed[7] = 0.;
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
        let needed = [120., 200., 250., 130., 130., 60., 160., 90.];
        let c = Columns::fit(1300., needed, 50.);
        assert!(c.shows_release && c.shows_last_commit);
        assert!((c.w.iter().sum::<f32>() - 1300.).abs() < 0.1);
        assert!(c.w.iter().zip(needed).all(|(w, n)| *w >= n));
    }

    #[test]
    fn a_narrow_board_drops_the_least_important_first() {
        let needed = [120., 200., 250., 130., 130., 60., 160., 90.];
        let c = Columns::fit(1100., needed, 50.);
        assert!(!c.shows_release && c.shows_last_commit);
        let c = Columns::fit(1010., needed, 50.);
        assert!(!c.shows_release && !c.shows_last_commit);
        assert!(c.w.iter().sum::<f32>() <= 1010.1);
    }
}
