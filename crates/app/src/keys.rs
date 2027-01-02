//! What the keyboard does anywhere in the window, and how each shortcut is written.
use gpui_kit::{component::kbd::Kbd, *};

actions!(
    atalaya,
    [
        OpenCommands,
        Refresh,
        ChooseRepos,
        ChangeTheme,
        ChangeLanguage,
        ToggleNotifications,
        ToggleTray,
        Expand,
        CopyList,
        SinceVisit,
        SinceToday,
        SinceDay,
        SinceThisWeek,
        SinceLastWeek,
        SinceThisMonth,
        SinceLastMonth,
        Up,
        Down,
    ]
);

/// Where the arrows move through a list instead of through the text being typed.
pub(crate) const CHOOSING: &str = "Choosing";

/// ⌘ on a Mac, Ctrl everywhere else.
macro_rules! with_command {
    ($key:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) }
    };
}

pub const COMMANDS: &str = with_command!("k");
pub const REFRESH: &str = with_command!("r");
pub const REPOS: &str = with_command!("o");
pub const THEME: &str = with_command!("shift-t");
pub const LANGUAGE: &str = with_command!("shift-l");
pub const EXPAND: &str = with_command!("e");
pub const COPY_LIST: &str = with_command!("shift-c");
/// In the order the header shows the periods.
pub const PERIODS: [&str; 7] = [
    with_command!("1"),
    with_command!("2"),
    with_command!("3"),
    with_command!("4"),
    with_command!("5"),
    with_command!("6"),
    with_command!("7"),
];

/// After the kit, so the arrows of a list win over the ones of its search.
pub(crate) fn init(cx: &mut App) {
    let typing = Some("Choosing > Input");
    cx.bind_keys([
        KeyBinding::new(COMMANDS, OpenCommands, None),
        KeyBinding::new(REFRESH, Refresh, None),
        KeyBinding::new(REPOS, ChooseRepos, None),
        KeyBinding::new(THEME, ChangeTheme, None),
        KeyBinding::new(LANGUAGE, ChangeLanguage, None),
        KeyBinding::new(EXPAND, Expand, None),
        KeyBinding::new(COPY_LIST, CopyList, None),
        KeyBinding::new(PERIODS[0], SinceVisit, None),
        KeyBinding::new(PERIODS[1], SinceToday, None),
        KeyBinding::new(PERIODS[2], SinceDay, None),
        KeyBinding::new(PERIODS[3], SinceThisWeek, None),
        KeyBinding::new(PERIODS[4], SinceLastWeek, None),
        KeyBinding::new(PERIODS[5], SinceThisMonth, None),
        KeyBinding::new(PERIODS[6], SinceLastMonth, None),
        KeyBinding::new("up", Up, typing),
        KeyBinding::new("down", Down, typing),
    ]);
}

/// The shortcut as this system writes it: "⌘K" on a Mac, "Ctrl+K" elsewhere.
pub(crate) fn written(keys: &'static str) -> SharedString {
    // The sign of Escape is in few fonts, and its short name is on every keyboard.
    if keys == "escape" {
        return "Esc".into();
    }
    Keystroke::parse(keys).map(|keys| Kbd::format(&keys)).unwrap_or_default().into()
}
