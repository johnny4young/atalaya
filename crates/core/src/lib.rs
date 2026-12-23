//! Board model and rules. No UI and no network, so every rule can be tested alone.

mod lines;
mod model;
mod status;
mod time;

pub use lines::{Line, lines};
pub use model::*;
pub use status::{Clash, Level};
pub use time::Clock;
