//! The parts every screen is built from, each with all its states.
use crate::{
    icons::Icon,
    palette::{Palette, Tone},
    theme::{Lift, control, ease, icon, motion, radius, text},
};
use atalaya_core::Lang;
use gpui_kit::{
    base::TestSupportExt as _,
    component::{ActiveTheme as _, tooltip::Tooltip},
    prelude::*,
    *,
};
use std::{cell::RefCell, rc::Rc, time::Duration};

/// What a control sits on, which decides the colours of its states.
#[derive(Clone, Copy, PartialEq)]
pub enum On {
    /// The background of the window.
    Ground,
    Card,
    /// A block inside a card.
    Soft,
}

impl Palette {
    fn hover(&self, on: On) -> Hsla {
        match on {
            On::Ground => self.card,
            On::Card => self.soft,
            On::Soft => self.line,
        }
    }

    fn pressed(&self, on: On) -> Hsla {
        match on {
            On::Ground | On::Card => self.line,
            On::Soft => self.press,
        }
    }

    /// Drawn outside the control, so reaching it with the keyboard moves nothing.
    fn ring(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: self.run,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(2.),
            inset: false,
        }]
    }
}

/// The states of what is pressed. An element takes one of them, once.
pub trait Pressable: Sized {
    /// Answers the pointer over it, a press, and the keyboard reaching it.
    fn pressable(self, p: Palette, on: On) -> Self;
    /// The one of a group that is on: it stands out and no longer answers the pointer.
    fn chosen(self, p: Palette, on: On) -> Self;
    /// The one that is on, over a box that a track draws and slides.
    fn riding(self, p: Palette) -> Self;
    /// Stays in its place but does nothing.
    fn off(self) -> Self;
}

impl Pressable for Stateful<Div> {
    fn pressable(self, p: Palette, on: On) -> Self {
        let (hover, pressed, ring) = (p.hover(on), p.pressed(on), p.ring());
        self.rounded(px(radius::SM))
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .active(move |d| d.bg(pressed))
            .focus_visible(move |d| d.shadow(ring))
    }

    fn chosen(self, p: Palette, on: On) -> Self {
        let ring = p.ring();
        self.rounded(px(radius::SM))
            .cursor_pointer()
            .bg(p.hover(on))
            .font_weight(FontWeight::SEMIBOLD)
            .when(on == On::Ground, |d| d.shadow(p.shadow(Lift::Card)))
            .focus_visible(move |d| d.shadow(ring))
    }

    fn riding(self, p: Palette) -> Self {
        let ring = p.ring();
        self.rounded(px(radius::SM))
            .cursor_pointer()
            .font_weight(FontWeight::SEMIBOLD)
            .focus_visible(move |d| d.shadow(ring))
    }

    fn off(self) -> Self {
        self.rounded(px(radius::SM)).opacity(0.38)
    }
}

/// The box of the one that is on, in a group.
fn chosen_box(p: Palette, on: On) -> Div {
    div()
        .rounded(px(radius::SM))
        .bg(p.hover(on))
        // Over the background it is a card of its own.
        .when(on == On::Ground, |d| d.shadow(p.shadow(Lift::Card)))
}

/// The box of a button, before it takes a state.
fn frame(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.into())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(control::GAP))
        .h(px(control::MD))
        .min_w(px(control::MD))
}

/// What is pressed to do something: text, an icon, or both, given as children.
pub fn button(
    p: Palette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: On,
) -> Stateful<Div> {
    frame(id, label).pressable(p, on)
}

/// A button of only an icon, which says what it does when the pointer rests on it.
pub fn icon_button(
    p: Palette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Icon,
    on: On,
    enabled: bool,
    keys: Option<&'static str>,
) -> Stateful<Div> {
    let label = label.into();
    let base = frame(id, label.clone()).child(icon.draw(icon::MD, p.ink));
    let base = match keys {
        Some(keys) => base.tooltip(tip_keys(p, label, keys)),
        None => base.tooltip(tip(p, label)),
    };
    if enabled { base.pressable(p, on) } else { base.off() }
}

/// The main action of a card.
pub fn primary(
    p: Palette,
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    enabled: bool,
) -> Stateful<Div> {
    let (text, ring) = (text.into(), p.ring());
    let base = div()
        .id(id)
        .role(Role::Button)
        .aria_label(text.clone())
        .flex()
        .items_center()
        .justify_center()
        .h(px(control::LG))
        .px(px(control::PAD + 6.))
        .rounded(px(radius::MD))
        .bg(p.ink)
        .text_color(p.card)
        .font_weight(FontWeight::SEMIBOLD)
        .child(text);
    // It still says what is going on, so it fades less than a button with nothing to do.
    if !enabled {
        return base.opacity(0.6);
    }
    base.cursor_pointer()
        .hover(|d| d.opacity(0.88))
        .active(|d| d.opacity(0.76))
        .focus_visible(move |d| d.shadow(ring))
}

/// A line of a menu. The one in use carries a tick.
pub fn option(
    p: Palette,
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    chosen: bool,
) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        .role(Role::MenuItem)
        .aria_label(text.clone())
        .aria_selected(chosen)
        .flex()
        .items_center()
        .gap(px(control::PAD))
        .h(px(control::ROW))
        .px(px(control::PAD))
        .pressable(p, On::Card)
        .when(chosen, |d| d.font_weight(FontWeight::SEMIBOLD))
        .child(div().flex_1().child(text))
        .when(chosen, |d| d.child(Icon::Tick.draw(icon::MD, p.ink)))
}

/// One of several that share a place, like a period or a tab.
/// `rides` when a track already draws the box of the chosen one.
pub fn segment(
    p: Palette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    chosen: bool,
    on: On,
    rides: bool,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .aria_label(label.into())
        .aria_selected(chosen)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(control::GAP))
        .h(px(control::MD))
        .px(px(control::PAD));
    match (chosen, rides) {
        (true, true) => base.riding(p),
        (true, false) => base.chosen(p, on),
        _ => base.text_color(p.mid).pressable(p, on),
    }
}

/// Where the parts of a group were last drawn, so one box slides from the old choice to the new.
#[derive(Clone, Default)]
pub struct Track(Rc<RefCell<Slide>>);

#[derive(Default)]
struct Slide {
    /// The group itself, then each of its parts.
    drawn: Vec<Bounds<Pixels>>,
    chosen: Option<usize>,
    from: Option<Bounds<Pixels>>,
    moves: usize,
    /// The last frame that drew the group.
    seen: u64,
}

impl Slide {
    /// Measured from the corner of the group.
    fn part(&self, n: usize) -> Option<Bounds<Pixels>> {
        let (group, part) = (self.drawn.first()?, self.drawn.get(n + 1)?);
        Some(Bounds { origin: part.origin - group.origin, size: part.size })
    }
}

impl Track {
    /// Whether the box of this part is drawn by the track. Until it knows where, the part draws it.
    pub fn holds(&self, n: usize) -> bool {
        self.0.borrow().part(n).is_some()
    }

    /// The group, with the box under its parts. They are added to it as children.
    pub fn row(&self, p: Palette, on: On, chosen: Option<usize>, frame: u64) -> Div {
        let mut slide = self.0.borrow_mut();
        // A group that was off screen comes back with its box at rest.
        if slide.seen + 1 < frame {
            slide.chosen = None;
        }
        slide.seen = frame;
        if slide.chosen != chosen {
            slide.from = slide.chosen.and_then(|was| slide.part(was));
            slide.chosen = chosen;
            slide.moves += usize::from(slide.from.is_some());
        }
        let moves = slide.moves;
        let to = chosen.and_then(|n| slide.part(n));
        let moving = to.map(|to| {
            let from = slide.from.unwrap_or(to);
            let place = move |d: Div, t: f32| {
                let at = |a: Pixels, b: Pixels| a + (b - a) * t;
                d.left(at(from.origin.x, to.origin.x))
                    .top(at(from.origin.y, to.origin.y))
                    .w(at(from.size.width, to.size.width))
                    .h(at(from.size.height, to.size.height))
            };
            let shape = chosen_box(p, on).absolute();
            match moves {
                0 => place(shape, 1.).into_any_element(),
                n => shape.with_animation(("box", n), ease(motion::BASE), place).into_any_element(),
            }
        });
        drop(slide);
        let track = self.clone();
        div()
            .relative()
            .flex()
            .child(div().absolute().top_0().left_0().size_full().children(moving))
            .on_children_prepainted(move |drawn, window, _| {
                let mut slide = track.0.borrow_mut();
                if slide.drawn != drawn {
                    slide.drawn = drawn;
                    window.request_animation_frame();
                }
            })
    }
}

/// Comes in from a few points away, the first time it is drawn.
pub fn arrive<E: Styled + IntoElement + 'static>(
    element: E,
    id: impl Into<ElementId>,
    (x, y): (f32, f32),
) -> AnimationElement<E> {
    element.with_animation(id, ease(motion::FAST), move |d, t| {
        d.relative().left(px(x * (1. - t))).top(px(y * (1. - t))).opacity(t)
    })
}

/// Stands where a text will be while it is read, as wide as that text is likely to be.
pub fn skeleton(
    p: Palette,
    id: impl Into<ElementId>,
    width: impl Clone + Into<Length>,
) -> AnimationElement<Div> {
    let breath = Animation::new(Duration::from_millis(motion::PULSE))
        .repeat_synced()
        .with_easing(pulsating_between(0.45, 1.));
    div().flex_none().w(width).h(px(10.)).rounded(px(5.)).bg(p.line).with_animation(
        id,
        breath,
        |d, t| d.opacity(t),
    )
}

/// A word that marks a line. Without a tone it stays quiet.
pub fn badge(p: Palette, text: impl Into<SharedString>, tone: Option<Tone>) -> Div {
    let (ground, ink) = match tone {
        Some(tone) => (p.tone(tone).opacity(0.12), p.tone(tone)),
        None => (p.soft, p.mid),
    };
    div()
        .flex_none()
        .px(px(7.))
        .rounded(px(radius::SM))
        .bg(ground)
        .text_color(ink)
        .text_size(px(text::XS))
        .line_height(px(18.))
        .when(tone.is_some(), |d| d.font_weight(FontWeight::SEMIBOLD))
        .child(text.into())
}

/// One of the cards the window is made of.
pub fn surface(p: Palette) -> Div {
    // The edge is a shadow, so it takes no room from what is inside.
    let edge = BoxShadow {
        color: p.line,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: false,
    };
    let mut shadows = vec![edge];
    shadows.extend(p.shadow(Lift::Card));
    div().bg(p.card).rounded(px(radius::XL)).shadow(shadows)
}

/// What floats over the window: a menu or a list to choose from.
pub fn overlay(p: Palette) -> Div {
    div()
        .p(px(6.))
        .rounded(px(radius::LG))
        .bg(p.card)
        .border_1()
        .border_color(p.line)
        .shadow(p.shadow(Lift::Overlay))
        .occlude()
}

/// Every tooltip looks the same, whether it says a word or explains a cell.
pub fn floating(tooltip: Tooltip, p: Palette) -> Tooltip {
    tooltip
        .bg(p.card)
        .text_color(p.ink)
        .border_color(p.line)
        .rounded(px(radius::SM))
        .shadow(p.shadow(Lift::Overlay))
}

/// A shortcut, as this system writes it.
pub fn keys(p: Palette, keys: &'static str) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded(px(radius::SM))
        .border_1()
        .border_color(p.line)
        .text_color(p.mid)
        .text_size(px(text::XS))
        .line_height(px(18.))
        .child(crate::keys::written(keys))
}

/// Says what is under the pointer and the keys that do the same. The keys alone when it says it.
pub fn tip_keys(
    p: Palette,
    said: impl Into<SharedString>,
    shortcut: &'static str,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let said = said.into();
    // Like `tip`, not with the colours of a theme still changing.
    let p = Palette::new(p.dark);
    move |window, cx| {
        let said = said.clone();
        let both = move |_: &mut Window, _: &mut App| {
            // Alone, the keys need no box of their own inside the one of the tooltip.
            match said.is_empty() {
                true => div().text_color(p.mid).child(crate::keys::written(shortcut)),
                false => div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(said.clone())
                    .child(keys(p, shortcut)),
            }
        };
        floating(Tooltip::element(both), p)
            .px(px(8.))
            .py(px(4.))
            .text_size(px(text::SM))
            .build(window, cx)
    }
}

/// Says in a few words what is under the pointer.
pub fn tip(
    p: Palette,
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    // Built after the pointer rests, so not with the colours of a theme still changing.
    let p = Palette::new(p.dark);
    move |window, cx| {
        floating(Tooltip::new(text.clone()), p)
            .px(px(8.))
            .py(px(4.))
            .text_size(px(text::SM))
            .build(window, cx)
    }
}

/// A quiet path pill that stays distinct on cards, hovered rows, and soft blocks.
pub fn file_chip(
    p: Palette,
    mono: SharedString,
    path: impl Into<SharedString>,
    more: usize,
) -> Div {
    // Keep "+N" outside the truncated path so a long path never hides the count.
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(5.))
        .max_w_full()
        .px(px(6.))
        .rounded(px(radius::SM))
        .bg(p.card)
        .border_1()
        .border_color(p.line)
        .text_color(p.mid)
        .text_size(px(text::XS))
        .line_height(px(18.))
        .child(div().max_w(px(220.)).min_w_0().truncate().font_family(mono).child(path.into()))
        .when(more > 0, |d| d.child(div().flex_none().child(format!("+{more}"))))
}

const TIP_FILES: usize = 10;

/// Lists shared file paths in a tooltip, one per line, capped with a quiet tail.
pub fn tip_files(
    p: Palette,
    lang: Lang,
    paths: &[impl AsRef<str>],
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let shown: Vec<SharedString> =
        paths.iter().take(TIP_FILES).map(|s| s.as_ref().to_string().into()).collect();
    let tail: Option<SharedString> =
        (paths.len() > TIP_FILES).then(|| lang.more(paths.len() - TIP_FILES).into());
    let mut parts: Vec<&str> = shown.iter().map(SharedString::as_ref).collect();
    if let Some(more) = &tail {
        parts.push(more.as_ref());
    }
    let label = SharedString::from(parts.join(", "));
    let p = Palette::new(p.dark);
    move |window, cx| {
        let shown = shown.clone();
        let tail = tail.clone();
        let label = label.clone();
        let mono = cx.theme().mono_font_family.clone();
        let body = move |_: &mut Window, _: &mut App| {
            div()
                .id("shared-files-tip")
                .role(Role::Tooltip)
                .aria_label(label.clone())
                .max_w(px(360.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(
                    shown
                        .iter()
                        .cloned()
                        .map(|path| div().truncate().font_family(mono.clone()).child(path)),
                )
                .when_some(tail.clone(), |d, more| d.child(div().text_color(p.mid).child(more)))
                .test_support()
        };
        floating(Tooltip::element(body), p)
            .px(px(8.))
            .py(px(6.))
            .text_size(px(text::SM))
            .build(window, cx)
    }
}
