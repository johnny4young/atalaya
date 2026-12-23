//! The real window, drawn off screen.
#![allow(dead_code)]
use atalaya::{Assets, Dashboard};
use gpui_kit::{
    test::{TestQueryExt, TestWindowExt},
    *,
};
use std::{path::PathBuf, sync::Arc, time::Duration};

pub struct Screen {
    pub cx: HeadlessAppContext,
    window: AnyWindowHandle,
    view: Entity<Dashboard>,
}

fn ready<T: 'static>(task: Task<T>) -> T {
    let mut task = std::pin::pin!(task);
    match task.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(output) => output,
        std::task::Poll::Pending => panic!("the window did not open"),
    }
}

impl Screen {
    pub fn open(width: f32, height: f32) -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/board.json");
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let snapshot = serde_json::from_slice(&bytes).unwrap();
        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(Assets),
            platform::current_headless_renderer,
        );
        cx.update(gpui_kit::init);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Default::default(),
                size: size(px(width), px(height)),
            })),
            focus: false,
            show: false,
            ..component::TitleBar::window_options()
        };
        let opening = cx.update(|cx| {
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Dashboard::new(snapshot, false, window, cx))
            })
        });
        cx.run_until_parked();
        let (window, view) = ready(opening).unwrap();
        let mut screen = Self { cx, window, view };
        screen.settle();
        screen
    }

    pub fn with<R>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.cx.update_window(self.window, |_, window, cx| f(window, cx)).unwrap()
    }

    pub fn after(&mut self, ms: u64) {
        self.cx.advance_clock(Duration::from_millis(ms));
        self.with(|window, cx| window.render_frame(cx));
    }

    /// Lets every animation end.
    pub fn settle(&mut self) {
        self.after(1);
        self.after(400);
    }

    pub fn click(&mut self, label: &str) {
        self.with(|window, cx| {
            let id = window.find_by_label(label).path().last().unwrap().clone();
            window.click(id, cx);
        });
        self.after(1);
    }

    pub fn top(&mut self, label: &str) -> f32 {
        self.with(|window, _| f32::from(window.find_by_label(label).bounds().origin.y))
    }

    pub fn is_on(&mut self, label: &str) -> bool {
        self.with(|window, _| window.find_by_label(label).selected() == Some(true))
    }

    pub fn shows(&mut self, label: &str) -> bool {
        self.with(|window, _| window.try_find_by_label(label).is_some())
    }

    pub fn simulate(&mut self, step: usize) {
        let view = self.view.clone();
        self.with(|window, cx| view.update(cx, |d, cx| d.simulate(step, window, cx)));
        self.after(1);
    }

    pub fn capture(&mut self, name: &str) {
        let Some(folder) = std::env::var_os("CAPTURES") else { return };
        let image = self.cx.capture_screenshot(self.window).expect("off-screen rendering");
        image.save(PathBuf::from(folder).join(format!("{name}.png"))).unwrap();
    }
}
