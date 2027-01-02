//! The menu macOS shows at the top of the screen, and the shortcuts it lists.
use crate::{
    keys::{self, *},
    updates::{CheckForUpdates, can_check},
};
use atalaya_core::{Lang, Since};
use gpui_kit::{component::input, *};

actions!(atalaya, [Hide, HideOthers, ShowAll, Quit, CloseWindow, Minimize, Zoom]);

pub fn init(cx: &mut App) {
    keys::init(cx);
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
    cx.on_action(|_: &Zoom, cx| in_front(cx, |window| window.zoom_window()));
}

/// Later, because the window is busy while it handles the shortcut.
fn in_front(cx: &mut App, act: fn(&mut Window)) {
    cx.defer(move |cx| {
        if let Some(window) = cx.active_window() {
            window.update(cx, |_, window, _| act(window)).ok();
        }
    });
}

/// Live-mode toggle states reflected in the macOS View menu.
#[derive(Clone, Copy)]
pub(crate) struct MenuToggles {
    pub notifications: bool,
    pub tray: bool,
}

/// Writes the menu in the language of the app, after `init`.
pub(crate) fn write(lang: Lang, toggles: Option<MenuToggles>, cx: &App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let updates = can_check(cx)
        .then(|| [MenuItem::action(lang.check_updates(), CheckForUpdates), MenuItem::separator()]);
    let toggles = toggles.into_iter().flat_map(|t| {
        [
            MenuItem::action(lang.notifications(), ToggleNotifications).checked(t.notifications),
            MenuItem::action(crate::tray::toggle_label(lang), ToggleTray).checked(t.tray),
        ]
    });
    let opens = |name: &str| format!("{name}…");
    cx.set_menus([
        Menu::new("Atalaya").items(updates.into_iter().flatten().chain([
            MenuItem::action(lang.hide_app(), Hide),
            MenuItem::action(lang.hide_others(), HideOthers),
            MenuItem::action(lang.show_all(), ShowAll),
            MenuItem::separator(),
            MenuItem::action(lang.quit(), Quit),
        ])),
        Menu::new(lang.edit()).items([
            MenuItem::os_action(lang.undo(), input::Undo, OsAction::Undo),
            MenuItem::os_action(lang.redo(), input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(lang.cut(), input::Cut, OsAction::Cut),
            MenuItem::os_action(lang.copy(), input::Copy, OsAction::Copy),
            MenuItem::os_action(lang.paste(), input::Paste, OsAction::Paste),
            MenuItem::os_action(lang.select_all(), input::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action(lang.copy_list(), CopyList),
        ]),
        Menu::new(lang.view()).items(
            [
                MenuItem::action(lang.refresh(), Refresh),
                MenuItem::separator(),
                MenuItem::action(lang.since(Since::LastVisit), SinceVisit),
                MenuItem::action(lang.since(Since::Today), SinceToday),
                MenuItem::action(lang.since(Since::Day), SinceDay),
                MenuItem::action(lang.since(Since::ThisWeek), SinceThisWeek),
                MenuItem::action(lang.since(Since::LastWeek), SinceLastWeek),
                MenuItem::action(lang.since(Since::ThisMonth), SinceThisMonth),
                MenuItem::action(lang.since(Since::LastMonth), SinceLastMonth),
                MenuItem::separator(),
                MenuItem::action(lang.expand(), Expand),
                MenuItem::action(lang.change_theme(), ChangeTheme),
                MenuItem::action(
                    format!("{}: {}", lang.language(), lang.other().name()),
                    ChangeLanguage,
                ),
            ]
            .into_iter()
            .chain(toggles),
        ),
        Menu::new(lang.go()).items([
            MenuItem::action(opens(lang.commands()), OpenCommands),
            MenuItem::action(opens(lang.choose_repos()), ChooseRepos),
        ]),
        Menu::new(lang.window()).items([
            MenuItem::action(lang.minimize(), Minimize),
            MenuItem::action(lang.zoom(), Zoom),
            MenuItem::action(lang.close(), CloseWindow),
        ]),
    ]);
}
