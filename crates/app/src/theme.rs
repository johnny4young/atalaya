//! The measures every screen shares, so a change here reaches all of them.
//! Colour lives in the palette.
use crate::palette::Palette;
use gpui_kit::{
    Animation, App, BoxShadow, Result, base::animation::cubic_bezier, black, point, px,
};
use std::{borrow::Cow, time::Duration};

/// Packed with the app, so the board measures the same on every system.
pub const FONT: &str = "Inter";

/// Makes the packed faces known to the window. Without them the system font stands in.
pub fn load_fonts(cx: &App) -> Result<()> {
    let faces: [&'static [u8]; 4] = [
        include_bytes!("../fonts/Inter-Regular.ttf"),
        include_bytes!("../fonts/Inter-Italic.ttf"),
        include_bytes!("../fonts/Inter-Medium.ttf"),
        include_bytes!("../fonts/Inter-SemiBold.ttf"),
    ];
    cx.text_system().add_fonts(faces.into_iter().map(Cow::Borrowed).collect())
}

/// Letter sizes, smallest first.
pub mod text {
    /// What a number is, and badges.
    pub const XS: f32 = 11.;
    /// Notes beside the text: ages, tags, code.
    pub const SM: f32 = 12.;
    /// Rows that are read in a list.
    pub const MD: f32 = 13.;
    pub const BASE: f32 = 14.;
    /// Numbers and the titles of a card.
    pub const LG: f32 = 16.;
    /// A heading inside what is read.
    pub const HEAD: f32 = 18.;
    /// The title of what is read, or of a card that stands alone.
    pub const XL: f32 = 20.;
    /// A code to type somewhere else.
    pub const DISPLAY: f32 = 30.;

    /// Line heights of the text that runs over several lines.
    pub const LINE: f32 = 20.;
    pub const LINE_READING: f32 = 22.;
    pub const LINE_XL: f32 = 28.;
}

/// Corners, from what is pressed to what holds everything.
pub mod radius {
    /// Controls, pills and the selection.
    pub const SM: f32 = 8.;
    /// Blocks inside a card.
    pub const MD: f32 = 10.;
    /// What floats over the window.
    pub const LG: f32 = 12.;
    /// The cards the window is made of.
    pub const XL: f32 = 16.;
}

/// What is pressed.
pub mod control {
    pub const SM: f32 = 28.;
    pub const MD: f32 = 32.;
    pub const LG: f32 = 40.;
    /// A line of a menu or a list.
    pub const ROW: f32 = 34.;
    /// From the edge to the text.
    pub const PAD: f32 = 10.;
    /// Between an icon and its text.
    pub const GAP: f32 = 6.;
}

pub mod icon {
    pub const SM: f32 = 14.;
    pub const MD: f32 = 16.;
    pub const LG: f32 = 18.;
}

/// How long something takes to move, in milliseconds.
pub mod motion {
    /// What answers a press: a menu, a list.
    pub const FAST: u64 = 140;
    /// What goes from one place to another.
    pub const BASE: u64 = 200;
    /// What covers the window, and its colours.
    pub const SLOW: u64 = 260;
    /// One breath of what is still being read.
    pub const PULSE: u64 = 1400;
}

/// Leaves fast and settles, like something with weight.
pub fn curve(t: f32) -> f32 {
    cubic_bezier(0.2, 0.8, 0.2, 1.)(t)
}

pub fn ease(ms: u64) -> Animation {
    Animation::new(Duration::from_millis(ms)).with_easing(curve)
}

/// How far something stands from what is under it.
#[derive(Clone, Copy)]
pub enum Lift {
    Card,
    Overlay,
    Sheet,
}

impl Palette {
    /// Darker at night, where a soft shadow is lost against the background.
    pub fn shadow(&self, lift: Lift) -> Vec<BoxShadow> {
        let shade = |y: f32, blur: f32, light: f32, night: f32| BoxShadow {
            color: black().opacity(if self.dark { night } else { light }),
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        };
        match lift {
            Lift::Card => vec![shade(1., 2., 0.05, 0.3)],
            Lift::Overlay => vec![shade(1., 3., 0.08, 0.4), shade(6., 16., 0.1, 0.5)],
            Lift::Sheet => vec![shade(4., 12., 0.08, 0.4), shade(16., 40., 0.16, 0.6)],
        }
    }
}
