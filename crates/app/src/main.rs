// Without this Windows opens a terminal behind the window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use anyhow::{Context as _, Result};
use atalaya::{Assets, Dashboard, Library, LiveSession};
use atalaya_core::{Lang, Snapshot};
use atalaya_github::{GhDoor, Home};
use gpui_kit::{component::TitleBar, *};
use std::{path::PathBuf, rc::Rc, sync::Arc};

/// A board packed inside the macOS app, to start with something the first time.
fn bundled() -> Option<PathBuf> {
    let data = std::env::current_exe().ok()?.parent()?.join("../Resources/board.json");
    data.exists().then_some(data)
}

/// A board from a file: it is only looked at, nothing is asked to GitHub.
fn read(path: &str) -> Result<(Snapshot, Library)> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {path}"))?;
    let board =
        serde_json::from_slice(&bytes).with_context(|| format!("{path} is not a valid board"))?;
    Ok((board, Library::beside(path.as_ref())))
}

/// What is said reaches the terminal that opened it, which Windows does not give by itself.
/// Returns whether there was one to give.
#[cfg(windows)]
fn speak() -> bool {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: it takes no pointers, and without a terminal it only fails.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) != 0 }
}

#[cfg(not(windows))]
fn speak() {}

/// Whether nobody would read an error. A program that takes the output is not at the screen to
/// close a box, and would wait for it for ever.
#[cfg(any(windows, test))]
fn unheard(terminal: bool, output: *mut std::ffi::c_void) -> bool {
    !terminal && output.is_null()
}

#[cfg(windows)]
fn complain(error: &anyhow::Error) {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    if !unheard(speak(), std::io::stderr().as_raw_handle()) {
        return;
    }
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
    let (text, title) = (wide(&format!("{error:#}")), wide("Atalaya did not open"));
    // SAFETY: both texts end in zero and outlive the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
}

#[cfg(not(windows))]
fn complain(_: &anyhow::Error) {}

fn main() -> Result<()> {
    start().inspect_err(complain)
}

fn start() -> Result<()> {
    let mut path = None;
    let mut demo = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--demo" => demo = true,
            "--version" => {
                speak();
                println!("Atalaya {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ => path = Some(arg),
        }
    }
    let lang = Lang::preferred(sys_locale::get_locales());
    let board = path.map(|path| read(&path)).transpose()?;
    let home = Home::standard().context("this system gives no folder to keep the board in")?;
    // Held until the process ends. A board from a file writes nothing, so it needs none.
    let mut _lock = None;
    if board.is_none() {
        let folder = home.folder.display();
        _lock = home.lock().with_context(|| format!("cannot use {folder}"))?;
        anyhow::ensure!(
            _lock.is_some(),
            "Atalaya is already open (check the menu bar or system tray)"
        );
        if let Err(error) = home.update() {
            home.log(&format!("cannot update {folder}: {error}"));
        }
        if let Some(bundled) = bundled() {
            home.adopt(&bundled).with_context(|| format!("cannot use {}", bundled.display()))?;
        }
    }

    let app = gpui_kit::application().with_assets(Assets);
    if board.is_none() {
        app.on_reopen(atalaya::tray::open_app);
    }
    app.run(move |cx| {
        gpui_kit::init(cx);
        // Without them the system font stands in.
        atalaya::load_fonts(cx).ok();
        atalaya::menu::init(cx);

        if let Some((board, library)) = board {
            cx.set_quit_mode(QuitMode::LastWindowClosed);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let options = window_options(cx);
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Dashboard::new(board, library, lang, demo, window, cx))
            })
            .detach();
            cx.activate(true);
            return;
        }

        cx.set_app_identity(atalaya::notify::APP_ID, atalaya::notify::APP_NAME);
        let router = atalaya::notify::install(cx);
        // A version without its updater still works, and the log says why.
        let updater = atalaya::updates::start(lang, cx).unwrap_or_else(|error| {
            home.log(&format!("updater: {error:#}"));
            false
        });
        let log_home = home.clone();
        let session = cx.new(|_| {
            let mut session = LiveSession::new(home, Arc::new(GhDoor), lang);
            if let Some(way) = atalaya::updates::way().filter(|_| !updater) {
                session.announce(way);
            }
            session
        });
        let opener: atalaya::tray::OpenWindowFn = {
            let session = session.clone();
            let router = router.clone();
            Rc::new(move |cx| {
                open_main_window(session.clone(), lang, router.clone(), log_home.clone(), cx)
            })
        };
        atalaya::tray::install(session, router, opener, cx);
        atalaya::tray::open_app(cx);
        cx.activate(true);
    });
    Ok(())
}

fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1440.), px(900.)),
            cx,
        ))),
        window_min_size: Some(size(px(1200.), px(620.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Atalaya".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(20.), px(21.))),
        }),
        app_id: Some(atalaya::notify::APP_ID.into()),
        ..TitleBar::window_options()
    }
}

fn open_main_window(
    session: Entity<LiveSession>,
    lang: Lang,
    router: atalaya::notify::Router,
    home: Home,
    cx: &mut App,
) {
    let options = window_options(cx);
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            let live = Dashboard::online_session(session, lang, window, cx);
            live.watch(window, cx);
            live
        })
    });
    cx.spawn(async move |cx| match opening.await {
        Ok((handle, dashboard)) => {
            cx.update(|cx| {
                router.attach(handle, dashboard.downgrade(), cx);
                atalaya::tray::attach_window(handle, dashboard.downgrade(), cx);
            });
        }
        Err(error) => {
            home.log(&format!("open window: {error:#}"));
            cx.update(atalaya::tray::open_failed);
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::unheard;
    use std::ptr::{dangling_mut, null_mut};

    #[test]
    fn a_box_never_waits_on_whoever_reads_the_output() {
        assert!(unheard(false, null_mut()), "opened from the Start menu");
        assert!(!unheard(false, dangling_mut()), "a test, a script or a terminal of its own");
        assert!(!unheard(true, null_mut()) && !unheard(true, dangling_mut()), "a terminal");
    }
}
