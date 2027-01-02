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
use std::{rc::Rc, time::Duration};

/// Grace period on Linux before declaring a lost tray host offline (allows shell restarts).
pub const OFFLINE_GRACE: Duration = Duration::from_secs(5);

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
    Stale { at: i64, fault: Option<String> },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TrayView {
    pub summary: TraySummary,
    pub freshness: TrayFreshness,
    /// Repo-level fault (reach == 0, e.g. SSO/Gone/Other) shown in tooltip without marking tray stale.
    pub repo_fault: Option<String>,
    pub lang: Lang,
    pub refreshing: bool,
    pub configured: bool,
}

impl TrayView {
    pub fn header_text(&self) -> String {
        match &self.freshness {
            TrayFreshness::Stale { fault, .. } => {
                if self.summary.bad > 0 || self.summary.attention > 0 {
                    match fault {
                        Some(why) => format!("{} ({why})", self.summary.summary_text),
                        None => self.summary.summary_text.clone(),
                    }
                } else {
                    fault.clone().unwrap_or_else(|| self.lang.trouble().to_string())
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
        }
    }

    pub fn tooltip_text(&self) -> String {
        let base = format!("Atalaya — {}", self.header_text());
        match &self.repo_fault {
            Some(note) => format!("{base} ({note})"),
            None => base,
        }
    }

    pub fn repo_label(repo: &TrayRepo) -> String {
        format!("{}/{} — {}", repo.owner, repo.repo, repo.detail)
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
    tx: UnboundedSender<TrayCommand>,
    _cmd_task: Task<()>,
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
    let (tx, mut rx) = mpsc::unbounded::<TrayCommand>();
    let (enabled, view, home) = {
        let s = session.read(cx);
        (s.settings.tray, s.tray_view(), s.home.clone())
    };
    let (backend, launch_error) = if enabled {
        match (backend_factory)(view.clone(), tx.clone()) {
            Ok(b) => (Some(b), false),
            Err(error) => {
                home.log(&format!("{} tray: {error:#}", now()));
                (None, true)
            }
        }
    } else {
        (None, false)
    };

    router.set_reopen(Rc::new(open_notice));

    let session_sub = cx.observe(&session, |session, cx| sync_view(&session, cx));
    let cmd_task = cx.spawn(async move |cx| {
        while let Some(cmd) = rx.next().await {
            cx.update(|cx| handle_command(cmd, cx));
        }
    });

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
        tx,
        _cmd_task: cmd_task,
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
    let (launch_error, pending) = {
        let ctrl = cx.global_mut::<TrayController>();
        ctrl.opening = false;
        ctrl.window = Some((handle, dashboard.clone()));
        (std::mem::take(&mut ctrl.launch_error), ctrl.pending.take())
    };
    if launch_error {
        dashboard.update(cx, |d, cx| d.show_toast(d.clock.lang.tray_unavailable(), cx)).ok();
    }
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
        Some(PendingOpen::App) | None => {}
    }
}

/// Enables or disables the system tray backend at runtime. Returns `Err` if startup failed.
pub(crate) fn set_enabled(on: bool, cx: &mut App) -> Result<()> {
    if !cx.has_global::<TrayController>() {
        anyhow::bail!("tray controller is not installed");
    }
    if !on {
        let alive = {
            let ctrl = cx.global_mut::<TrayController>();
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

    let (already_running, factory, view, tx, home) = {
        let ctrl = cx.global::<TrayController>();
        let session = ctrl.session.read(cx);
        (
            ctrl.backend.is_some(),
            ctrl.backend_factory.clone(),
            session.tray_view(),
            ctrl.tx.clone(),
            session.home.clone(),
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

    match (factory)(view.clone(), tx) {
        Ok(backend) => {
            let alive = {
                let ctrl = cx.global_mut::<TrayController>();
                ctrl.backend = Some(backend);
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
    if was_main {
        session.update(cx, |session, cx| session.detach_window(cx));
    }
    if cx.windows().is_empty() && !tray_alive {
        (quit_fn)(cx);
    }
}

fn request_open(target: PendingOpen, cx: &mut App) {
    if !cx.has_global::<TrayController>() {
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

fn handle_command(cmd: TrayCommand, cx: &mut App) {
    if !cx.has_global::<TrayController>() {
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
                cx.update(on_host_offline_expired);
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

fn on_host_offline_expired(cx: &mut App) {
    if !cx.has_global::<TrayController>() {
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
    use super::quit_mode;
    use gpui_kit::QuitMode;

    #[test]
    fn quit_mode_maps_tray_liveness() {
        assert_eq!(quit_mode(true), QuitMode::Explicit);
        assert_eq!(quit_mode(false), QuitMode::LastWindowClosed);
    }
}
