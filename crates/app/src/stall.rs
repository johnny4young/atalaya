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
    let log = home.clone();
    let beat = Arc::new(AtomicU64::new(since(start)));
    let heard = Arc::downgrade(&beat);
    window
        .spawn(cx, async move |cx| {
            loop {
                cx.background_executor().timer(BEAT).await;
                beat.store(since(start), Relaxed);
                let late = waiting.0.load(Relaxed);
                if late > 0 && since(start) - late > LONG.as_millis() as u64 {
                    waiting.0.store(0, Relaxed);
                    log.log(&format!("{} a click got no frame", crate::online::now()));
                    if cx.update(|window, _| window.refresh()).is_err() {
                        return;
                    }
                }
            }
        })
        .detach();
    std::thread::spawn(move || {
        let mut noted = 0;
        loop {
            let before = Instant::now();
            std::thread::sleep(BEAT);
            let Some(heard) = heard.upgrade() else { return };
            // The whole computer slept or was starved, not only the window.
            if before.elapsed() > BEAT * 2 {
                continue;
            }
            let last = heard.load(Relaxed);
            let silent = since(start) - last;
            if silent > (BEAT + LONG).as_millis() as u64 && last != noted {
                noted = last;
                let now = crate::online::now();
                home.log(&format!("{now} the window did not answer for {} s", silent / 1000));
            }
        }
    });
}
