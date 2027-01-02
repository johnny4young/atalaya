//! What the board says about a repo that GitHub does not: worked out from its items.
use crate::{Batch, Item, Kind, Repo};

const DAY: i64 = 86_400;
/// Issues of one batch are at most this far apart.
const BATCH_GAP: i64 = 30 * 60;
const BATCH_MIN: usize = 5;

impl Repo {
    pub fn empty(name: &str) -> Self {
        Self {
            name: name.into(),
            owner: None,
            from: None,
            main_failing: false,
            main_cancelled: false,
            release: None,
            released_at: None,
            ahead: 0,
            release_pending: false,
            last_commit: None,
            default_branch: None,
            lasting: Default::default(),
            ready: vec![],
            alerts_on: true,
            alerts_hidden: true,
            unread: true,
            alerts: vec![],
            alerts_total: None,
            batches: vec![],
            items: vec![],
        }
    }

    /// To be called after the items changed.
    pub fn derive(&mut self, now: i64) {
        let commits = self.items.iter().filter(|i| i.kind == Kind::Commit);
        self.last_commit = commits.map(|i| i.touched).max();
        self.release_pending = self.is_release_pending(now);
        self.batches = self.batches_of_issues();
    }

    /// There is something worth releasing and the usual time between releases went by.
    fn is_release_pending(&self, now: i64) -> bool {
        let Some(released) = self.released_at.filter(|_| self.ahead > 0) else { return false };
        let worth = |i: &Item| {
            let kind = i.title.split([':', '(', '!']).next().unwrap_or_default();
            i.kind == Kind::Commit && i.touched > released && matches!(kind, "feat" | "fix")
        };
        let usual = self.usual_days().unwrap_or(0);
        now - released >= usual * DAY && self.items.iter().any(worth)
    }

    /// Days that usually go by between releases, when there are enough of them to tell.
    pub fn usual_days(&self) -> Option<i64> {
        let mut days: Vec<i64> = self
            .items
            .iter()
            .filter(|i| i.kind == Kind::Release)
            .map(|i| i.touched.div_euclid(DAY))
            .collect();
        days.sort();
        days.dedup();
        let mut gaps: Vec<i64> = days.windows(2).map(|d| d[1] - d[0]).collect();
        gaps.sort();
        (gaps.len() > 1).then(|| gaps[gaps.len() / 2])
    }

    fn batches_of_issues(&self) -> Vec<Batch> {
        let mut issues: Vec<&Item> = self.items.iter().filter(|i| i.is_open(Kind::Issue)).collect();
        issues.sort_by(|a, b| a.by.cmp(&b.by).then_with(|| a.opened.cmp(&b.opened)));
        let mut batches: Vec<Batch> = issues
            .chunk_by(|a, b| a.by == b.by && b.opened - a.opened <= BATCH_GAP)
            .filter(|batch| batch.len() >= BATCH_MIN)
            .map(|batch| Batch {
                at: batch[0].opened,
                ids: batch.iter().map(|i| i.id.clone()).collect(),
            })
            .collect();
        batches.sort_by_key(|b| b.at);
        batches
    }
}
