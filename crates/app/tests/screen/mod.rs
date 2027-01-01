//! The real window, drawn off screen.
#![allow(dead_code)]
use atalaya::{Assets, Dashboard, Library};
use atalaya_core::Lang;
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
    /// `BOARD` draws another board than the invented one.
    pub fn open(width: f32, height: f32) -> Self {
        let invented =
            || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/board.json");
        let path = std::env::var_os("BOARD").map_or_else(invented, PathBuf::from);
        let library = Library::beside(&path);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let snapshot = serde_json::from_slice(&bytes).unwrap();
        Self::draw(width, height, |window, cx| {
            Dashboard::new(snapshot, library, Lang::Es, false, window, cx)
        })
    }

    pub fn draw(
        width: f32,
        height: f32,
        make: impl FnOnce(&mut Window, &mut Context<Dashboard>) -> Dashboard + 'static,
    ) -> Self {
        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(Assets),
            platform::current_headless_renderer,
        );
        cx.update(gpui_kit::init);
        cx.update(|cx| atalaya::load_fonts(cx).expect("the packed fonts load"));
        cx.update(atalaya::menu::init);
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
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| make(window, cx)))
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

    /// The pixels of the window or of one element, where there is something to draw them.
    pub fn drawn(&mut self, of: Option<&str>) -> Option<Vec<u8>> {
        if cfg!(target_os = "windows") {
            return None;
        }
        let image = self.cx.capture_screenshot(self.window).expect("off-screen rendering");
        let Some(label) = of else { return Some(image.into_raw()) };
        let (part, window) = self
            .with(|window, _| (window.find_by_label(label).bounds(), window.viewport_size().width));
        let scale = image.width() as f32 / f32::from(window);
        let at = |v: Pixels| (f32::from(v) * scale) as u32;
        let (x, y) = (at(part.origin.x), at(part.origin.y));
        let (w, h) = (at(part.size.width), at(part.size.height));
        Some(image::imageops::crop_imm(&image, x, y, w, h).to_image().into_raw())
    }

    /// Presses a key and draws what it leaves, before anything in the background answers it.
    pub fn press_at_once(&mut self, key: &str) {
        self.with(|window, cx| window.press(key, cx));
        self.with(|window, cx| window.render_frame(cx));
    }

    /// Lets every animation end.
    pub fn settle(&mut self) {
        self.after(1);
        self.after(400);
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        let scale = self.with(|window, _| {
            window.resize(size(px(width), px(height)));
            window.scale_factor()
        });
        // The test window keeps the size to itself until something else about it is told.
        self.cx.simulate_window_scale_factor_change(self.window, scale);
        self.settle();
    }

    pub fn click(&mut self, label: &str) {
        self.press_on(label);
        self.after(1);
    }

    /// Clicks and draws what it leaves, before anything in the background answers it.
    pub fn click_at_once(&mut self, label: &str) {
        self.press_on(label);
        self.with(|window, cx| window.render_frame(cx));
    }

    fn press_on(&mut self, label: &str) {
        self.with(|window, cx| {
            let id = window.find_by_label(label).path().last().unwrap().clone();
            window.click(id, cx);
        });
    }

    /// Two clicks before anything they start can end.
    pub fn click_both(&mut self, first: &str, second: &str) {
        self.with(|window, cx| {
            for label in [first, second] {
                let id = window.find_by_label(label).path().last().unwrap().clone();
                window.click(id, cx);
            }
        });
        self.after(1);
    }

    /// Rests the pointer on an element until its explanation shows.
    pub fn point(&mut self, label: &str) {
        let position = self.with(|window, _| window.find_by_label(label).bounds().center());
        let to = MouseMoveEvent { position, ..Default::default() };
        self.with(|window, cx| window.dispatch_event(to.to_platform_input(), cx));
        self.after(1);
        self.after(600);
        self.settle();
    }

    /// Clicks a point, for text that has no label of its own.
    pub fn click_at(&mut self, x: f32, y: f32) {
        let position = point(px(x), px(y));
        let button = MouseButton::Left;
        let down = MouseDownEvent { position, button, click_count: 1, ..Default::default() };
        let up = MouseUpEvent { position, button, click_count: 1, ..Default::default() };
        self.with(|window, cx| {
            let still = MouseMoveEvent { position, ..Default::default() };
            window.dispatch_event(still.to_platform_input(), cx);
            window.dispatch_event(down.to_platform_input(), cx);
            window.dispatch_event(up.to_platform_input(), cx);
        });
        self.after(1);
    }

    /// Another window takes the front, or gives it back.
    pub fn front(&mut self, front: bool) {
        if front {
            self.with(|window, _| window.activate_window());
        } else {
            let options = WindowOptions { focus: false, show: false, ..Default::default() };
            let other = self.cx.update(|cx| cx.open_window(options, |_, cx| cx.new(|_| Empty)));
            self.cx.run_until_parked();
            let other = ready(other).unwrap();
            self.cx.update_window(other.into(), |_, window, _| window.activate_window()).unwrap();
        }
        self.cx.run_until_parked();
    }

    /// Drags an element up or down by its middle.
    pub fn drag(&mut self, label: &str, by: f32) {
        let position = self.pull(label, 0., by);
        self.release_at(position);
    }

    /// Drags an element horizontally by its middle.
    pub fn drag_x(&mut self, label: &str, by: f32) {
        let position = self.pull(label, by, 0.);
        self.release_at(position);
    }

    /// Drags an element horizontally and holds the mouse button down, returning the pointer.
    pub fn drag_hold_x(&mut self, label: &str, by: f32) -> Point<Pixels> {
        self.pull(label, by, 0.)
    }

    /// Moves the pointer to `position` with the left button still down.
    pub fn hold_at(&mut self, position: Point<Pixels>) {
        let pressed_button = Some(MouseButton::Left);
        let to = MouseMoveEvent { position, pressed_button, ..Default::default() };
        self.with(|window, cx| window.dispatch_event(to.to_platform_input(), cx));
        self.after(1);
    }

    /// Releases the left mouse button at `position`.
    pub fn release_at(&mut self, position: Point<Pixels>) {
        let up = MouseUpEvent {
            position,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        };
        self.with(|window, cx| window.dispatch_event(up.to_platform_input(), cx));
        self.after(1);
    }

    /// Drags an element and releases it where the window does not notice.
    pub fn drag_out(&mut self, label: &str, by: f32) {
        let position = self.pull(label, 0., by);
        let back = MouseMoveEvent { position, ..Default::default() };
        self.with(|window, cx| window.dispatch_event(back.to_platform_input(), cx));
        self.after(1);
    }

    /// Drags an element horizontally and releases it where the window does not notice.
    pub fn drag_out_x(&mut self, label: &str, by: f32) {
        let position = self.pull(label, by, 0.);
        let back = MouseMoveEvent { position, ..Default::default() };
        self.with(|window, cx| window.dispatch_event(back.to_platform_input(), cx));
        self.after(1);
    }

    fn pull(&mut self, label: &str, dx: f32, dy: f32) -> Point<Pixels> {
        let start = self.with(|window, _| window.find_by_label(label).bounds().center());
        let button = MouseButton::Left;
        let down = MouseDownEvent { position: start, button, click_count: 1, ..Default::default() };
        self.with(|window, cx| window.dispatch_event(down.to_platform_input(), cx));
        self.after(1);
        for part in 1..=4 {
            let position = start + point(px(dx * part as f32 / 4.), px(dy * part as f32 / 4.));
            self.hold_at(position);
        }
        start + point(px(dx), px(dy))
    }

    pub fn double_click(&mut self, label: &str) {
        let position = self.with(|window, _| window.find_by_label(label).bounds().center());
        let button = MouseButton::Left;
        for click_count in 1..=2 {
            let down = MouseDownEvent { position, button, click_count, ..Default::default() };
            let up = MouseUpEvent { position, button, click_count, ..Default::default() };
            self.with(|window, cx| window.dispatch_event(down.to_platform_input(), cx));
            self.after(1);
            self.with(|window, cx| window.dispatch_event(up.to_platform_input(), cx));
            self.after(1);
        }
    }

    pub fn write(&mut self, text: &str) {
        for letter in text.chars() {
            self.press(&letter.to_string());
        }
    }

    pub fn press(&mut self, key: &str) {
        self.with(|window, cx| window.press(key, cx));
        self.after(1);
    }

    /// Waits for what is read and decoded in the background, then for the animations.
    pub fn load(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.after(1);
        }
        self.settle();
    }

    /// The test platform keeps its own clipboard, not the real one.
    pub fn copied(&mut self) -> String {
        let item = self.with(|_, cx| cx.read_from_clipboard());
        item.and_then(|i| i.text()).unwrap_or_default()
    }

    pub fn top(&mut self, label: &str) -> f32 {
        self.with(|window, _| f32::from(window.find_by_label(label).bounds().origin.y))
    }

    pub fn left(&mut self, label: &str) -> f32 {
        self.with(|window, _| f32::from(window.find_by_label(label).bounds().origin.x))
    }

    pub fn center_x(&mut self, label: &str) -> f32 {
        self.with(|window, _| f32::from(window.find_by_label(label).bounds().center().x))
    }

    pub fn is_on(&mut self, label: &str) -> bool {
        self.with(|window, _| window.find_by_label(label).selected() == Some(true))
    }

    pub fn shows(&mut self, label: &str) -> bool {
        self.with(|window, _| window.try_find_by_label(label).is_some())
    }

    /// The card over a column title, which is named after it.
    pub fn explains(&mut self, title: &str) -> bool {
        self.with(|window, _| {
            window.find_all_by_role(Role::Tooltip).iter().any(|e| e.label() == Some(title))
        })
    }

    /// Whether the card named `title` holds `note` as text a screen reader can read.
    pub fn explains_with(&mut self, title: &str, note: &str) -> bool {
        self.with(|window, _| {
            // Windows and Linux read the text of a label from its value alone.
            let said = window.find_all_by_role(Role::Label);
            window.find_all_by_role(Role::Tooltip).iter().any(|tip| {
                tip.label() == Some(title)
                    && said
                        .iter()
                        .any(|s| s.value() == Some(note) && s.path().starts_with(tip.path()))
            })
        })
    }

    /// The menus of macOS, each item with the keys that run it.
    pub fn menus(&mut self) -> Vec<(String, Vec<String>)> {
        let (menus, keymap, os) = self.cx.update(|cx| {
            (cx.get_menus().unwrap_or_default(), cx.key_bindings(), cx.platform_info().os)
        });
        let keymap = keymap.borrow();
        let named = |item| match item {
            OwnedMenuItem::Action { name, action, .. } => {
                let bound = keymap.bindings_for_action(action.as_ref()).next();
                let keys = bound.map(|b| format!(" {}", b.keystrokes()[0].unparse(os)));
                Some(name + &keys.unwrap_or_default())
            }
            _ => None,
        };
        let names = |menu: OwnedMenu| {
            (menu.name.to_string(), menu.items.into_iter().filter_map(named).collect())
        };
        menus.into_iter().map(names).collect()
    }

    /// Presses a key that leaves no window behind.
    pub fn closes_with(mut self, key: &str) -> bool {
        self.with(|window, cx| {
            window.activate_window();
            window.press(key, cx);
        });
        self.cx.run_until_parked();
        self.cx.update(|cx| cx.windows().is_empty())
    }

    pub fn simulate(&mut self, step: usize) {
        let view = self.view.clone();
        self.with(|window, cx| view.update(cx, |d, cx| d.simulate(step, window, cx)));
        self.after(1);
    }

    pub fn capture(&mut self, name: &str) {
        let Some(folder) = std::env::var_os("CAPTURES").filter(|f| !f.is_empty()) else { return };
        let image = self.cx.capture_screenshot(self.window).expect("off-screen rendering");
        std::fs::create_dir_all(&folder).unwrap();
        image.save(PathBuf::from(folder).join(format!("{name}.png"))).unwrap();
    }
}
