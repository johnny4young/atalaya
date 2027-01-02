//! Board model and rules. No UI and no network, so every rule can be tested alone.

mod derive;
mod detail;
pub mod github;
mod lang;
mod lines;
mod model;
mod notify;
mod status;
mod time;
mod tray;

pub use detail::{Comment, Detail, Failure, File, happened, issue_in, lifespan, unchecked_in};
pub use lang::Lang;
pub use lines::{Line, lines, list_markdown};
pub use model::*;
pub use notify::{Baseline, Coalesced, Notice, NoticeTarget, Summary, coalesce, detect, parse_tag};
pub use status::{Clash, Level, Overlap, Signal};
pub use time::{Clock, epoch, iso, oldest_shown};
pub use tray::{MAX_TRAY_REPOS, TrayRepo, TraySummary};
