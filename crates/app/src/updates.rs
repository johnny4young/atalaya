//! New versions. The packages of macOS and Windows bring an updater that downloads, verifies and
//! installs them; everywhere else the window says there is one and how to get it.
use atalaya_core::Lang;
use gpui_kit::*;

actions!(atalaya, [CheckForUpdates]);

/// Starts the updater this package brings, before the window opens.
pub fn start(lang: Lang, cx: &mut App) -> bool {
    let Some(updater) = system::start(lang, cx) else { return false };
    cx.on_action(|_: &CheckForUpdates, cx| cx.global::<system::Updater>().check());
    cx.set_global(updater);
    true
}

pub(crate) fn can_check(cx: &App) -> bool {
    cx.has_global::<system::Updater>()
}

/// What installs a version from a terminal, in the packages without an updater.
pub fn command() -> Option<fn(&str) -> String> {
    if cfg!(debug_assertions) || cfg!(target_os = "macos") {
        None
    } else if cfg!(windows) {
        Some(|version| get(version, "*-windows-x86_64.zip", "\"$HOME\\Downloads\""))
    } else if std::env::current_exe().is_ok_and(|exe| exe.starts_with("/usr/bin")) {
        Some(|version| {
            let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };
            let file = format!("atalaya_{version}_{arch}.deb");
            format!("{} && sudo apt install ~/Downloads/{file}", get(version, &file, "~/Downloads"))
        })
    } else {
        Some(|version| {
            let file = format!("*-linux-{}.tar.gz", std::env::consts::ARCH);
            get(version, &file, "~/Downloads")
        })
    }
}

fn get(version: &str, file: &str, folder: &str) -> String {
    let repo = atalaya_github::REPO;
    format!("gh release download v{version} -R {repo} -p \"{file}\" -D {folder} --clobber")
}

/// Sparkle, inside the app.
#[cfg(target_os = "macos")]
mod system {
    use super::*;
    use objc2::{
        msg_send,
        rc::{Allocated, Retained},
        runtime::{AnyClass, AnyObject},
        sel,
    };
    use objc2_foundation::{NSBundle, NSString, ns_string};

    pub struct Updater(Retained<AnyObject>);

    impl Global for Updater {}

    pub fn start(_: Lang, _: &App) -> Option<Updater> {
        let app = NSBundle::mainBundle();
        // Sparkle complains in a dialog when it has nothing to verify with.
        let key = app.objectForInfoDictionaryKey(ns_string!("SUPublicEDKey"))?;
        key.downcast::<NSString>().ok().filter(|key| key.length() > 0)?;
        let folder = app.privateFrameworksPath()?;
        let path = NSString::from_str(&format!("{folder}/Sparkle.framework"));
        let framework = NSBundle::bundleWithPath(&path)?;
        // SAFETY: it is the framework this package brings, and its class has this initializer.
        unsafe {
            if !framework.load() {
                eprintln!("atalaya: Sparkle did not load");
                return None;
            }
            let class = AnyClass::get(c"SPUStandardUpdaterController")?;
            let new: Allocated<AnyObject> = msg_send![class, alloc];
            let none = None::<&AnyObject>;
            let updater: Option<Retained<AnyObject>> = msg_send![
                new,
                initWithStartingUpdater: true,
                updaterDelegate: none,
                userDriverDelegate: none
            ];
            updater.map(Updater)
        }
    }

    impl Updater {
        /// Later, because its dialogs run their own loop and the app is busy in an action.
        pub fn check(&self) {
            // SAFETY: the action takes its sender, which may be nil.
            unsafe {
                let _: () = msg_send![
                    &*self.0,
                    performSelectorOnMainThread: sel!(checkForUpdates:),
                    withObject: None::<&AnyObject>,
                    waitUntilDone: false
                ];
            }
        }
    }
}

/// WinSparkle, next to the program with where to look and the key that verifies what it finds.
/// Only the installer puts them there.
#[cfg(windows)]
mod system {
    use super::*;
    use futures::{StreamExt, channel::mpsc};
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    use std::{
        ffi::{CString, c_char, c_int},
        sync::OnceLock,
    };

    pub struct Updater(Library);

    impl Global for Updater {}

    static LEAVE: OnceLock<mpsc::UnboundedSender<()>> = OnceLock::new();

    extern "C" fn can_leave() -> c_int {
        1
    }

    extern "C" fn leave() {
        if let Some(leave) = LEAVE.get() {
            leave.unbounded_send(()).ok();
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn start(lang: Lang, cx: &App) -> Option<Updater> {
        let program = std::env::current_exe().ok()?;
        let path = program.with_file_name("WinSparkle.dll");
        let known = std::fs::read_to_string(program.with_file_name("updates.txt")).ok()?;
        let mut lines = known.lines().map(str::trim).filter(|line| !line.is_empty());
        let feed = CString::new(lines.next()?).ok()?;
        let key = CString::new(lines.next()?).ok()?;
        let lang = CString::new(lang.code().to_lowercase()).ok()?;
        let texts = ["johnny4young", "Atalaya", env!("CARGO_PKG_VERSION")].map(wide);
        // SAFETY: the names and types are those of winsparkle.h, and it copies every text.
        let library = unsafe {
            let library = Library::load_with_flags(&path, LOAD_WITH_ALTERED_SEARCH_PATH)
                .inspect_err(|error| eprintln!("atalaya: WinSparkle: {error}"))
                .ok()?;
            type Text = unsafe extern "C" fn(*const c_char);
            type Details = unsafe extern "C" fn(*const u16, *const u16, *const u16);
            let known = library
                .get::<unsafe extern "C" fn(*const c_char) -> c_int>(
                    b"win_sparkle_set_eddsa_public_key\0",
                )
                .ok()?;
            if known(key.as_ptr()) != 1 {
                eprintln!("atalaya: the update key is not valid");
                return None;
            }
            library.get::<Text>(b"win_sparkle_set_appcast_url\0").ok()?(feed.as_ptr());
            library.get::<Text>(b"win_sparkle_set_lang\0").ok()?(lang.as_ptr());
            let [company, name, version] = &texts;
            library.get::<Details>(b"win_sparkle_set_app_details\0").ok()?(
                company.as_ptr(),
                name.as_ptr(),
                version.as_ptr(),
            );
            library
                .get::<unsafe extern "C" fn(extern "C" fn() -> c_int)>(
                    b"win_sparkle_set_can_shutdown_callback\0",
                )
                .ok()?(can_leave);
            library
                .get::<unsafe extern "C" fn(extern "C" fn())>(
                    b"win_sparkle_set_shutdown_request_callback\0",
                )
                .ok()?(leave);
            library
                .get::<unsafe extern "C" fn(c_int)>(
                    b"win_sparkle_set_automatic_check_for_updates\0",
                )
                .ok()?(1);
            library.get::<unsafe extern "C" fn()>(b"win_sparkle_init\0").ok()?();
            library
        };
        // The installer waits for the program to end, and asks from a thread of its own.
        let (send, mut asked) = mpsc::unbounded();
        LEAVE.set(send).ok();
        cx.spawn(async move |cx| {
            if asked.next().await.is_some() {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        Some(Updater(library))
    }

    impl Updater {
        pub fn check(&self) {
            // SAFETY: it takes nothing and returns at once.
            unsafe {
                if let Ok(check) =
                    self.0.get::<unsafe extern "C" fn()>(b"win_sparkle_check_update_with_ui\0")
                {
                    check();
                }
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod system {
    use super::*;

    pub struct Updater;

    impl Global for Updater {}

    pub fn start(_: Lang, _: &App) -> Option<Updater> {
        None
    }

    impl Updater {
        pub fn check(&self) {}
    }
}
