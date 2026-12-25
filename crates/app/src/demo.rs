//! Made-up events over saved data, only to see how the board reacts to changes.
use crate::dashboard::Dashboard;
use atalaya_core::{Ci, Item, Kind, Repo};
use gpui_kit::*;
use std::time::Duration;

/// Eight steps that end where they began, so the numbers never drift.
/// Each one happens in the first or the last quiet repo with an open PR.
const STEPS: [(Place, Step); 8] = [
    (Place::First, Step::Ci(Ci::Pending)),
    (Place::First, Step::Ci(Ci::Success)),
    (Place::Last, Step::CloseIssue),
    (Place::Last, Step::Ci(Ci::Pending)),
    (Place::Last, Step::Ci(Ci::Failure)),
    (Place::Last, Step::Ci(Ci::Pending)),
    (Place::Last, Step::Ci(Ci::Success)),
    (Place::Last, Step::ReopenIssue),
];

#[derive(Clone, Copy)]
enum Place {
    First,
    Last,
}

#[derive(Clone, Copy)]
enum Step {
    Ci(Ci),
    CloseIssue,
    ReopenIssue,
}

pub fn start(window: &mut Window, cx: &mut Context<Dashboard>) {
    cx.spawn_in(window, async move |this, cx| {
        for step in (0..).map(|n| n % STEPS.len()) {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            // Nothing moves while the pointer is on the board and about to click.
            while this.read_with(cx, |this, _| this.pointed).unwrap_or(false) {
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
            if this.update_in(cx, |this, window, cx| this.simulate(step, window, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
}

impl Dashboard {
    #[doc(hidden)]
    pub fn simulate(&mut self, step: usize, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.snapshot.now;
        let (place, step) = STEPS[step];
        let home = self.snapshot.spaces.iter().position(|s| !s.is_all()).unwrap_or(0);
        let repos = &mut self.snapshot.spaces[home].repos;
        // Fixed on the first step: later ones change what "quiet" would match.
        let actors = self.actors.get_or_insert_with(|| {
            let quiet = |r: &Repo| {
                let mut prs = r.open_prs().peekable();
                prs.peek().is_some() && prs.all(|p| p.ci == Some(Ci::Success))
            };
            (0..repos.len()).filter(|&i| quiet(&repos[i])).collect()
        });
        let actor = match place {
            Place::First => actors.first(),
            Place::Last => actors.last(),
        };
        let Some(&actor) = actor else { return };
        let repo = &mut repos[actor];
        match step {
            Step::Ci(ci) => {
                if let Some(pr) = repo.items.iter_mut().find(|i| i.is_open(Kind::Pr)) {
                    pr.ci = Some(ci);
                }
            }
            Step::CloseIssue => {
                if let Some(issue) = repo.items.iter_mut().find(|i| i.is_open(Kind::Issue)) {
                    issue.closed = Some(now);
                }
            }
            Step::ReopenIssue => {
                let mine = |i: &&mut Item| i.kind == Kind::Issue && i.closed == Some(now);
                if let Some(issue) = repo.items.iter_mut().find(mine) {
                    issue.closed = None;
                }
            }
        }
        self.snapshot.gather();
        self.update_board(window, cx);
    }
}
