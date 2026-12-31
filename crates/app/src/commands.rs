//! The list that reaches everything the window does, from the keyboard.
use crate::{
    dashboard::{Dashboard, Selected},
    icons::Icon,
    keys::*,
    online::Access,
    theme::{control, ease, icon, motion, radius, text},
    ui,
    updates::{CheckForUpdates, can_check},
};
use atalaya_core::{Column, Since, View};
use gpui_kit::{
    base::TestSupportExt as _,
    component::input::{Input, InputEvent, InputState},
    prelude::*,
    *,
};
use std::ops::Range;

const MOST_ROWS: usize = 9;
/// Room for the longest shortcut, so the words before it line up.
const KEYS_W: f32 = if cfg!(target_os = "macos") { 44. } else { 92. };

pub(crate) struct Commands {
    search: Entity<InputState>,
    found: Vec<Command>,
    /// The one Enter runs.
    at: usize,
    list: UniformListScrollHandle,
    _typed: Subscription,
}

#[derive(Clone)]
struct Command {
    text: SharedString,
    /// What it is one of: a period, a space, a repo.
    kind: &'static str,
    keys: Option<&'static str>,
    /// Already what the window shows.
    on: bool,
    run: Run,
}

#[derive(Clone)]
enum Run {
    Refresh,
    Repos,
    Notifications,
    Theme,
    Language,
    Expand,
    CopyList,
    Updates,
    Since(Since),
    Space(usize),
    Repo(Option<SharedString>),
    View(View),
}

/// Without accents or capitals, so "accion" finds "Acción".
fn plain(text: &str) -> String {
    let plain = |c: char| match c {
        'á' => 'a',
        'é' => 'e',
        'í' => 'i',
        'ó' => 'o',
        'ú' | 'ü' => 'u',
        c => c,
    };
    text.to_lowercase().chars().map(plain).collect()
}

impl Dashboard {
    /// Everything the window does, as the user would look for it.
    fn all_commands(&self, cx: &App) -> Vec<Command> {
        let lang = self.clock.lang;
        let mut all = vec![];
        let mut add = |kind, text: SharedString, keys, on, run| {
            all.push(Command { text, kind, keys, on, run })
        };
        let action = lang.action();
        if let Some(online) = &self.online {
            add(action, lang.refresh().into(), Some(REFRESH), false, Run::Refresh);
            add(action, lang.choose_repos().into(), Some(REPOS), false, Run::Repos);
            add(
                action,
                lang.notifications().into(),
                None,
                online.settings.notifications,
                Run::Notifications,
            );
        }
        add(action, lang.change_theme().into(), Some(THEME), false, Run::Theme);
        let language = format!("{}: {}", lang.language(), lang.other().name());
        add(action, language.into(), Some(LANGUAGE), false, Run::Language);
        let size = if self.big { lang.shrink() } else { lang.expand() };
        add(action, size.into(), Some(EXPAND), false, Run::Expand);
        add(action, lang.copy_list().into(), Some(COPY_LIST), false, Run::CopyList);
        if can_check(cx) {
            add(action, lang.check_updates().into(), None, false, Run::Updates);
        }
        for (i, since) in Since::ALL.into_iter().enumerate() {
            let (name, on) = (self.clock.named(since), since == self.since);
            add(lang.period(), name.into(), Some(PERIODS[i]), on, Run::Since(since));
        }
        for (i, space) in self.snapshot.spaces.iter().enumerate() {
            add(lang.space(), self.space_name(space), None, i == self.space, Run::Space(i));
        }
        for row in &self.frame.rows {
            let on = row.repo == self.selected.repo;
            add(lang.project(), row.name.clone(), None, on, Run::Repo(row.repo.clone()));
        }
        let mut tabs = vec![(View::Status, lang.status())];
        tabs.extend(Column::ALL.map(|c| (View::Column(c), lang.column(c))));
        tabs.extend([(View::Shared, lang.shared()), (View::History, lang.history())]);
        for (view, name) in tabs {
            add(lang.tab(), name.into(), None, view == self.selected.view, Run::View(view));
        }
        all
    }

    pub(crate) fn toggle_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.commands.is_some() {
            return self.close_commands(window, cx);
        }
        if self.zoom.is_some() {
            return;
        }
        if self.picker.is_some() {
            self.close_picker(window, cx);
        }
        self.close_menu();
        let hint = self.clock.lang.search_commands();
        let search = cx.new(|cx| {
            let mut search = InputState::new(window, cx);
            search.set_placeholder(hint, window, cx);
            search
        });
        search.update(cx, |search, cx| search.focus(window, cx));
        let typed =
            cx.subscribe_in(
                &search,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.find_commands(cx),
                    InputEvent::PressEnter { .. } => this.run_chosen(window, cx),
                    _ => {}
                },
            );
        let list = UniformListScrollHandle::new();
        self.commands = Some(Commands { search, found: vec![], at: 0, list, _typed: typed });
        self.find_commands(cx);
    }

    pub(crate) fn close_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commands = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn find_commands(&mut self, cx: &mut Context<Self>) {
        let Some(commands) = &self.commands else { return };
        let lang = self.clock.lang;
        let sought = plain(commands.search.read(cx).value().trim());
        let matches = |command: &Command| {
            // The last visit is listed by its moment, and also found by its name.
            let name = match command.run {
                Run::Since(since) => lang.since(since),
                _ => "",
            };
            let full = plain(&format!("{} {} {name}", command.kind, command.text));
            sought.split_whitespace().all(|word| full.contains(word))
        };
        let found = self.all_commands(cx).into_iter().filter(matches).collect();
        if let Some(commands) = &mut self.commands {
            (commands.found, commands.at) = (found, 0);
            commands.list = UniformListScrollHandle::new();
        }
        cx.notify();
    }

    /// The arrows, in whichever list is open under a search.
    fn step_choice(&mut self, by: isize, cx: &mut Context<Self>) {
        let next = |at: usize, of: usize| (at as isize + by).rem_euclid(of as isize) as usize;
        if let Some(commands) = self.commands.as_mut().filter(|c| !c.found.is_empty()) {
            commands.at = next(commands.at, commands.found.len());
            commands.list.scroll_to_item(commands.at, ScrollStrategy::Nearest);
        } else if self.commands.is_none() {
            self.step_pick(by, cx);
        }
        cx.notify();
    }

    fn run_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.commands.as_ref().and_then(|c| c.found.get(c.at));
        if let Some(run) = chosen.map(|command| command.run.clone()) {
            self.run(run, window, cx);
        }
    }

    /// By its shortcut or from the list, which it closes.
    fn run(&mut self, run: Run, window: &mut Window, cx: &mut Context<Self>) {
        // Nothing changes out of sight, behind a picture.
        if self.zoom.is_some()
            && matches!(run, Run::Repos | Run::Expand | Run::CopyList | Run::Since(_))
        {
            return;
        }
        if self.commands.is_some() {
            self.close_commands(window, cx);
        }
        match run {
            Run::Refresh => self.refresh(window, cx),
            Run::Repos if self.picker.is_some() => {}
            Run::Repos => self.open_picker(None, window, cx),
            Run::Notifications => self.toggle_notifications(cx),
            Run::Theme => self.toggle_theme(window, cx),
            Run::Language => self.change_language(window, cx),
            Run::Expand => self.expand(window, cx),
            Run::CopyList => self.copy_list(cx),
            Run::Updates => window.dispatch_action(Box::new(CheckForUpdates), cx),
            Run::Since(since) => self.set_since(since, window, cx),
            Run::Space(space) => self.open_space(space, window, cx),
            Run::Repo(repo) => self.select(Selected { repo, view: View::Status }, window, cx),
            Run::View(view) => {
                let repo = self.selected.repo.clone();
                self.select(Selected { repo, view }, window, cx)
            }
        }
    }

    /// What GitHub has now, or the way to connect when it is closed.
    pub(crate) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.online.as_ref().map(|online| matches!(online.access, Access::Closed(_))) {
            Some(true) => self.show_connect(cx),
            Some(false) => self.sync(window, cx),
            None => {}
        }
    }

    /// The shortcuts of the window, which the menu of macOS and the list of commands share.
    pub(crate) fn with_shortcuts(&self, d: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        fn on<A: Action>(d: Stateful<Div>, run: Run, cx: &mut Context<Dashboard>) -> Stateful<Div> {
            d.on_action(
                cx.listener(move |this, _: &A, window, cx| this.run(run.clone(), window, cx)),
            )
        }
        let d = on::<SinceVisit>(d, Run::Since(Since::LastVisit), cx);
        let d = on::<SinceToday>(d, Run::Since(Since::Today), cx);
        let d = on::<SinceDay>(d, Run::Since(Since::Day), cx);
        let d = on::<SinceThisWeek>(d, Run::Since(Since::ThisWeek), cx);
        let d = on::<SinceLastWeek>(d, Run::Since(Since::LastWeek), cx);
        let d = on::<SinceThisMonth>(d, Run::Since(Since::ThisMonth), cx);
        let d = on::<SinceLastMonth>(d, Run::Since(Since::LastMonth), cx);
        let d = on::<ChangeTheme>(d, Run::Theme, cx);
        let d = on::<ChangeLanguage>(d, Run::Language, cx);
        let d = on::<Expand>(d, Run::Expand, cx);
        let d = on::<CopyList>(d, Run::CopyList, cx);
        d.on_action(
            cx.listener(|this, _: &OpenCommands, window, cx| this.toggle_commands(window, cx)),
        )
        .on_action(cx.listener(|this, _: &Up, _, cx| this.step_choice(-1, cx)))
        .on_action(cx.listener(|this, _: &Down, _, cx| this.step_choice(1, cx)))
        // A board read from a file has nothing to ask GitHub.
        .when(self.online.is_some(), |d| {
            let d = on::<Refresh>(d, Run::Refresh, cx);
            let d = on::<ChooseRepos>(d, Run::Repos, cx);
            on::<ToggleNotifications>(d, Run::Notifications, cx)
        })
    }

    pub(crate) fn commands_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (p, lang) = (self.palette, self.clock.lang);
        let commands = self.commands.as_ref()?;
        let rows = uniform_list(
            "commands-list",
            commands.found.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                range.filter_map(|n| this.command_row(n, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&commands.list)
        .h(px(commands.found.len().min(MOST_ROWS) as f32 * control::ROW));
        let search = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .mb(px(6.))
            .px(px(12.))
            .rounded(px(radius::SM))
            .bg(p.soft)
            .child(Icon::Search.draw(icon::MD, p.mid))
            .child(div().flex_1().child(
                Input::new(&commands.search).appearance(false).aria_label(lang.search_commands()),
            ))
            .child(ui::keys(p, "escape"));
        let list = ui::overlay(p)
            .w(px(560.))
            .key_context(CHOOSING)
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_commands(window, cx)))
            .child(search)
            .child(match commands.found.is_empty() {
                true => {
                    div().p(px(12.)).text_color(p.mid).child(lang.no_commands()).into_any_element()
                }
                false => rows.into_any_element(),
            });
        // Over the window, which stays in sight but no longer answers the pointer.
        let veil = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(96.))
            .bg(p.bg.opacity(0.5))
            .occlude()
            .child(ui::arrive(list, "commands-in", (0., -6.)))
            .with_animation("commands-veil", ease(motion::FAST), |d, t| d.opacity(t));
        Some(deferred(veil).with_priority(3).into_any_element())
    }

    fn command_row(&self, n: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let commands = self.commands.as_ref()?;
        let command = commands.found.get(n)?;
        let lit = n == commands.at;
        let row = div()
            .id(("command", n))
            .role(Role::MenuItem)
            .aria_label(format!("{}, {}", command.text, command.kind))
            .aria_selected(lit)
            .w_full()
            .h(px(control::ROW))
            .flex()
            .items_center()
            .gap(px(control::PAD))
            .px(px(control::PAD))
            .rounded(px(radius::SM))
            .cursor_pointer()
            .when(lit, |d| d.bg(p.soft))
            .child(div().min_w_0().truncate().child(command.text.clone()))
            .when(command.on, |d| d.child(Icon::Tick.draw(icon::SM, p.mid)))
            .child(div().flex_1())
            .child(div().flex_none().text_size(px(text::SM)).text_color(p.mid).child(command.kind))
            .child(
                div()
                    .flex_none()
                    .min_w(px(KEYS_W))
                    .flex()
                    .justify_end()
                    .children(command.keys.map(|keys| ui::keys(p, keys))),
            )
            // One line is lit, whether the pointer or the arrows reached it.
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if let Some(commands) = this.commands.as_mut().filter(|c| c.at != n) {
                    commands.at = n;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(commands) = &mut this.commands {
                    commands.at = n;
                }
                this.run_chosen(window, cx)
            }));
        Some(row.test_support().into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::Run;
    use crate::{Assets, Dashboard, Library, keys, menu};
    use atalaya_core::{Lang, Snapshot, Space};
    use atalaya_github::{Door, Fault, Home, Own, Pick, Source};
    use gpui_kit::{
        AppContext, TestAppContext, VisualTestContext, component::TitleBar, open_window,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct StubDoor;
    impl Door for StubDoor {
        fn open(&self) -> Result<Arc<dyn Source>, Fault> {
            Err(Fault::Offline)
        }
        fn log_in(&self, _: &dyn Fn(String)) -> Result<(), Fault> {
            Err(Fault::Offline)
        }
        fn updated(&self) -> Result<(), Fault> {
            Ok(())
        }
    }

    fn temp_home(tag: &str) -> Home {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "atalaya-cmd-test-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Home { folder: dir }
    }

    #[gpui_kit::test]
    async fn notifications_command_is_live_only_and_tracks_on_state(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            menu::init(cx);
        });
        let _ = Assets;

        // Offline/file board hides Notifications.
        let file_snap = Snapshot {
            now: 100,
            last_visit: 50,
            spaces: vec![Space { name: "Personal".into(), owner: "ana".into(), repos: vec![] }],
        };
        let file_home = temp_home("file");
        let file_lib = Library::beside(&file_home.folder.join("board.json"));
        let opening = cx.update(|cx| {
            open_window(TitleBar::window_options(), cx, move |window, cx| {
                cx.new(|cx| Dashboard::new(file_snap, file_lib, Lang::En, false, window, cx))
            })
        });
        cx.run_until_parked();
        let (handle, view) = opening.await.unwrap();
        let has_on_file = handle
            .update(cx, |_, _, cx| {
                view.read(cx).all_commands(cx).iter().any(|c| matches!(c.run, Run::Notifications))
            })
            .unwrap();
        assert!(!has_on_file);
        std::fs::remove_dir_all(&file_home.folder).ok();

        // Live board shows Notifications with on == settings.notifications.
        let live_home = temp_home("live");
        let store = live_home.store("ana").unwrap();
        store
            .save_own(&Own {
                picks: vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }],
                ..Own::default()
            })
            .unwrap();
        let folder = live_home.folder.clone();
        let opening = cx.update(|cx| {
            open_window(TitleBar::window_options(), cx, move |window, cx| {
                cx.new(|cx| Dashboard::online(live_home, Arc::new(StubDoor), Lang::En, window, cx))
            })
        });
        cx.run_until_parked();
        let (handle, view) = opening.await.unwrap();
        let mut vcx = VisualTestContext::from_window(handle, cx);
        let initial_on = vcx.update(|_, cx| {
            view.read(cx)
                .all_commands(cx)
                .into_iter()
                .find(|c| matches!(c.run, Run::Notifications))
                .map(|c| (c.text.to_string(), c.on))
        });
        assert_eq!(initial_on, Some(("Notifications".into(), false)));
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| this.toggle_notifications(cx));
            let _ = window;
        });
        let toggled_on = vcx.update(|_, cx| {
            view.read(cx)
                .all_commands(cx)
                .into_iter()
                .find(|c| matches!(c.run, Run::Notifications))
                .map(|c| c.on)
        });
        assert_eq!(toggled_on, Some(true));
        let _ = keys::COMMANDS;
        std::fs::remove_dir_all(&folder).ok();
    }
}
