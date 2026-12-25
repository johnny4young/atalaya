use gpui_kit::{Hsla, Rgba, rgb};

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Hsla,
    pub card: Hsla,
    pub ink: Hsla,
    pub mid: Hsla,
    pub line: Hsla,
    pub soft: Hsla,
    /// Under the pointer while it is held down.
    pub press: Hsla,
    pub ok: Hsla,
    pub run: Hsla,
    pub attention: Hsla,
    pub bad: Hsla,
    pub dark: bool,
}

/// Colour only ever means state; everything else is ink or muted.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    Ink,
    Muted,
    Ok,
    Running,
    Attention,
    Bad,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let c = |light: u32, night: u32| Hsla::from(rgb(if dark { night } else { light }));
        Self {
            bg: c(0xeef0f2, 0x0e1012),
            card: c(0xffffff, 0x181b1e),
            ink: c(0x14181c, 0xeceff1),
            mid: c(0x59626b, 0xa0a9b1),
            line: c(0xdfe3e6, 0x2a2f34),
            soft: c(0xf3f5f6, 0x202428),
            press: c(0xd3d8dc, 0x353b41),
            ok: c(0x1a7f45, 0x5fd08c),
            run: c(0x1765c1, 0x75b5ff),
            attention: c(0x8f5a00, 0xf0b44c),
            bad: c(0xc02a20, 0xff8b7e),
            dark,
        }
    }

    /// On the way to another palette. Shadows are those of where it goes.
    pub fn towards(&self, to: &Self, t: f32) -> Self {
        let mix = |a: Hsla, b: Hsla| {
            let (a, b) = (a.to_rgb(), b.to_rgb());
            let part = |a: f32, b: f32| a + (b - a) * t;
            Hsla::from(Rgba { r: part(a.r, b.r), g: part(a.g, b.g), b: part(a.b, b.b), a: 1. })
        };
        Self {
            bg: mix(self.bg, to.bg),
            card: mix(self.card, to.card),
            ink: mix(self.ink, to.ink),
            mid: mix(self.mid, to.mid),
            line: mix(self.line, to.line),
            soft: mix(self.soft, to.soft),
            press: mix(self.press, to.press),
            ok: mix(self.ok, to.ok),
            run: mix(self.run, to.run),
            attention: mix(self.attention, to.attention),
            bad: mix(self.bad, to.bad),
            dark: to.dark,
        }
    }

    pub fn tone(&self, tone: Tone) -> Hsla {
        match tone {
            Tone::Ink => self.ink,
            Tone::Muted => self.mid,
            Tone::Ok => self.ok,
            Tone::Running => self.run,
            Tone::Attention => self.attention,
            Tone::Bad => self.bad,
        }
    }
}
