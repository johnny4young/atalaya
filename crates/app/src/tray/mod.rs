//! System tray / menu bar badge controller and platform backends.
pub mod icon;

#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use crate::{
    dashboard::Dashboard,
    notify::Router,
    online::{LiveSession, now},
};
use anyhow::Result;
use atalaya_core::{Lang, TrayRepo, TraySummary};
use futures::{
    StreamExt,
    channel::mpsc::{self, UnboundedSender},
};
use gpui_kit::{
    AnyWindowHandle, App, Entity, Global, QuitMode, Subscription, Task, WeakEntity, WindowId,
};
use std::{
    rc::Rc,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

/// Grace period on Linux before declaring a lost tray host offline (allows shell restarts).
pub const OFFLINE_GRACE: Duration = Duration::from_secs(5);

/// Strips embedded NULs and flattens line breaks so native tray toolkits and D-Bus stay valid.
fn sanitize_tray_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\0' => {}
            '\r' | '\n' => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.trim().to_string()
}

/// Non-blocking single-slot latest-value mailbox so UI-thread tray updates never block on IPC.
#[cfg_attr(not(any(all(unix, not(target_os = "macos")), test)), allow(dead_code))]
pub(super) struct LatestMailbox<T> {
    state: Mutex<MailboxState<T>>,
    ready: Condvar,
}

#[cfg_attr(not(any(all(unix, not(target_os = "macos")), test)), allow(dead_code))]
struct MailboxState<T> {
    latest: Option<T>,
    closed: bool,
}

#[cfg_attr(not(any(all(unix, not(target_os = "macos")), test)), allow(dead_code))]
impl<T> LatestMailbox<T> {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(MailboxState { latest: None, closed: false }),
            ready: Condvar::new(),
        })
    }

    pub(super) fn send(&self, item: T) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.closed {
            state.latest = Some(item);
            self.ready.notify_one();
        }
    }

    pub(super) fn recv(&self) -> Option<T> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if state.closed {
                return None;
            }
            if let Some(item) = state.latest.take() {
                return Some(item);
            }
            state = self.ready.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub(super) fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        state.latest = None;
        self.ready.notify_all();
    }

    pub(super) fn is_closed(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).closed
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TrayCommand {
    OpenApp,
    OpenRepo { owner: String, repo: String },
    Refresh,
    Quit,
    Unavailable,
    Available,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TrayFreshness {
    Unknown,
    Fresh,
    Stale { fault: Option<String> },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TrayView {
    pub summary: TraySummary,
    pub freshness: TrayFreshness,
    /// Repo-level fault (reach == 0, e.g. SSO/Gone/Other) shown in tooltip without marking tray stale.
    pub repo_fault: Option<String>,
    pub lang: Lang,
    pub configured: bool,
}

impl TrayView {
    pub fn header_text(&self) -> String {
        let raw = match &self.freshness {
            TrayFreshness::Stale { fault, .. } => {
                let clean = fault.as_deref().map(sanitize_tray_text).filter(|s| !s.is_empty());
                if self.summary.bad > 0 || self.summary.attention > 0 {
                    match clean {
                        Some(why) => format!("{} ({why})", self.summary.summary_text),
                        None => self.summary.summary_text.clone(),
                    }
                } else {
                    clean.unwrap_or_else(|| self.lang.trouble().to_string())
                }
            }
            TrayFreshness::Unknown => {
                if !self.configured {
                    self.lang.tray_not_configured().to_string()
                } else {
                    self.lang.tray_loading().to_string()
                }
            }
            TrayFreshness::Fresh => {
                if !self.configured {
                    self.lang.tray_not_configured().to_string()
                } else {
                    self.summary.summary_text.clone()
                }
            }
        };
        sanitize_tray_text(&raw)
    }

    pub fn tooltip_text(&self) -> String {
        let base = format!("Atalaya — {}", self.header_text());
        match self.repo_fault.as_deref().map(sanitize_tray_text).filter(|s| !s.is_empty()) {
            Some(note) => format!("{base} ({note})"),
            None => base,
        }
    }

    pub fn repo_label(repo: &TrayRepo) -> String {
        sanitize_tray_text(&format!("{}/{} — {}", repo.owner, repo.repo, repo.detail))
    }

    pub fn overflow_label(&self) -> Option<String> {
        (self.summary.overflow > 0).then(|| self.lang.more(self.summary.overflow))
    }

    pub fn open_label(&self) -> &'static str {
        self.lang.open_app()
    }

    pub fn refresh_label(&self) -> &'static str {
        self.lang.refresh_now()
    }

    pub fn quit_label(&self) -> &'static str {
        self.lang.quit()
    }

    pub fn badge_text(&self) -> Option<&str> {
        if matches!(self.freshness, TrayFreshness::Unknown) || !self.configured {
            None
        } else {
            self.summary.badge.as_deref()
        }
    }
}

pub trait TrayBackend {
    fn update(&mut self, view: &TrayView);
    fn shutdown(&mut self);
}

pub type BackendFactory =
    Rc<dyn Fn(TrayView, UnboundedSender<TrayCommand>) -> Result<Box<dyn TrayBackend>>>;
pub type OpenWindowFn = Rc<dyn Fn(&mut App)>;
pub type QuitFn = Rc<dyn Fn(&mut App)>;

/// Single source of truth for GPUI's `QuitMode` based on whether a live tray keeps the app reachable.
pub fn quit_mode(tray_alive: bool) -> QuitMode {
    if tray_alive { QuitMode::Explicit } else { QuitMode::LastWindowClosed }
}

/// Applies a Windows `Shell_NotifyIconW` update step: tries `NIM_MODIFY` first and falls back to
/// `NIM_ADD` so a transient modify failure never wedges updates into repeating `NIM_ADD`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(super) fn update_shell_icon(
    mut modify: impl FnMut() -> bool,
    mut add: impl FnMut() -> bool,
) -> bool {
    modify() || add()
}

/// Platform-appropriate label shared by the macOS View menu and Command Palette.
pub(crate) fn toggle_label(lang: Lang) -> &'static str {
    if cfg!(target_os = "macos") { lang.menu_bar() } else { lang.system_tray() }
}

pub fn native_backend_factory() -> BackendFactory {
    Rc::new(|view, tx| {
        #[cfg(target_os = "macos")]
        {
            Ok(Box::new(macos::MacosTray::start(view, tx)?))
        }
        #[cfg(windows)]
        {
            Ok(Box::new(windows::WindowsTray::start(view, tx)?))
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            Ok(Box::new(linux::LinuxTray::start(view, tx)?))
        }
        #[cfg(not(any(target_os = "macos", windows, all(unix, not(target_os = "macos")))))]
        {
            let _ = (view, tx);
            anyhow::bail!("system tray is not supported on this platform")
        }
    })
}

#[derive(Clone, Debug)]
enum PendingOpen {
    App,
    Repo { owner: String, repo: String },
    Notice(String),
}

struct TrayController {
    session: Entity<LiveSession>,
    router: Router,
    enabled: bool,
    host_online: bool,
    quitting: bool,
    backend: Option<Box<dyn TrayBackend>>,
    backend_factory: BackendFactory,
    open_window_fn: OpenWindowFn,
    quit_fn: QuitFn,
    window: Option<(AnyWindowHandle, WeakEntity<Dashboard>)>,
    opening: bool,
    pending: Option<PendingOpen>,
    launch_error: bool,
    offline_timer: Task<()>,
    offline_grace: Duration,
    view: TrayView,
    backend_gen: u64,
    cmd_task: Task<()>,
    _session_sub: Subscription,
    _window_closed_sub: Subscription,
    _app_quit_sub: Subscription,
}

impl Global for TrayController {}

impl TrayController {
    fn tray_alive(&self) -> bool {
        self.enabled && self.backend.is_some() && self.host_online && !self.quitting
    }
}

/// Installs the live-mode tray controller with the native OS backend.
pub fn install(
    session: Entity<LiveSession>,
    router: Router,
    open_window_fn: OpenWindowFn,
    cx: &mut App,
) {
    install_with(
        session,
        router,
        native_backend_factory(),
        open_window_fn,
        Rc::new(|cx| cx.quit()),
        OFFLINE_GRACE,
        cx,
    );
}

fn spawn_backend_commands(
    generation: u64,
    mut rx: mpsc::UnboundedReceiver<TrayCommand>,
    cx: &mut App,
) -> Task<()> {
    cx.spawn(async move |cx| {
        while let Some(cmd) = rx.next().await {
            cx.update(|cx| handle_command(generation, cmd, cx));
        }
    })
}

/// Installs the tray controller with injectable backend, window opener, and quit hook for tests.
pub fn install_with(
    session: Entity<LiveSession>,
    router: Router,
    backend_factory: BackendFactory,
    open_window_fn: OpenWindowFn,
    quit_fn: QuitFn,
    offline_grace: Duration,
    cx: &mut App,
) {
    let (enabled, view, home) = {
        let s = session.read(cx);
        (s.settings.tray, s.tray_view(), s.home.clone())
    };
    let mut backend_gen: u64 = 0;
    let (backend, cmd_task, launch_error) = if enabled {
        backend_gen = 1;
        let (tx, rx) = mpsc::unbounded::<TrayCommand>();
        match (backend_factory)(view.clone(), tx) {
            Ok(b) => (Some(b), spawn_backend_commands(backend_gen, rx, cx), false),
            Err(error) => {
                home.log(&format!("{} tray: {error:#}", now()));
                (None, Task::ready(()), true)
            }
        }
    } else {
        (None, Task::ready(()), false)
    };

    router.set_reopen(Rc::new(open_notice));

    let session_sub = cx.observe(&session, |session, cx| sync_view(&session, cx));

    let window_closed_sub = cx.on_window_closed(|cx, id| on_window_closed(id, cx));
    let app_quit_sub = cx.on_app_quit(|cx| {
        shutdown(cx);
        async {}
    });

    let ctrl = TrayController {
        session,
        router,
        enabled,
        host_online: true,
        quitting: false,
        backend,
        backend_factory,
        open_window_fn,
        quit_fn,
        window: None,
        opening: false,
        pending: None,
        launch_error,
        offline_timer: Task::ready(()),
        offline_grace,
        view,
        backend_gen,
        cmd_task,
        _session_sub: session_sub,
        _window_closed_sub: window_closed_sub,
        _app_quit_sub: app_quit_sub,
    };
    let alive = ctrl.tray_alive();
    cx.set_global(ctrl);
    cx.set_quit_mode(quit_mode(alive));
}

/// Attaches the newly opened main window and replays any deferred open/navigation/error toast.
pub fn attach_window(handle: AnyWindowHandle, dashboard: WeakEntity<Dashboard>, cx: &mut App) {
    if !cx.has_global::<TrayController>() {
        return;
    }
    let still_open = cx.windows().iter().any(|w| w.window_id() == handle.window_id());
    if cx.global::<TrayController>().quitting {
        let router = {
            let ctrl = cx.global_mut::<TrayController>();
            ctrl.opening = false;
            ctrl.pending = None;
            ctrl.window = None;
            ctrl.router.clone()
        };
        router.detach(handle.window_id());
        if still_open {
            handle.update(cx, |_, window, _| window.remove_window()).ok();
        }
        return;
    }
    if !still_open {
        let router = cx.global::<TrayController>().router.clone();
        router.detach(handle.window_id());
        if !cx.windows().is_empty() {
            return;
        }
        let (session, tray_alive, quit_fn, replay) = {
            let ctrl = cx.global_mut::<TrayController>();
            ctrl.opening = false;
            let replay = match ctrl.pending.take() {
                Some(target @ (PendingOpen::Repo { .. } | PendingOpen::Notice(_))) => Some(target),
                _ => None,
            };
            (ctrl.session.clone(), ctrl.tray_alive(), ctrl.quit_fn.clone(), replay)
        };
        session.update(cx, |s, cx| s.detach_window(cx));
        if let Some(target) = replay {
            request_open(target, cx);
        } else if !tray_alive {
            (quit_fn)(cx);
        }
        return;
    }
    let (launch_error, pending) = {
        let ctrl = cx.global_mut::<TrayController>();
        ctrl.opening = false;
        ctrl.window = Some((handle, dashboard.clone()));
        (std::mem::take(&mut ctrl.launch_error), ctrl.pending.take())
    };
    if launch_error {
        dashboard.update(cx, |d, cx| d.show_toast(d.clock.lang.tray_unavailable(), cx)).ok();
    }
    cx.activate(true);
    match pending {
        Some(PendingOpen::Repo { owner, repo }) => {
            handle
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    dashboard
                        .update(cx, |d, cx| d.open_repo_status(&owner, &repo, window, cx))
                        .ok();
                })
                .ok();
        }
        Some(PendingOpen::Notice(tag)) => {
            handle
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    dashboard.update(cx, |d, cx| d.open_notice(&tag, window, cx)).ok();
                })
                .ok();
        }
        Some(PendingOpen::App) | None => {
            handle
                .update(cx, |_, window, _| {
                    window.activate_window();
                })
                .ok();
        }
    }
}

/// Clears the in-flight open guard when creating the main window fails so future opens can retry.
pub fn open_failed(cx: &mut App) {
    if !cx.has_global::<TrayController>() {
        return;
    }
    let (tray_alive, quit_fn) = {
        let ctrl = cx.global_mut::<TrayController>();
        ctrl.opening = false;
        ctrl.pending = None;
        (ctrl.tray_alive(), ctrl.quit_fn.clone())
    };
    if !tray_alive && cx.windows().is_empty() {
        (quit_fn)(cx);
    }
}

/// Enables or disables the system tray backend at runtime. Returns `Err` if startup failed.
pub(crate) fn set_enabled(on: bool, cx: &mut App) -> Result<()> {
    if !cx.has_global::<TrayController>() {
        anyhow::bail!("tray controller is not installed");
    }
    if cx.global::<TrayController>().quitting {
        return Ok(());
    }
    if !on {
        let alive = {
            let ctrl = cx.global_mut::<TrayController>();
            ctrl.backend_gen = ctrl.backend_gen.wrapping_add(1);
            ctrl.cmd_task = Task::ready(());
            ctrl.offline_timer = Task::ready(());
            if let Some(mut backend) = ctrl.backend.take() {
                backend.shutdown();
            }
            ctrl.enabled = false;
            ctrl.launch_error = false;
            ctrl.tray_alive()
        };
        cx.set_quit_mode(quit_mode(alive));
        return Ok(());
    }

    let (already_running, factory, view, home, next_gen) = {
        let ctrl = cx.global::<TrayController>();
        let session = ctrl.session.read(cx);
        (
            ctrl.backend.is_some(),
            ctrl.backend_factory.clone(),
            session.tray_view(),
            session.home.clone(),
            ctrl.backend_gen.wrapping_add(1),
        )
    };
    if already_running {
        let alive = {
            let ctrl = cx.global_mut::<TrayController>();
            ctrl.enabled = true;
            ctrl.launch_error = false;
            ctrl.tray_alive()
        };
        cx.set_quit_mode(quit_mode(alive));
        return Ok(());
    }

    let (tx, rx) = mpsc::unbounded::<TrayCommand>();
    match (factory)(view.clone(), tx) {
        Ok(backend) => {
            let cmd_task = spawn_backend_commands(next_gen, rx, cx);
            let alive = {
                let ctrl = cx.global_mut::<TrayController>();
                ctrl.backend = Some(backend);
                ctrl.backend_gen = next_gen;
                ctrl.cmd_task = cmd_task;
                ctrl.offline_timer = Task::ready(());
                ctrl.enabled = true;
                ctrl.host_online = true;
                ctrl.launch_error = false;
                ctrl.view = view;
                ctrl.tray_alive()
            };
            cx.set_quit_mode(quit_mode(alive));
            Ok(())
        }
        Err(error) => {
            home.log(&format!("{} tray: {error:#}", now()));
            let alive = {
                let ctrl = cx.global_mut::<TrayController>();
                ctrl.backend_gen = next_gen;
                ctrl.cmd_task = Task::ready(());
                ctrl.enabled = false;
                ctrl.backend = None;
                ctrl.tray_alive()
            };
            cx.set_quit_mode(quit_mode(alive));
            Err(error)
        }
    }
}

/// Opens or focuses the main window. Safe no-op when `TrayController` is not installed.
pub fn open_app(cx: &mut App) {
    request_open(PendingOpen::App, cx);
}

pub fn open_repo(owner: String, repo: String, cx: &mut App) {
    request_open(PendingOpen::Repo { owner, repo }, cx);
}

pub fn open_notice(tag: String, cx: &mut App) {
    request_open(PendingOpen::Notice(tag), cx);
}

/// Triggers a background refresh on the live session, if the tray controller is installed.
pub fn refresh(cx: &mut App) {
    if !cx.has_global::<TrayController>() {
        return;
    }
    let session = cx.global::<TrayController>().session.clone();
    session.update(cx, |s, cx| s.sync(cx));
}

/// Unified clean shutdown used by tray Quit and Windows WinSparkle updater shutdown.
pub fn leave(cx: &mut App) {
    let quit_fn: QuitFn = if cx.has_global::<TrayController>() {
        let ctrl = cx.global_mut::<TrayController>();
        ctrl.quitting = true;
        ctrl.pending = None;
        ctrl.backend_gen = ctrl.backend_gen.wrapping_add(1);
        ctrl.cmd_task = Task::ready(());
        ctrl.offline_timer = Task::ready(());
        if let Some(mut backend) = ctrl.backend.take() {
            backend.shutdown();
        }
        ctrl.quit_fn.clone()
    } else {
        Rc::new(|cx| cx.quit())
    };
    cx.set_quit_mode(QuitMode::LastWindowClosed);
    let windows = cx.windows();
    if !windows.is_empty() {
        for window in windows {
            window.update(cx, |_, window, _| window.remove_window()).ok();
        }
    } else {
        (quit_fn)(cx);
    }
}

/// Shuts down the tray backend on application exit without touching windows.
pub fn shutdown(cx: &mut App) {
    if cx.has_global::<TrayController>() {
        let ctrl = cx.global_mut::<TrayController>();
        ctrl.quitting = true;
        ctrl.pending = None;
        ctrl.backend_gen = ctrl.backend_gen.wrapping_add(1);
        ctrl.cmd_task = Task::ready(());
        ctrl.offline_timer = Task::ready(());
        if let Some(mut backend) = ctrl.backend.take() {
            backend.shutdown();
        }
    }
}

/// Returns whether the tray currently keeps the app alive across window closes (used in tests).
pub fn is_alive(cx: &App) -> bool {
    cx.try_global::<TrayController>().is_some_and(TrayController::tray_alive)
}

fn sync_view(session: &Entity<LiveSession>, cx: &mut App) {
    if !cx.has_global::<TrayController>() {
        return;
    }
    let view = session.read(cx).tray_view();
    let ctrl = cx.global_mut::<TrayController>();
    if ctrl.view != view {
        ctrl.view = view.clone();
        if let Some(backend) = ctrl.backend.as_mut() {
            backend.update(&view);
        }
    }
}

fn on_window_closed(closed_id: WindowId, cx: &mut App) {
    if !cx.has_global::<TrayController>() {
        if cx.windows().is_empty() {
            cx.quit();
        }
        return;
    }
    let (router, session, tray_alive, quit_fn, was_main) = {
        let ctrl = cx.global_mut::<TrayController>();
        let was_main = ctrl.window.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id);
        if was_main {
            ctrl.window = None;
        }
        (
            ctrl.router.clone(),
            ctrl.session.clone(),
            ctrl.tray_alive(),
            ctrl.quit_fn.clone(),
            was_main,
        )
    };
    router.detach(closed_id);
    if was_main || cx.windows().is_empty() {
        session.update(cx, |session, cx| session.detach_window(cx));
    }
    if cx.windows().is_empty() && !tray_alive {
        (quit_fn)(cx);
    }
}

fn request_open(target: PendingOpen, cx: &mut App) {
    if !cx.has_global::<TrayController>() || cx.global::<TrayController>().quitting {
        return;
    }
    let existing = cx.global::<TrayController>().window.clone();
    if let Some((handle, dashboard)) = existing {
        cx.activate(true);
        let delivered = handle.update(cx, |_, window, cx| {
            window.activate_window();
            match &target {
                PendingOpen::App => {}
                PendingOpen::Repo { owner, repo } => {
                    dashboard.update(cx, |d, cx| d.open_repo_status(owner, repo, window, cx)).ok();
                }
                PendingOpen::Notice(tag) => {
                    dashboard.update(cx, |d, cx| d.open_notice(tag, window, cx)).ok();
                }
            }
        });
        if delivered.is_ok() {
            return;
        }
        cx.global_mut::<TrayController>().window = None;
    }

    let open_window_fn = {
        let ctrl = cx.global_mut::<TrayController>();
        let keep_existing = matches!(target, PendingOpen::App)
            && matches!(ctrl.pending, Some(PendingOpen::Repo { .. } | PendingOpen::Notice(_)));
        if !keep_existing {
            ctrl.pending = Some(target);
        }
        if ctrl.opening {
            return;
        }
        ctrl.opening = true;
        ctrl.open_window_fn.clone()
    };
    (open_window_fn)(cx);
}

fn handle_command(generation: u64, cmd: TrayCommand, cx: &mut App) {
    let active = cx.try_global::<TrayController>().is_some_and(|ctrl| {
        !ctrl.quitting && ctrl.enabled && ctrl.backend.is_some() && ctrl.backend_gen == generation
    });
    if !active {
        return;
    }
    match cmd {
        TrayCommand::OpenApp => open_app(cx),
        TrayCommand::OpenRepo { owner, repo } => open_repo(owner, repo, cx),
        TrayCommand::Refresh => refresh(cx),
        TrayCommand::Quit => leave(cx),
        TrayCommand::Unavailable => {
            let grace = cx.global::<TrayController>().offline_grace;
            let timer = cx.spawn(async move |cx| {
                cx.background_executor().timer(grace).await;
                cx.update(|cx| on_host_offline_expired(generation, cx));
            });
            cx.global_mut::<TrayController>().offline_timer = timer;
        }
        TrayCommand::Available => {
            let alive = {
                let ctrl = cx.global_mut::<TrayController>();
                ctrl.offline_timer = Task::ready(());
                ctrl.host_online = true;
                ctrl.tray_alive()
            };
            cx.set_quit_mode(quit_mode(alive));
        }
    }
}

fn on_host_offline_expired(generation: u64, cx: &mut App) {
    let active = cx.try_global::<TrayController>().is_some_and(|ctrl| {
        !ctrl.quitting && ctrl.enabled && ctrl.backend.is_some() && ctrl.backend_gen == generation
    });
    if !active {
        return;
    }
    let (alive, should_reopen) = {
        let ctrl = cx.global_mut::<TrayController>();
        ctrl.host_online = false;
        (ctrl.tray_alive(), ctrl.window.is_none() && !ctrl.quitting)
    };
    cx.set_quit_mode(quit_mode(alive));
    if should_reopen {
        open_app(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{LatestMailbox, TrayFreshness, TrayView, quit_mode};
    use atalaya_core::{Lang, Level, TraySummary};
    use gpui_kit::QuitMode;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn quit_mode_maps_tray_liveness() {
        assert_eq!(quit_mode(true), QuitMode::Explicit);
        assert_eq!(quit_mode(false), QuitMode::LastWindowClosed);
    }

    #[test]
    fn latest_mailbox_is_non_blocking_and_coalesces_rapid_updates() {
        let mailbox = LatestMailbox::new();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (seen_tx, seen_rx) = mpsc::channel();

        let worker_box = mailbox.clone();
        let worker = std::thread::spawn(move || {
            let mut first = true;
            while let Some(v) = worker_box.recv() {
                if first {
                    first = false;
                    entered_tx.send(v).unwrap();
                    release_rx.recv().unwrap();
                }
                seen_tx.send(v).unwrap();
            }
        });

        mailbox.send(1);
        assert_eq!(entered_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);

        // Worker is blocked inside item 1; rapid sends must return immediately and coalesce.
        mailbox.send(2);
        mailbox.send(3);
        mailbox.send(4);

        release_tx.send(()).unwrap();
        assert_eq!(seen_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        assert_eq!(seen_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 4);

        assert!(!mailbox.is_closed());
        mailbox.close();
        assert!(mailbox.is_closed());
        worker.join().unwrap();
        assert!(seen_rx.try_recv().is_err(), "stale intermediate values 2 and 3 were coalesced");
    }

    #[test]
    fn tray_view_sanitizes_embedded_nul_and_line_breaks() {
        let view = TrayView {
            summary: TraySummary {
                level: Level::Good,
                bad: 0,
                attention: 0,
                repos: vec![],
                overflow: 0,
                badge: None,
                summary_text: "No warnings".into(),
            },
            freshness: TrayFreshness::Stale { fault: Some("bad\0line\nnext\r\x07".into()) },
            repo_fault: Some("sso\0\nrequired".into()),
            lang: Lang::En,
            configured: true,
        };
        let header = view.header_text();
        let tip = view.tooltip_text();
        assert!(!header.contains('\0') && !header.contains('\n') && !header.contains('\r'));
        assert_eq!(header, "badline next");
        assert!(!tip.contains('\0') && !tip.contains('\n'));
        assert!(tip.contains("(sso required)"), "{tip}");
    }

    #[test]
    fn tray_view_omits_empty_sanitized_fault_notes() {
        let base_summary = TraySummary {
            level: Level::Good,
            bad: 0,
            attention: 0,
            repos: vec![],
            overflow: 0,
            badge: None,
            summary_text: "No warnings".into(),
        };

        let fresh_empty_repo_fault = TrayView {
            summary: base_summary.clone(),
            freshness: TrayFreshness::Fresh,
            repo_fault: Some("\0\x07\r\n  ".into()),
            lang: Lang::En,
            configured: true,
        };
        assert_eq!(fresh_empty_repo_fault.tooltip_text(), "Atalaya — No warnings");

        let stale_with_counts = TrayView {
            summary: TraySummary {
                level: Level::Bad,
                bad: 1,
                summary_text: "1 failing".into(),
                ..base_summary.clone()
            },
            freshness: TrayFreshness::Stale { fault: Some("\0\x07\n".into()) },
            repo_fault: Some("\0\n".into()),
            lang: Lang::En,
            configured: true,
        };
        assert_eq!(stale_with_counts.header_text(), "1 failing");
        assert_eq!(stale_with_counts.tooltip_text(), "Atalaya — 1 failing");

        let stale_without_counts = TrayView {
            summary: base_summary,
            freshness: TrayFreshness::Stale { fault: Some("\0\x07\r\n".into()) },
            repo_fault: None,
            lang: Lang::En,
            configured: true,
        };
        assert_eq!(stale_without_counts.header_text(), Lang::En.trouble());
        assert_eq!(
            stale_without_counts.tooltip_text(),
            format!("Atalaya — {}", Lang::En.trouble())
        );
    }

    #[test]
    fn shell_icon_update_recovers_after_transient_modify_failure() {
        let mut modify_calls = 0;
        let mut add_calls = 0;
        // Icon stays registered in Explorer; first NIM_MODIFY fails transiently, NIM_ADD rejects
        // duplicates while registered, second NIM_MODIFY succeeds.
        let mut transient_modify = || {
            modify_calls += 1;
            modify_calls > 1
        };
        let mut reject_duplicate_add = || {
            add_calls += 1;
            false
        };
        assert!(!super::update_shell_icon(&mut transient_modify, &mut reject_duplicate_add));
        assert!(
            super::update_shell_icon(&mut transient_modify, &mut reject_duplicate_add),
            "subsequent update must retry NIM_MODIFY and succeed rather than repeating NIM_ADD"
        );
        assert_eq!(modify_calls, 2);
        assert_eq!(add_calls, 1);

        // When Explorer drops the icon, NIM_MODIFY fails and fallback NIM_ADD re-registers it.
        let mut readded = false;
        assert!(super::update_shell_icon(
            || false,
            || {
                readded = true;
                true
            }
        ));
        assert!(readded);
    }
}
