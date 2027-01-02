//! Notes in the log when the window stops answering, or answers and does not draw.
use atalaya_github::Home;
use gpui_kit::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

const BEAT: Duration = Duration::from_secs(2);
const LONG: Duration = Duration::from_secs(4);

/// The last click still waiting for its frame.
#[derive(Clone, Default)]
pub(crate) struct Waiting(Arc<AtomicU64>);

fn since(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64 + 1
}

impl Waiting {
    pub(crate) fn clicked(&self, start: Instant, window: &Window) {
        self.0.store(since(start), Relaxed);
        let waiting = self.0.clone();
        window.on_next_frame(move |_, _| waiting.store(0, Relaxed));
    }
}

/// Beats on the window's thread and listens from another one, which wakes the window up if a
/// click got no frame.
pub(crate) fn watch(home: Home, waiting: Waiting, start: Instant, window: &Window, cx: &mut App) {
    let _ = watch_with(home, waiting, start, BEAT, window, cx);
}

fn watch_with(
    home: Home,
    waiting: Waiting,
    start: Instant,
    beat_every: Duration,
    window: &Window,
    cx: &mut App,
) -> (std::sync::Weak<AtomicU64>, std::thread::JoinHandle<()>) {
    let log = home.clone();
    let beat = Arc::new(AtomicU64::new(since(start)));
    let weak = Arc::downgrade(&beat);
    let heard = Arc::downgrade(&beat);
    window
        .spawn(cx, async move |cx| {
            loop {
                cx.background_executor().timer(beat_every).await;
                if cx.update(|_, _| ()).is_err() {
                    return;
                }
                beat.store(since(start), Relaxed);
                let late = waiting.0.load(Relaxed);
                if late > 0 && since(start).saturating_sub(late) > LONG.as_millis() as u64 {
                    waiting.0.store(0, Relaxed);
                    log.log(&format!("{} a click got no frame", crate::online::now()));
                    if cx.update(|window, _| window.refresh()).is_err() {
                        return;
                    }
                }
            }
        })
        .detach();
    let thread = std::thread::spawn(move || {
        let mut noted = 0;
        loop {
            let before = Instant::now();
            std::thread::sleep(beat_every);
            let Some(heard) = heard.upgrade() else { break };
            // The whole computer slept or was starved, not only the window.
            if before.elapsed() > beat_every * 2 {
                continue;
            }
            let last = heard.load(Relaxed);
            let silent = since(start).saturating_sub(last);
            if silent > (beat_every + LONG).as_millis() as u64 && last != noted {
                noted = last;
                let now = crate::online::now();
                home.log(&format!("{now} the window did not answer for {} s", silent / 1000));
            }
        }
    });
    (weak, thread)
}

#[cfg(test)]
mod tests {
    use super::{Waiting, watch_with};
    use atalaya_github::Home;
    use gpui_kit::{AppContext as _, Empty, TestAppContext, WindowOptions};
    use std::time::{Duration, Instant};

    #[gpui_kit::test]
    async fn closing_window_releases_beat_and_stops_watchdog(cx: &mut TestAppContext) {
        let folder =
            std::env::temp_dir().join(format!("atalaya-stall-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let home = Home { folder: folder.clone() };
        let beat_every = Duration::from_millis(20);
        let watched = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot = watched.clone();
        let opening = cx.update(|cx| {
            cx.open_window(WindowOptions::default(), move |window, cx| {
                *slot.borrow_mut() = Some(watch_with(
                    home.clone(),
                    Waiting::default(),
                    Instant::now(),
                    beat_every,
                    window,
                    cx,
                ));
                cx.new(|_| Empty)
            })
        });
        cx.run_until_parked();
        let handle = opening.await.unwrap();
        let (weak, thread) = watched.borrow_mut().take().unwrap();
        assert!(weak.upgrade().is_some());
        handle.update(cx, |_, window, _| window.remove_window()).unwrap();
        cx.run_until_parked();
        cx.background_executor.advance_clock(beat_every * 2);
        cx.run_until_parked();
        assert!(
            weak.upgrade().is_none(),
            "closing the window must drop the beat handle so the watchdog exits"
        );
        let start = Instant::now();
        while !thread.is_finished() && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(thread.is_finished(), "watchdog thread must exit after window closes");
        thread.join().unwrap();
        let _ = std::fs::remove_dir_all(&folder);
    }
}
