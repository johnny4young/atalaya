//! New versions. The packages of macOS and Windows bring an updater that downloads, verifies and
//! installs them; everywhere else the window says there is one and how to get it.
use anyhow::Result;
use atalaya_core::Lang;
use gpui_kit::*;

pub(crate) use system::can_check;

actions!(atalaya, [CheckForUpdates]);

/// Starts the updater this package brings, before the window opens. Says whether there is one.
pub fn start(lang: Lang, cx: &mut App) -> Result<bool> {
    system::start(lang, cx)
}

/// How to get a version from a terminal, and the words for what that does.
#[derive(Clone, Copy)]
pub struct Way {
    pub says: fn(Lang) -> &'static str,
    pub command: fn(&str) -> String,
}

const ZIP: Way = Way {
    says: Lang::download_version,
    command: |version| get(version, "*-windows-x86_64.zip", "\"$HOME\\Downloads\""),
};

const DEB: Way = Way {
    says: Lang::install_version,
    command: |version| {
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };
        let file = format!("atalaya_{version}_{arch}.deb");
        format!("{} && sudo apt install ~/Downloads/{file}", get(version, &file, "~/Downloads"))
    },
};

const TAR: Way = Way {
    says: Lang::download_version,
    command: |version| {
        let file = format!("*-linux-{}.tar.gz", std::env::consts::ARCH);
        get(version, &file, "~/Downloads")
    },
};

/// The one of this package, if it has no updater.
pub fn way() -> Option<Way> {
    if cfg!(debug_assertions) || cfg!(target_os = "macos") {
        None
    } else if cfg!(windows) {
        Some(ZIP)
    } else if std::env::current_exe().is_ok_and(|exe| exe.starts_with("/usr/bin")) {
        Some(DEB)
    } else {
        Some(TAR)
    }
}

fn get(version: &str, file: &str, folder: &str) -> String {
    let repo = atalaya_github::REPO;
    // With its server, because `GH_HOST` may point `gh` to another one.
    format!(
        "gh release download v{version} -R github.com/{repo} -p \"{file}\" -D {folder} --clobber"
    )
}

/// Sparkle, inside the app.
#[cfg(target_os = "macos")]
mod system {
    use super::*;
    use anyhow::{Context as _, ensure};
    use objc2::{
        msg_send,
        rc::{Allocated, Retained},
        runtime::{AnyClass, AnyObject},
        sel,
    };
    use objc2_foundation::{NSBundle, NSString, ns_string};

    struct Updater(Retained<AnyObject>);

    impl Global for Updater {}

    pub fn can_check(cx: &App) -> bool {
        cx.has_global::<Updater>()
    }

    pub fn start(_: Lang, cx: &mut App) -> Result<bool> {
        let app = NSBundle::mainBundle();
        // Sparkle complains in a dialog when it has nothing to verify with.
        let key = app.objectForInfoDictionaryKey(ns_string!("SUPublicEDKey"));
        let key = key.and_then(|key| key.downcast::<NSString>().ok());
        if key.is_none_or(|key| key.length() == 0) {
            return Ok(false);
        }
        let folder = app.privateFrameworksPath().context("no folder for Sparkle")?;
        let path = NSString::from_str(&format!("{folder}/Sparkle.framework"));
        let framework = NSBundle::bundleWithPath(&path).context("no Sparkle")?;
        // SAFETY: it is the framework this package brings, and its class has this initializer.
        let updater = unsafe {
            ensure!(framework.load(), "Sparkle did not load");
            let class =
                AnyClass::get(c"SPUStandardUpdaterController").context("another Sparkle")?;
            let new: Allocated<AnyObject> = msg_send![class, alloc];
            let none = None::<&AnyObject>;
            let updater: Option<Retained<AnyObject>> = msg_send![
                new,
                initWithStartingUpdater: true,
                updaterDelegate: none,
                userDriverDelegate: none
            ];
            updater.context("Sparkle did not start")?
        };
        cx.on_action(|_: &CheckForUpdates, cx| cx.global::<Updater>().check());
        cx.set_global(Updater(updater));
        Ok(true)
    }

    impl Updater {
        /// Later, because its dialogs run their own loop and the app is busy in an action.
        fn check(&self) {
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
    use anyhow::ensure;
    use futures::{StreamExt, channel::mpsc};
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    use std::{
        ffi::{CString, c_char, c_int},
        sync::OnceLock,
    };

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

    /// It looks by itself, and the window has no menu to ask from.
    pub fn can_check(_: &App) -> bool {
        false
    }

    pub fn start(lang: Lang, cx: &mut App) -> Result<bool> {
        let program = std::env::current_exe()?;
        let path = program.with_file_name("WinSparkle.dll");
        let Ok(known) = std::fs::read_to_string(program.with_file_name("updates.txt")) else {
            return Ok(false);
        };
        let mut lines = known.lines().map(str::trim).filter(|line| !line.is_empty());
        let (Some(feed), Some(key)) = (lines.next(), lines.next()) else { return Ok(false) };
        let (feed, key) = (CString::new(feed)?, CString::new(key)?);
        let lang = CString::new(lang.code().to_lowercase())?;
        let texts = ["johnny4young", "Atalaya", env!("CARGO_PKG_VERSION")].map(wide);
        // The installer waits for the program to end, and asks from a thread of its own.
        let (send, mut asked) = mpsc::unbounded();
        LEAVE.set(send).ok();
        // SAFETY: the names and types are those of winsparkle.h, and it copies every text.
        unsafe {
            let library = Library::load_with_flags(&path, LOAD_WITH_ALTERED_SEARCH_PATH)?;
            type Text = unsafe extern "C" fn(*const c_char);
            type Details = unsafe extern "C" fn(*const u16, *const u16, *const u16);
            let known = library.get::<unsafe extern "C" fn(*const c_char) -> c_int>(
                b"win_sparkle_set_eddsa_public_key\0",
            )?;
            ensure!(known(key.as_ptr()) == 1, "the key is not valid");
            library.get::<Text>(b"win_sparkle_set_appcast_url\0")?(feed.as_ptr());
            library.get::<Text>(b"win_sparkle_set_lang\0")?(lang.as_ptr());
            let [company, name, version] = &texts;
            library.get::<Details>(b"win_sparkle_set_app_details\0")?(
                company.as_ptr(),
                name.as_ptr(),
                version.as_ptr(),
            );
            library.get::<unsafe extern "C" fn(extern "C" fn() -> c_int)>(
                b"win_sparkle_set_can_shutdown_callback\0",
            )?(can_leave);
            library.get::<unsafe extern "C" fn(extern "C" fn())>(
                b"win_sparkle_set_shutdown_request_callback\0",
            )?(leave);
            library.get::<unsafe extern "C" fn(c_int)>(
                b"win_sparkle_set_automatic_check_for_updates\0",
            )?(1);
            library.get::<unsafe extern "C" fn()>(b"win_sparkle_init\0")?();
            // Its threads run until the process ends, so it cannot be unloaded before.
            std::mem::forget(library);
        }
        cx.spawn(async move |cx| {
            if asked.next().await.is_some() {
                // The app ends with its window. `quit` only hides it, and Windows may still send
                // it something while the process ends, which makes it crash.
                cx.update(|cx| {
                    for window in cx.windows() {
                        window.update(cx, |_, window, _| window.remove_window()).ok();
                    }
                });
            }
        })
        .detach();
        Ok(true)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod system {
    use super::*;

    pub fn can_check(_: &App) -> bool {
        false
    }

    pub fn start(_: Lang, _: &mut App) -> Result<bool> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::{DEB, TAR, ZIP, get};
    use atalaya_core::Lang;

    #[test]
    fn only_a_command_that_installs_says_so() {
        for way in [ZIP, DEB, TAR] {
            let installs = (way.command)("0.2.0").contains(" install ");
            let says = if installs { Lang::install_version } else { Lang::download_version };
            for lang in [Lang::En, Lang::Es] {
                assert_eq!((way.says)(lang), says(lang), "{}", (way.command)("0.2.0"));
            }
        }
    }

    #[test]
    fn the_command_asks_github_wherever_gh_points() {
        assert_eq!(
            get("0.2.0", "a.zip", "~/Downloads"),
            "gh release download v0.2.0 -R github.com/johnny4young/atalaya -p \"a.zip\" -D ~/Downloads --clobber"
        );
    }
}
