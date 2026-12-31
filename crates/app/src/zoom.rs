use crate::{
    dashboard::Dashboard,
    icons::Icon,
    library::{DECODING, Picture, Pictures, decode},
    theme::{ease, icon, motion, radius},
};
use async_lock::Semaphore;
use gpui_kit::{base::TestSupportExt as _, prelude::*, *};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const BAR: f32 = 56.;
const EDGE: f32 = 24.;

/// Where a picture sits on the stage and how large it is drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Lens {
    stage: (f32, f32),
    size: (f32, f32),
    scale: f32,
    at: (f32, f32),
}

impl Lens {
    pub fn fit(stage: (f32, f32), size: (f32, f32)) -> Self {
        let mut lens = Self { stage, size, scale: 1., at: (0., 0.) };
        lens.scale = lens.least();
        lens.settle();
        lens
    }

    /// Whole picture in view, never larger than it is.
    fn least(&self) -> f32 {
        (self.stage.0 / self.size.0).min(self.stage.1 / self.size.1).min(1.)
    }

    pub fn is_fit(&self) -> bool {
        self.scale <= self.least() + 0.001
    }

    /// Scales while the point under `at` stays where it is.
    pub fn zoom(&mut self, factor: f32, at: (f32, f32)) {
        let least = self.least();
        let scale = (self.scale * factor).clamp(least, (least * 4.).max(4.));
        let grown = scale / self.scale;
        self.at.0 = at.0 - (at.0 - self.at.0) * grown;
        self.at.1 = at.1 - (at.1 - self.at.1) * grown;
        self.scale = scale;
        self.settle();
    }

    pub fn pan(&mut self, by: (f32, f32)) {
        self.at.0 += by.0;
        self.at.1 += by.1;
        self.settle();
    }

    /// Centers what fits and keeps the rest from leaving a gap.
    fn settle(&mut self) {
        let one = |at: f32, room: f32, length: f32| {
            if length <= room { (room - length) / 2. } else { at.clamp(room - length, 0.) }
        };
        self.at.0 = one(self.at.0, self.stage.0, self.size.0 * self.scale);
        self.at.1 = one(self.at.1, self.stage.1, self.size.1 * self.scale);
    }

    fn center(&self) -> (f32, f32) {
        (self.stage.0 / 2., self.stage.1 / 2.)
    }

    fn mix(self, to: Lens, t: f32) -> Lens {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Lens {
            scale: mix(self.scale, to.scale),
            at: (mix(self.at.0, to.at.0), mix(self.at.1, to.at.1)),
            ..to
        }
    }
}

struct CancelOnDrop {
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

async fn decode_if_live<T>(
    gate: &Semaphore,
    cancel: &AtomicBool,
    run: impl FnOnce() -> T,
) -> Option<T> {
    if cancel.load(Ordering::Acquire) {
        return None;
    }
    let _turn = gate.acquire().await;
    if cancel.load(Ordering::Acquire) {
        return None;
    }
    Some(run())
}

pub(crate) struct Zoom {
    /// Pictures of the text, by address, in reading order.
    urls: Vec<String>,
    index: usize,
    size: (f32, f32),
    /// The picture at full size, once it is decoded.
    full: Option<Arc<RenderImage>>,
    lens: Option<Lens>,
    from: Option<Lens>,
    step: u64,
    drag: Option<(Point<Pixels>, bool)>,
    _load: CancelOnDrop,
}

fn stage(window: &Window) -> (f32, f32) {
    let size = window.viewport_size();
    (f32::from(size.width) - 2. * EDGE, f32::from(size.height) - BAR - EDGE)
}

fn on_stage(at: Point<Pixels>) -> (f32, f32) {
    (f32::from(at.x) - EDGE, f32::from(at.y) - BAR)
}

impl Dashboard {
    pub(crate) fn open_picture(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.reading.as_ref().and_then(|r| r.page.as_ref()) else { return };
        let ready = |u: &&String| matches!(page.pictures.get(u), Picture::Ready { .. });
        let urls: Vec<String> = page.shots.iter().filter(ready).cloned().collect();
        let Some(index) = urls.iter().position(|u| u == url) else { return };
        self.show_picture(urls, index, window, cx);
    }

    fn show_picture(
        &mut self,
        urls: Vec<String>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_picture(window, cx);
        let Some(page) = self.reading.as_ref().and_then(|r| r.page.as_ref()) else { return };
        let Picture::Ready { size, .. } = page.pictures.get(&urls[index]) else { return };
        let Some(file) = page.detail.images.get(&urls[index]).cloned() else { return };
        let library = self.library.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let load = {
            let cancel = cancel.clone();
            cx.background_spawn(async move {
                decode_if_live(&DECODING, &cancel, || decode(&library, &file, true)).await
            })
        };
        let load = {
            let cancel = cancel.clone();
            cx.spawn(async move |this, cx| {
                let Some(Ok(Picture::Ready { image, .. })) = load.await else { return };
                this.update(cx, |this, cx| {
                    if cancel.load(Ordering::Acquire) {
                        return;
                    }
                    if let Some(zoom) = &mut this.zoom {
                        zoom.full = Some(image);
                        cx.notify();
                    }
                })
                .ok();
            })
        };
        self.zoom = Some(Zoom {
            urls,
            index,
            size: (size.0 as f32, size.1 as f32),
            full: None,
            lens: None,
            from: None,
            step: 0,
            drag: None,
            _load: CancelOnDrop { cancel, _task: load },
        });
        cx.notify();
    }

    pub(crate) fn close_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(image) = self.zoom.take().and_then(|z| z.full) {
            cx.drop_image(image, Some(window));
        }
        cx.notify();
    }

    fn next_picture(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(zoom) = &self.zoom else { return };
        let total = zoom.urls.len() as isize;
        let index = (zoom.index as isize + by).rem_euclid(total) as usize;
        if index != zoom.index {
            self.show_picture(zoom.urls.clone(), index, window, cx);
        }
    }

    /// Changes the lens; `soft` when it answers a click instead of following a gesture.
    fn aim(&mut self, soft: bool, cx: &mut Context<Self>, change: impl FnOnce(&mut Lens)) {
        let Some(zoom) = &mut self.zoom else { return };
        let Some(mut lens) = zoom.lens else { return };
        change(&mut lens);
        zoom.from = zoom.lens.filter(|_| soft);
        zoom.step += u64::from(soft);
        zoom.lens = Some(lens);
        cx.notify();
    }

    pub(crate) fn picture_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            "escape" => self.close_picture(window, cx),
            "right" => self.next_picture(1, window, cx),
            "left" => self.next_picture(-1, window, cx),
            "+" | "=" => self.aim(true, cx, |l| l.zoom(1.5, l.center())),
            "-" => self.aim(true, cx, |l| l.zoom(1. / 1.5, l.center())),
            "0" => self.aim(true, cx, |l| *l = Lens::fit(l.stage, l.size)),
            _ => {}
        }
    }

    pub(crate) fn picture(
        &mut self,
        pictures: Pictures,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.clock.lang;
        let zoom = self.zoom.as_mut()?;
        let stage = stage(window);
        // The window may have changed size since the last frame.
        let lens = match zoom.lens {
            Some(lens) if lens.stage == stage => lens,
            _ => Lens::fit(stage, zoom.size),
        };
        zoom.lens = Some(lens);
        let source = match &zoom.full {
            Some(image) => ImageSource::Render(image.clone()),
            None => pictures.source(&zoom.urls[zoom.index]),
        };
        let place = |image: Img, l: Lens| {
            let shape = image.left(px(l.at.0)).top(px(l.at.1));
            shape.w(px(l.size.0 * l.scale)).h(px(l.size.1 * l.scale))
        };
        let image = img(source).absolute().object_fit(ObjectFit::Fill);
        let image = match zoom.from {
            Some(from) => image
                .with_animation(("lens", zoom.step), ease(motion::BASE), move |i, t| {
                    place(i, from.mix(lens, t))
                })
                .into_any_element(),
            None => place(image, lens).into_any_element(),
        };
        let cursor = match (lens.is_fit(), zoom.drag) {
            (true, _) => CursorStyle::PointingHand,
            (false, Some(_)) => CursorStyle::ClosedHand,
            (false, None) => CursorStyle::OpenHand,
        };
        let white = rgb(0xffffff);
        let button = |id: &'static str, label: String, icon: Icon| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .justify_center()
                .size(px(36.))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(|d| d.bg(rgba(0xffffff22)))
                .active(|d| d.bg(rgba(0xffffff38)))
                .child(icon.draw(icon::LG, white.into()))
        };
        let several = zoom.urls.len() > 1;
        let count = several.then(|| lang.of(zoom.index + 1, zoom.urls.len()));
        let bar = div()
            .absolute()
            .top_0()
            .right(px(EDGE - 8.))
            .h(px(BAR))
            .flex()
            .items_center()
            .gap(px(4.))
            .children(count.map(|c| div().mr(px(12.)).child(c)))
            .when(several, |d| {
                d.child(
                    button("before", lang.previous().into(), Icon::Back)
                        .on_click(cx.listener(|this, _, w, cx| this.next_picture(-1, w, cx)))
                        .test_support(),
                )
                .child(
                    button("after", lang.next().into(), Icon::Closed)
                        .on_click(cx.listener(|this, _, w, cx| this.next_picture(1, w, cx)))
                        .test_support(),
                )
            })
            .child(
                button("smaller", lang.zoom_out().into(), Icon::Minus)
                    .on_click(cx.listener(|this, _, w, cx| this.picture_key("-", w, cx)))
                    .test_support(),
            )
            .child(
                div()
                    .id("fit")
                    .role(Role::Button)
                    .aria_label(format!("{}: {:.0} %", lang.fit(), lens.scale * 100.))
                    .w(px(60.))
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(radius::SM))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgba(0xffffff22)))
                    .active(|d| d.bg(rgba(0xffffff38)))
                    .child(format!("{:.0} %", lens.scale * 100.))
                    .on_click(cx.listener(|this, _, w, cx| this.picture_key("0", w, cx)))
                    .test_support(),
            )
            .child(
                button("larger", lang.zoom_in().into(), Icon::Plus)
                    .on_click(cx.listener(|this, _, w, cx| this.picture_key("+", w, cx)))
                    .test_support(),
            )
            .child(
                button("close-picture", lang.close().into(), Icon::Cross)
                    .on_click(cx.listener(|this, _, w, cx| this.close_picture(w, cx)))
                    .test_support(),
            );
        let view = div()
            .id("stage")
            .role(Role::Image)
            .aria_label(lang.picture(zoom.index + 1))
            .absolute()
            .top(px(BAR))
            .left(px(EDGE))
            .w(px(stage.0))
            .h(px(stage.1))
            .overflow_hidden()
            .cursor(cursor)
            .child(image)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| {
                    if let Some(zoom) = &mut this.zoom {
                        zoom.drag = Some((e.position, false));
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let Some((last, moved)) = this.zoom.as_ref().and_then(|z| z.drag) else { return };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.zoom.as_mut().unwrap().drag = None;
                    return;
                }
                let by = e.position - last;
                // A few pixels of tremor are still a click.
                if !moved && f32::from(by.x).hypot(f32::from(by.y)) < 4. {
                    return;
                }
                this.zoom.as_mut().unwrap().drag = Some((e.position, true));
                this.aim(false, cx, |l| l.pan((by.x.into(), by.y.into())));
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _, cx| {
                    let drag = this.zoom.as_mut().and_then(|z| z.drag.take());
                    if drag.is_some_and(|d| !d.1) {
                        let at = on_stage(e.position);
                        this.aim(true, cx, |l| match l.is_fit() {
                            true => l.zoom((1. / l.scale).max(2.), at),
                            false => *l = Lens::fit(l.stage, l.size),
                        });
                    }
                }),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let by = e.delta.pixel_delta(px(20.));
                let at = on_stage(e.position);
                let zooms = e.modifiers.platform || e.modifiers.control;
                this.aim(false, cx, |l| match zooms || l.is_fit() {
                    true => l.zoom((f32::from(by.y) * 0.005).exp(), at),
                    false => l.pan((by.x.into(), by.y.into())),
                });
            }))
            .on_pinch(cx.listener(|this, e: &PinchEvent, _, cx| {
                let at = on_stage(e.position);
                this.aim(false, cx, |l| l.zoom(1. + e.delta, at));
            }))
            .test_support();
        Some(
            deferred(
                div()
                    .id("picture")
                    .role(Role::Dialog)
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(rgb(0x101214))
                    .text_color(white)
                    .child(view)
                    .child(bar),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{CancelOnDrop, Lens, decode_if_live};
    use async_lock::Semaphore;
    use gpui_kit::Task;
    use std::{
        future::Future,
        pin::pin,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        task::{Context, Poll, Waker},
    };

    #[test]
    fn a_large_picture_starts_whole_and_centered() {
        let lens = Lens::fit((1000., 500.), (2000., 500.));
        assert_eq!((lens.scale, lens.at), (0.5, (0., 125.)));
        assert_eq!(Lens::fit((1000., 500.), (100., 100.)).scale, 1.);
    }

    #[test]
    fn the_point_under_the_pointer_stays_put() {
        let mut lens = Lens::fit((1000., 500.), (2000., 1000.));
        let under = |l: &Lens| ((300. - l.at.0) / l.scale, (200. - l.at.1) / l.scale);
        let before = under(&lens);
        lens.zoom(3., (300., 200.));
        let after = under(&lens);
        assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01);
    }

    #[test]
    fn panning_never_leaves_a_gap() {
        let mut lens = Lens::fit((1000., 500.), (2000., 1000.));
        lens.zoom(2., (0., 0.));
        lens.pan((900., -9000.));
        assert_eq!(lens.at, (0., -500.));
    }

    #[test]
    fn decode_if_live_skips_work_when_cancelled_before_acquire() {
        let gate = Semaphore::new(1);
        let cancel = AtomicBool::new(true);
        let ran = AtomicBool::new(false);
        let mut future = pin!(decode_if_live(&gate, &cancel, || {
            ran.store(true, Ordering::SeqCst);
            7
        }));
        let mut cx = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(None));
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[test]
    fn decode_if_live_skips_work_when_cancelled_while_waiting() {
        let gate = Semaphore::new(1);
        let held = gate.try_acquire().unwrap();
        let cancel = AtomicBool::new(false);
        let ran = AtomicBool::new(false);
        let mut future = pin!(decode_if_live(&gate, &cancel, || {
            ran.store(true, Ordering::SeqCst);
            7
        }));
        let mut cx = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut cx), Poll::Pending);
        cancel.store(true, Ordering::Release);
        drop(held);
        assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(None));
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[test]
    fn decode_if_live_runs_when_live() {
        let gate = Semaphore::new(1);
        let cancel = AtomicBool::new(false);
        let mut future = pin!(decode_if_live(&gate, &cancel, || 42));
        let mut cx = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(Some(42)));
    }

    #[test]
    fn cancel_on_drop_sets_flag() {
        let cancel = Arc::new(AtomicBool::new(false));
        let guard = CancelOnDrop { cancel: cancel.clone(), _task: Task::ready(()) };
        assert!(!cancel.load(Ordering::Acquire));
        drop(guard);
        assert!(cancel.load(Ordering::Acquire));
    }
}
