use crate::palette::Tone;
use atalaya_core::{Ci, Item, Kind};
use gpui_kit::{prelude::*, *};
use std::{borrow::Cow, time::Duration};

macro_rules! icons {
    ($($name:ident => $body:expr),* $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub enum Icon { $($name),* }

        impl Icon {
            fn path(self) -> &'static str {
                match self { $(Icon::$name => concat!("board/", stringify!($name), ".svg")),* }
            }
        }

        fn body(path: &str) -> Option<&'static str> {
            $(if path == concat!("board/", stringify!($name), ".svg") { return Some($body) })*
            None
        }
    };
}

/// The sign over a faint disc of its own colour.
macro_rules! soft {
    ($sign:literal) => {
        concat!(
            r##"<circle cx="12" cy="12" r="11" fill="#000" opacity=".2" stroke="none"/>"##,
            $sign
        )
    };
}

// States carry a tinted disc so they stand out first; what a thing is stays a quiet outline.
// The outlines come from Lucide (see LICENSE-LUCIDE).
icons! {
    Ok => soft!(r##"<path d="m16.8 8.6-6.4 6.6-3.2-3.2" stroke-width="2.6"/>"##),
    Bad => soft!(r##"<path d="m15.6 8.4-7.2 7.2M8.4 8.4l7.2 7.2" stroke-width="2.6"/>"##),
    Attention => soft!(r##"<path d="M12 6.8v6M12 17h.01" stroke-width="2.8"/>"##),
    Running => soft!(r##"<path d="M12 6.5a5.5 5.5 0 1 1-5.5 5.5" stroke-width="2.6"/>"##),
    Cancelled => soft!(r##"<path d="M8 12h8" stroke-width="2.6"/>"##),
    Conflict => soft!(r##"<path d="M7 9.6h9.4L14 7.2M17 14.4H7.6l2.4 2.4" stroke-width="2.2"/>"##),
    PrOpen => r##"<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M13 6h3a2 2 0 0 1 2 2v7"/><line x1="6" x2="6" y1="9" y2="21"/>"##,
    PrMerged => r##"<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M6 21V9a9 9 0 0 0 9 9"/>"##,
    PrClosed => r##"<path d="m15.5 3.5 5 5"/><path d="m15.5 8.5 5-5"/><path d="M18 11.62V15"/><path d="M6 9v12"/><circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/>"##,
    IssueOpen => r##"<circle cx="12" cy="12" r="1"/><circle cx="12" cy="12" r="10"/>"##,
    IssueClosed => r##"<circle cx="12" cy="12" r="10"/><path d="m16 9-5.5 5.5L8 12"/>"##,
    Commit => r##"<circle cx="12" cy="12" r="3"/><line x1="3" x2="9" y1="12" y2="12"/><line x1="15" x2="21" y1="12" y2="12"/>"##,
    Download => r##"<path d="M12 15V3"/><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="m7 10 5 5 5-5"/>"##,
    Release => r##"<path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5" fill="#000"/>"##,
    Image => r##"<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"##,
    Unchecked => r##"<rect width="18" height="18" x="3" y="3" rx="2"/>"##,
    Tick => r##"<path d="M20 6 9 17l-5-5"/>"##,
    Checked => r##"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="m9 12 2 2 4-4"/>"##,
    Refresh => r##"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"##,
    Search => r##"<path d="m21 21-4.34-4.34"/><circle cx="11" cy="11" r="8"/>"##,
    Lock => r##"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"##,
    Closed => r##"<path d="m9 18 6-6-6-6"/>"##,
    Open => r##"<path d="m6 9 6 6 6-6"/>"##,
    Up => r##"<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>"##,
    Down => r##"<path d="M12 5v14"/><path d="m19 12-7 7-7-7"/>"##,
    Cross => r##"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"##,
    Info => soft!(r##"<path d="M12 11.2v6M12 7h.01" stroke-width="2.8"/>"##),
    Back => r##"<path d="m15 18-6-6 6-6"/>"##,
    Above => r##"<path d="m18 15-6-6-6 6"/>"##,
    Copy => r##"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"##,
    Link => r##"<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>"##,
    Expand => r##"<path d="M15 3h6v6"/><path d="m21 3-7 7"/><path d="m3 21 7-7"/><path d="M9 21H3v-6"/>"##,
    Shrink => r##"<path d="m14 10 7-7"/><path d="M20 10h-6V4"/><path d="m3 21 7-7"/><path d="M4 14h6v6"/>"##,
    Plus => r##"<path d="M5 12h14"/><path d="M12 5v14"/>"##,
    Minus => r##"<path d="M5 12h14"/>"##,
    Theme => r##"<circle cx="12" cy="12" r="9"/><path d="M12 3v18a9 9 0 0 0 0-18z" fill="#000"/>"##,
}

impl Icon {
    /// Spins on the GPU while CI runs: the view is not rendered again for it.
    pub fn draw(self, size: f32, color: Hsla) -> Svg {
        let icon = svg().path(self.path()).size(px(size)).flex_none().text_color(color);
        if self != Icon::Running {
            return icon;
        }
        let turn = TimedTransformation::rotation(Duration::from_millis(1600), Default::default());
        icon.with_timed_transformation(turn.with_max_fps(30.))
    }

    pub fn of(item: &Item) -> (Icon, Tone) {
        match item.kind {
            Kind::Commit => (Icon::Commit, Tone::Muted),
            Kind::Release => (Icon::Release, Tone::Muted),
            Kind::Issue if item.closed.is_some() => (Icon::IssueClosed, Tone::Muted),
            Kind::Issue => (Icon::IssueOpen, Tone::Muted),
            Kind::Pr if item.merged => (Icon::PrMerged, Tone::Muted),
            Kind::Pr if item.closed.is_some() => (Icon::PrClosed, Tone::Muted),
            Kind::Pr => Icon::of_pr(item.ci, item.conflict),
        }
    }

    /// The state of an open PR.
    pub fn of_pr(ci: Option<Ci>, conflict: bool) -> (Icon, Tone) {
        match ci {
            Some(Ci::Failure) => (Icon::Bad, Tone::Bad),
            _ if conflict => (Icon::Conflict, Tone::Attention),
            Some(Ci::Pending) => (Icon::Running, Tone::Running),
            Some(Ci::Cancelled) => (Icon::Cancelled, Tone::Muted),
            Some(Ci::Success) => (Icon::Ok, Tone::Ok),
            None => (Icon::PrOpen, Tone::Muted),
        }
    }
}

/// The board's own icons, then the ones the component library draws.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let Some(body) = body(path) else { return gpui_kit::assets::Assets.load(path) };
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"##
        );
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}
