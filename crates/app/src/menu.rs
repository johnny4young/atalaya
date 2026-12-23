//! The menu macOS shows at the top of the screen. Its shortcuts work only through it.
use crate::updates::{CheckForUpdates, can_check};
use atalaya_core::Lang;
use gpui_kit::*;

actions!(atalaya, [Hide, HideOthers, ShowAll, Quit, CloseWindow, Minimize]);

pub fn init(cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &CloseWindow, cx| in_front(cx, |window| window.remove_window()));
    cx.on_action(|_: &Minimize, cx| in_front(cx, |window| window.minimize_window()));
}

/// Later, because the window is busy while it handles the shortcut.
fn in_front(cx: &mut App, act: fn(&mut Window)) {
    cx.defer(move |cx| {
        if let Some(window) = cx.active_window() {
            window.update(cx, |_, window, _| act(window)).ok();
        }
    });
}

/// Writes the menu in the language of the app, after `init`.
pub(crate) fn write(lang: Lang, cx: &App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let updates = can_check(cx)
        .then(|| [MenuItem::action(lang.check_updates(), CheckForUpdates), MenuItem::separator()]);
    cx.set_menus([
        Menu::new("Atalaya").items(updates.into_iter().flatten().chain([
            MenuItem::action(lang.hide_app(), Hide),
            MenuItem::action(lang.hide_others(), HideOthers),
            MenuItem::action(lang.show_all(), ShowAll),
            MenuItem::separator(),
            MenuItem::action(lang.quit(), Quit),
        ])),
        Menu::new(lang.window()).items([
            MenuItem::action(lang.minimize(), Minimize),
            MenuItem::action(lang.close(), CloseWindow),
        ]),
    ]);
}
