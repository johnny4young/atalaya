//! The parts every screen is built from, each with all its states.
use crate::{
    icons::Icon,
    palette::{Palette, Tone},
    theme::{Lift, control, icon, radius, text},
};
use gpui_kit::{component::tooltip::Tooltip, prelude::*, *};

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
            // Over the background it is a card of its own.
            .when(on == On::Ground, |d| d.shadow(p.shadow(Lift::Card)))
            .focus_visible(move |d| d.shadow(ring))
    }

    fn off(self) -> Self {
        self.rounded(px(radius::SM)).opacity(0.38)
    }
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
) -> Stateful<Div> {
    let label = label.into();
    let base = frame(id, label.clone()).child(icon.draw(icon::MD, p.ink)).tooltip(tip(p, label));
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
pub fn segment(
    p: Palette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    chosen: bool,
    on: On,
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
    if chosen { base.chosen(p, on) } else { base.text_color(p.mid).pressable(p, on) }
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

/// Says in a few words what is under the pointer.
pub fn tip(
    p: Palette,
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| {
        floating(Tooltip::new(text.clone()), p)
            .px(px(8.))
            .py(px(4.))
            .text_size(px(text::SM))
            .build(window, cx)
    }
}
