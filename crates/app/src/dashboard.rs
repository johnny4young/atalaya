use crate::{
    columns::{BoardColumn, COUNT as COLUMN_COUNT, Columns, drop_order, last_visible},
    commands::Commands,
    frame::{Cell, Frame, Input, Live, Mark, Row, slot},
    help::{self, Help},
    icons::Icon,
    keys,
    library::Library,
    online::Online,
    palette::Palette,
    picker::Picker,
    reading::{Reading, view_of},
    stall::{self, Waiting},
    theme::{FONT, control, curve, ease, icon, motion, radius, text},
    ui::{self, On, Pressable, Track},
    zoom::Zoom,
};
use atalaya_core::{Clock, Column, Lang, Line, Period, Since, Snapshot, Sort, Space, View};
use gpui_kit::{
    base::TestSupportExt as _,
    component::{Theme, ThemeMode, TitleBar, tooltip::Tooltip},
    prelude::*,
    *,
};
use std::{
    collections::HashSet,
    rc::Rc,
    time::{Duration, Instant},
};

const HEAD: f32 = 50.;
const MARGIN: f32 = 24.;
const INSET: f32 = 10.;
pub(crate) const HEADER: f32 = 56.;
/// The strip between board and panel, which drags their border.
const SPLIT: f32 = 14.;
/// Long enough not to pop up while the pointer only crosses the board.
const HELP_AFTER: Duration = Duration::from_millis(350);
/// The least the panel keeps: its header and three lines.
const PANEL_MIN: f32 = 170.;
/// Window width from which every period fits in the header; below it they go in a menu.
const ALL_PERIODS: f32 = 1380.;
/// What a new version takes from them.
const VERSION: f32 = 140.;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Menu {
    Spaces,
    Periods,
    Repos,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Selected {
    pub repo: Option<SharedString>,
    pub view: View,
}

impl Selected {
    pub fn home() -> Self {
        Self { repo: None, view: View::Status }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum ColumnDrag {
    Pending { column: BoardColumn, start_x: f32 },
    Active { column: BoardColumn, pointer_x: f32 },
    Cancelled,
}

pub struct Dashboard {
    pub(crate) snapshot: Snapshot,
    pub(crate) clock: Clock,
    pub(crate) space: usize,
    pub(crate) since: Since,
    sort: Sort,
    reversed: bool,
    pub(crate) selected: Selected,
    /// Sections the user folded or unfolded against their default.
    pub(crate) flipped: HashSet<String>,
    pub(crate) lines: Rc<Vec<Line>>,
    pub(crate) list: UniformListScrollHandle,
    /// The colours on screen, which are between two themes while `fade` lasts.
    pub(crate) palette: Palette,
    /// The palette it is leaving, and since when.
    fade: Option<(Palette, Instant)>,
    /// Set once the user picks a theme; until then the system's is followed.
    dark: Option<bool>,
    periods: Track,
    /// Frames drawn so far, which tells a track whether it was on the last one.
    pub(crate) frames: u64,
    pub(crate) tabs: Track,
    pub(crate) strip: Track,
    pub(crate) frame: Frame,
    refresh: u64,
    slide_from: Option<[f32; 4]>,
    slide: u64,
    pub(crate) focus: FocusHandle,
    pub(crate) library: Library,
    pub(crate) reading: Option<Reading>,
    pub(crate) zoom: Option<Zoom>,
    /// The panel takes the whole window.
    pub(crate) big: bool,
    pub(crate) toast: Option<(&'static str, Task<()>)>,
    menu: Option<Menu>,
    /// The option the arrows reached, which Enter takes.
    menu_at: Option<usize>,
    /// The list a press outside just closed, and where it was.
    pub(crate) dismissed: Option<(Menu, Point<Pixels>)>,
    /// Height the user gave to the rows; until then it follows the window.
    split: Option<f32>,
    /// While the border is dragged, how far the pointer is from the height it sets.
    grab: Option<f32>,
    column_order: [BoardColumn; COLUMN_COUNT],
    column_drag: Option<ColumnDrag>,
    /// Collaborations of the period, in what is selected.
    pub(crate) shared: usize,
    pub(crate) pointed: bool,
    /// Repos the demo events happen in.
    pub(crate) actors: Option<Vec<usize>>,
    /// `None` over a board that is only read from a file.
    pub(crate) online: Option<Online>,
    pub(crate) picker: Option<Picker>,
    pub(crate) commands: Option<Commands>,
    /// The repos the list had the last time, to show something at once.
    pub(crate) listed: Option<Vec<atalaya_github::Listed>>,
    start: Instant,
    waiting: Waiting,
}

fn tabular() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

fn build(d: &Dashboard, before: Option<&Frame>, window: &Window) -> Frame {
    frame_of(
        &d.snapshot.spaces[d.space],
        &d.clock,
        d.clock.period(d.since),
        (d.sort, d.reversed),
        d.refresh,
        before,
        window,
    )
}

fn frame_of(
    space: &Space,
    clock: &Clock,
    period: Period,
    (sort, reversed): (Sort, bool),
    refresh: u64,
    before: Option<&Frame>,
    window: &Window,
) -> Frame {
    let measure = |text: &str, size: f32, weight: FontWeight| {
        if text.is_empty() {
            return 0.;
        }
        let font = Font { weight, features: tabular(), ..font(FONT) };
        let run = TextRun {
            len: text.len(),
            font,
            color: Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(text.to_string().into(), px(size), &[run], None);
        f32::from(line.width).ceil()
    };
    Frame::new(Input { space, clock, period, sort, reversed, refresh, before, measure: &measure })
}

impl Dashboard {
    pub fn new(
        mut snapshot: Snapshot,
        library: Library,
        lang: Lang,
        demo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        gpui_kit::component::set_locale(&lang.code().to_lowercase());
        crate::menu::write(lang, cx);
        if snapshot.spaces.is_empty() {
            snapshot.spaces.push(Space {
                name: "Personal".into(),
                owner: String::new(),
                repos: vec![],
            });
        }
        snapshot.gather();
        let clock = Clock::of(&snapshot, lang);
        let period = clock.period(Since::default());
        let frame =
            frame_of(&snapshot.spaces[0], &clock, period, (Sort::Status, false), 0, None, window);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // A text that is no longer on screen takes the keyboard with it.
        cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx)).detach();
        cx.observe_window_appearance(window, |this, window, cx| this.paint_theme(true, window, cx))
            .detach();
        let mut this = Self {
            snapshot,
            clock,
            space: 0,
            since: Since::default(),
            sort: Sort::Status,
            reversed: false,
            selected: Selected::home(),
            flipped: HashSet::new(),
            lines: Rc::default(),
            list: UniformListScrollHandle::new(),
            palette: Palette::new(false),
            fade: None,
            dark: None,
            periods: Track::default(),
            frames: 0,
            tabs: Track::default(),
            strip: Track::default(),
            frame,
            refresh: 0,
            slide_from: None,
            slide: 0,
            focus,
            library,
            reading: None,
            zoom: None,
            big: false,
            toast: None,
            menu: None,
            menu_at: None,
            dismissed: None,
            split: None,
            grab: None,
            column_order: BoardColumn::ALL,
            column_drag: None,
            shared: 0,
            pointed: false,
            actors: None,
            online: None,
            picker: None,
            commands: None,
            listed: None,
            start: Instant::now(),
            waiting: Waiting::default(),
        };
        this.relist();
        this.paint_theme(false, window, cx);
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.cancel_column_drag(cx);
            }
        })
        .detach();
        if demo {
            crate::demo::start(window, cx);
        }
        this
    }

    /// Notes in the log whenever the window stops answering.
    pub fn watch(&self, window: &Window, cx: &mut App) {
        if let Some(online) = &self.online {
            stall::watch(online.home.clone(), self.waiting.clone(), self.start, window, cx);
        }
    }

    pub(crate) fn restore(
        &mut self,
        dark: Option<bool>,
        split: Option<f32>,
        column_order: Option<&[String]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        (self.dark, self.split) = (dark, split);
        self.column_order = BoardColumn::normalize(column_order);
        self.paint_theme(false, window, cx);
    }

    /// Whether the press of this click already closed the list, which is all it had to do.
    pub(crate) fn just_closed(&mut self, menu: Menu, click: &ClickEvent) -> bool {
        let ClickEvent::Mouse(click) = click else { return false };
        self.dismissed.take() == Some((menu, click.down.position))
    }

    pub(crate) fn close_menu(&mut self) {
        (self.menu, self.menu_at) = (None, None);
    }

    pub(crate) fn cancel_column_drag(&mut self, cx: &mut Context<Self>) {
        if self.column_drag.take().is_some() {
            cx.notify();
        }
    }

    /// `fade` goes from the colours on screen to the new ones instead of jumping.
    fn paint_theme(&mut self, fade: bool, window: &mut Window, cx: &mut Context<Self>) {
        let system =
            matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let dark = self.dark.unwrap_or(system);
        let changes = fade && dark != self.palette.dark && !cx.reduce_motion();
        self.fade = changes.then(|| (self.palette, cx.background_executor().now()));
        self.palette = Palette::new(dark);
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        let theme = Theme::global_mut(cx);
        (theme.link, theme.link_hover) = (self.palette.run, self.palette.ink);
        (theme.border, theme.table_hover) = (self.palette.line, self.palette.soft);
        (theme.font_family, theme.font_size) = (FONT.into(), px(text::BASE));
        theme.radius = px(radius::SM);
        cx.notify();
    }

    pub(crate) fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.palette.dark;
        self.dark = Some(!now);
        self.keep(|s| s.dark = Some(!now));
        self.paint_theme(true, window, cx);
    }

    pub(crate) fn change_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clock.lang = self.clock.lang.other();
        let code = self.clock.lang.code().to_lowercase();
        self.keep(|s| s.lang = Some(code));
        gpui_kit::component::set_locale(&self.clock.lang.code().to_lowercase());
        crate::menu::write(self.clock.lang, cx);
        // Built from nothing: a translation is not a change in the data, so nothing animates.
        self.frame = build(self, None, window);
        self.slide_from = None;
        self.relist();
        cx.notify();
    }

    fn row_h(&self) -> f32 {
        if self.frame.rows.len() > 13 { 34. } else { 40. }
    }

    fn committed_columns(&self, window: &Window) -> Columns {
        let width = f32::from(window.viewport_size().width) - 2. * (MARGIN + INSET);
        Columns::fit(width, self.frame.room, &self.column_order)
    }

    fn display_order(&self, window: &Window) -> [BoardColumn; COLUMN_COUNT] {
        match self.column_drag {
            Some(ColumnDrag::Active { column, pointer_x }) => {
                let local_x = pointer_x - (MARGIN + INSET);
                drop_order(self.column_order, column, local_x, &self.committed_columns(window))
            }
            _ => self.column_order,
        }
    }

    fn columns(&self, window: &Window) -> Columns {
        let width = f32::from(window.viewport_size().width) - 2. * (MARGIN + INSET);
        Columns::fit(width, self.frame.room, &self.display_order(window))
    }

    fn place(&self, window: &Window) -> Option<[f32; 4]> {
        let row = self.frame.row_of(self.selected.repo.as_deref())?;
        self.frame.place((row, self.selected.view), &self.columns(window), self.row_h())
    }

    fn slide_to_new_place(&mut self, before: Option<[f32; 4]>, window: &Window) {
        if before != self.place(window) {
            self.slide_from = before;
            self.slide += 1;
        }
    }

    pub(crate) fn relist(&mut self) {
        let repo = self.selected.repo.as_deref();
        let space = &self.snapshot.spaces[self.space];
        let (view, since) = (self.selected.view, self.since);
        let lines = atalaya_core::lines(space, repo, view, since, &self.clock, &self.flipped);
        self.shared = space.shared(repo, self.clock.period(since));
        self.lines = Rc::new(lines);
    }

    /// Works the board out again after data, order or period changed.
    pub(crate) fn update_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.place(window);
        self.refresh += 1;
        self.frame = build(self, Some(&self.frame), window);
        self.slide_to_new_place(before, window);
        self.relist();
        cx.notify();
    }

    pub(crate) fn select(&mut self, to: Selected, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            self.close_item(window, cx);
        }
        if self.selected == to {
            return;
        }
        let before = self.place(window);
        self.selected = to;
        self.slide_to_new_place(before, window);
        self.list = UniformListScrollHandle::new();
        self.relist();
        cx.notify();
    }

    fn sort_by(&mut self, sort: Sort, window: &mut Window, cx: &mut Context<Self>) {
        self.reversed = self.sort == sort && !self.reversed;
        self.sort = sort;
        self.update_board(window, cx);
    }

    pub(crate) fn set_since(&mut self, since: Since, window: &mut Window, cx: &mut Context<Self>) {
        self.since = since;
        self.close_menu();
        self.list = UniformListScrollHandle::new();
        self.update_board(window, cx);
    }

    pub(crate) fn open_space(&mut self, space: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_item(window, cx);
        self.close_menu();
        self.space = space;
        self.selected = Selected::home();
        self.frame = build(self, None, window);
        self.slide_from = None;
        self.list = UniformListScrollHandle::new();
        self.relist();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let held = event.keystroke.modifiers;
        if held.platform || held.control || held.alt {
            return;
        }
        if key == "escape" && self.column_drag.is_some() {
            self.column_drag = Some(ColumnDrag::Cancelled);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.zoom.is_some() {
            cx.stop_propagation();
            return self.picture_key(key, window, cx);
        }
        if self.commands.is_some() || self.picker.is_some() {
            // The rest is what the user types in its search.
            match (key, self.commands.is_some()) {
                ("escape", true) => self.close_commands(window, cx),
                ("escape", false) => self.close_picker(window, cx),
                _ => {}
            }
            return;
        }
        if let Some(menu) = self.menu {
            cx.stop_propagation();
            return self.menu_key(menu, key, window, cx);
        }
        if key == "escape" && self.hide_connect(cx) {
            return;
        }
        if key == "f" {
            return self.expand(window, cx);
        }
        if self.reading.is_some() {
            cx.stop_propagation();
            return self.reading_key(key, window, cx);
        }
        let step = match key {
            "enter" => return self.open_first(window, cx),
            "escape" => return self.select(Selected::home(), window, cx),
            "up" => (0, -1),
            "down" => (0, 1),
            "left" => (-1, 0),
            "right" => (1, 0),
            _ => return,
        };
        cx.stop_propagation();
        let views: Vec<View> = self.column_order.iter().filter_map(|c| c.view()).collect();
        let Some(row) = self.frame.row_of(self.selected.repo.as_deref()) else { return };
        let column = views
            .iter()
            .position(|v| *v == self.selected.view)
            .unwrap_or_else(|| views.iter().position(|v| *v == View::Status).unwrap_or(0));
        let (mut row, mut column) = (row as i32, column as i32);
        loop {
            (column, row) = (column + step.0, row + step.1);
            let (Ok(r), Ok(c)) = (usize::try_from(row), usize::try_from(column)) else { return };
            let (Some(line), Some(&view)) = (self.frame.rows.get(r), views.get(c)) else { return };
            // Zeros open nothing, so the arrows step over them.
            let opens = !matches!(view, View::Column(c) if line.cells[slot(c)].count == 0);
            if opens {
                let to = Selected { repo: line.repo.clone(), view };
                return self.select(to, window, cx);
            }
        }
    }

    pub(crate) fn space_name(&self, space: &Space) -> SharedString {
        if space.is_all() { self.clock.lang.all().into() } else { space.name.clone().into() }
    }

    /// The arrows walk an open list from the option in use, and Enter takes the one they reach.
    fn menu_key(&mut self, menu: Menu, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (count, now) = match menu {
            Menu::Spaces => (self.snapshot.spaces.len(), self.space),
            Menu::Periods => {
                (Since::ALL.len(), Since::ALL.iter().position(|s| *s == self.since).unwrap_or(0))
            }
            Menu::Repos => return,
        };
        let by = match (key, self.menu_at) {
            ("escape", _) => {
                self.close_menu();
                return cx.notify();
            }
            ("enter", Some(at)) if menu == Menu::Spaces => return self.open_space(at, window, cx),
            ("enter", Some(at)) => return self.set_since(Since::ALL[at], window, cx),
            ("down", _) => 1,
            ("up", _) => -1,
            _ => return,
        };
        let next = |at: usize| (at as isize + by).rem_euclid(count as isize) as usize;
        self.menu_at = Some(self.menu_at.map_or(now, next));
        cx.notify();
    }

    /// Whether the header has room for the periods, which need no menu then.
    fn shows_periods(&self, window: &Window) -> bool {
        let taken = if self.has_news() { VERSION } else { 0. };
        f32::from(window.viewport_size().width) >= ALL_PERIODS + taken
    }

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let lang = self.clock.lang;
        let space = &self.snapshot.spaces[self.space];
        let version = self.new_version(cx);
        let wide = self.shows_periods(window);
        let named = |since: Since| SharedString::from(self.clock.named(since));
        let keys_of =
            |since: Since| keys::PERIODS[Since::ALL.iter().position(|s| *s == since).unwrap_or(0)];
        let hint = |d: Stateful<Div>, since: Since| match since {
            Since::LastVisit => d.tooltip(ui::tip_keys(p, lang.last_visit(), keys_of(since))),
            _ => d.tooltip(ui::tip_keys(p, "", keys_of(since))),
        };
        let spaces = self.snapshot.spaces.iter().enumerate().map(|(i, s)| {
            let open = cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                this.open_space(i, window, cx)
            });
            self.option(("space", i), self.space_name(s), i == self.space).on_click(open)
        });
        let spaces = (self.menu == Some(Menu::Spaces)).then(|| spaces.collect::<Vec<_>>());
        let spaces = spaces.map(|options| self.menu(options, cx).left_0());
        let periods = Since::ALL.into_iter().enumerate().map(|(i, since)| {
            let on = since == self.since;
            let set = cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                this.set_since(since, window, cx)
            });
            if !wide {
                let option = self.option(("since", i), named(since), on);
                return option.child(ui::keys(p, keys_of(since))).on_click(set);
            }
            let rides = self.periods.holds(i);
            hint(ui::segment(p, ("since", i), named(since), on, On::Ground, rides), since)
                .role(Role::Button)
                .child(named(since))
                .on_click(set)
        });
        let periods: Vec<_> = periods.collect();
        let periods = if wide {
            let chosen = Since::ALL.into_iter().position(|since| since == self.since);
            let row = self.periods.row(p, On::Ground, chosen, self.frames).gap(px(2.));
            row.children(periods.into_iter().map(|d| d.test_support()))
        } else {
            let open = self.menu == Some(Menu::Periods);
            let label = format!("{}: {}", lang.period(), named(self.since));
            div()
                .relative()
                .child(
                    self.opener("periods", label, named(self.since), Menu::Periods, cx)
                        .test_support(),
                )
                .children(open.then(|| self.menu(periods, cx).right_0()))
        };
        let language = format!("{}: {}", lang.language(), lang.name());
        TitleBar::new()
            .h(px(HEADER))
            .bg(p.bg)
            .border_0()
            .child(
                div()
                    .relative()
                    .child(
                        self.opener(
                            "spaces",
                            format!("{}: {}", lang.space(), self.space_name(space)),
                            self.space_name(space),
                            Menu::Spaces,
                            cx,
                        )
                        .text_size(px(text::LG))
                        .test_support(),
                    )
                    .children(spaces),
            )
            .child(self.repos_button(cx))
            .child(div().flex_1())
            .child(periods)
            .children(version.map(|d| div().ml(px(8.)).child(d)))
            .children(self.freshness(cx).map(|d| div().ml(px(8.)).child(d)))
            .child(
                ui::icon_button(
                    p,
                    "commands",
                    lang.commands(),
                    Icon::Search,
                    On::Ground,
                    true,
                    Some(keys::COMMANDS),
                )
                .ml(px(8.))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_commands(window, cx)))
                .test_support(),
            )
            .child(
                ui::button(p, "language", language.clone(), On::Ground)
                    .text_size(px(text::SM))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(lang.code())
                    .tooltip(ui::tip_keys(p, language, keys::LANGUAGE))
                    .on_click(cx.listener(|this, _, window, cx| this.change_language(window, cx)))
                    .test_support(),
            )
            .child(
                ui::icon_button(
                    p,
                    "theme",
                    lang.change_theme(),
                    Icon::Theme,
                    On::Ground,
                    true,
                    Some(keys::THEME),
                )
                .mr(px(MARGIN - 8.))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_theme(window, cx)))
                .test_support(),
            )
    }

    fn opener(
        &self,
        id: &'static str,
        label: String,
        text: SharedString,
        menu: Menu,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        ui::button(p, id, label, On::Ground)
            .aria_expanded(self.menu == Some(menu))
            .px(px(control::PAD))
            .font_weight(FontWeight::SEMIBOLD)
            .child(text)
            .child(Icon::Open.draw(icon::SM, p.mid))
            .on_click(cx.listener(move |this, click, _, cx| {
                let close = this.just_closed(menu, click) || this.menu == Some(menu);
                (this.menu, this.menu_at) = (if close { None } else { Some(menu) }, None);
                cx.notify()
            }))
    }

    fn option(&self, id: (&'static str, usize), text: SharedString, on: bool) -> Stateful<Div> {
        let p = self.palette;
        ui::option(p, id, text, on).when(self.menu_at == Some(id.1), |d| d.bg(p.soft))
    }

    fn menu(&self, options: Vec<Stateful<Div>>, cx: &mut Context<Self>) -> Div {
        let list = ui::overlay(self.palette)
            .min_w(px(210.))
            .on_mouse_down_out(cx.listener(|this, press: &MouseDownEvent, _, cx| {
                this.dismissed = this.menu.take().map(|menu| (menu, press.position));
                cx.notify()
            }))
            .children(options.into_iter().map(|o| o.test_support()));
        let opened = self.menu.map_or(0, |menu| menu as usize);
        div().absolute().top(px(38.)).child(deferred(ui::arrive(list, ("menu", opened), (0., -4.))))
    }

    /// Height of the visible rows: what the user chose, or half the window when nothing was.
    fn rows_h(&self, window: &Window) -> f32 {
        let row_h = self.row_h();
        let body = self.frame.rows.len() as f32 * row_h;
        let height = f32::from(window.viewport_size().height);
        let most = height - HEADER - HEAD - 4. - SPLIT - 20. - PANEL_MIN;
        let wanted = self.split.unwrap_or_else(|| {
            // Ends on half a row when it does not fit, so it is plain that there is more below.
            (((height * 0.52 - HEAD) / row_h - 0.5).floor() + 0.5) * row_h
        });
        wanted.clamp(2. * row_h, most.max(2. * row_h)).min(body)
    }

    /// Drags the border between board and panel; a double click gives it back to the window.
    fn splitter(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let on = self.grab.is_some();
        div()
            .id("split")
            .group("split")
            .role(Role::Splitter)
            .aria_label(self.clock.lang.resize())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(px(SPLIT))
            .cursor(CursorStyle::ResizeRow)
            .child(
                div()
                    .w(px(44.))
                    .h(px(4.))
                    .rounded(px(2.))
                    .bg(if on { p.mid } else { p.line })
                    .group_hover("split", |d| d.bg(p.mid)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    if e.click_count == 2 {
                        this.split = None;
                        this.keep(|s| s.split = None);
                    } else {
                        this.grab = Some(f32::from(e.position.y) - this.rows_h(window));
                    }
                    cx.notify()
                }),
            )
            .test_support()
    }

    /// Covers the window during a drag, so nothing else reacts and the cursor stays.
    fn dragging(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(grab) = self.grab {
            let cover = div()
                .id("dragging")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .cursor(CursorStyle::ResizeRow)
                .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, window, cx| {
                    if e.pressed_button == Some(MouseButton::Left) {
                        this.split = Some(f32::from(e.position.y) - grab);
                        // Kept inside its limits, so the border follows as soon as it turns back.
                        this.split = Some(this.rows_h(window));
                    } else {
                        // Released outside the window.
                        this.drop_border(cx);
                    }
                    cx.notify()
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.drop_border(cx)));
            return Some(deferred(cover).with_priority(4).into_any_element());
        }
        let cursor = match self.column_drag {
            Some(ColumnDrag::Active { .. }) => CursorStyle::ClosedHand,
            Some(ColumnDrag::Cancelled) => CursorStyle::Arrow,
            _ => return None,
        };
        let cover = div()
            .id("column-dragging")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .cursor(cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.cancel_column_drag(cx)),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    if let Some(ColumnDrag::Active { column, .. }) = this.column_drag {
                        this.column_drag =
                            Some(ColumnDrag::Active { column, pointer_x: f32::from(e.position.x) });
                        cx.notify();
                    }
                } else {
                    // Released outside the window, or cleared after Escape.
                    this.column_drag = None;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.finish_column_drag(window, cx)),
            );
        Some(deferred(cover).with_priority(4).into_any_element())
    }

    fn finish_column_drag(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(ColumnDrag::Active { column, pointer_x }) = self.column_drag.take() {
            let local_x = pointer_x - (MARGIN + INSET);
            let next =
                drop_order(self.column_order, column, local_x, &self.committed_columns(window));
            if next != self.column_order {
                self.column_order = next;
                self.slide_from = None;
                let ids: Vec<String> = next.into_iter().map(|c| c.id().to_string()).collect();
                self.keep(|s| s.column_order = Some(ids));
            }
        }
        cx.notify();
    }

    fn drop_border(&mut self, cx: &mut Context<Self>) {
        self.grab = None;
        let split = self.split;
        self.keep(|s| s.split = split);
        cx.notify()
    }

    fn board(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let row_h = self.row_h();
        let order = self.display_order(window);
        let columns = self.columns(window);
        let body_h = self.frame.rows.len() as f32 * row_h;
        ui::surface(p)
            .id("board")
            .role(Role::Table)
            .aria_label(self.clock.lang.projects())
            .flex_none()
            .px(px(INSET))
            .pb(px(4.))
            .on_hover(cx.listener(|this, over, _, _| this.pointed = *over))
            .child(self.titles(&order, &columns, cx))
            .child(
                div().id("rows").h(px(self.rows_h(window))).overflow_y_scroll().child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(body_h))
                        .child(div().absolute().top_0().left_0().right_0().h(px(row_h)).bg(p.soft))
                        .children(self.selection(window))
                        .children(
                            self.frame
                                .rows
                                .iter()
                                .enumerate()
                                .map(|(i, row)| self.row(i, row, &order, &columns, cx)),
                        ),
                ),
            )
    }

    fn titles(
        &self,
        order: &[BoardColumn; COLUMN_COUNT],
        columns: &Columns,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette;
        let lang = self.clock.lang;
        let last = last_visible(order, columns.shows_last_commit);
        let visible = order
            .iter()
            .copied()
            .filter(|&col| columns.shows_last_commit || col != BoardColumn::LastCommit);
        div().relative().h(px(HEAD)).children(self.subtitles(order, columns)).children(visible.map(
            |col| {
                let sort = col.sort();
                let title = match col {
                    BoardColumn::Project => lang.project(),
                    BoardColumn::Status => lang.status(),
                    BoardColumn::LastCommit => lang.last_commit(),
                    _ => match sort {
                        Sort::Column(c) => lang.column(c),
                        _ => unreachable!(),
                    },
                };
                let on = self.sort == sort;
                let dragged = matches!(
                    self.column_drag,
                    Some(ColumnDrag::Active { column, .. }) if column == col
                );
                let arrow = if self.reversed { Icon::Up } else { Icon::Down };
                let dashboard = cx.entity().downgrade();
                div()
                    .absolute()
                    .top(px(4.))
                    .left(px(columns.x(col)))
                    .w(px(columns.w(col)))
                    .flex()
                    .when(col == BoardColumn::LastCommit && col == last, |d| d.justify_end())
                    .child(
                        div()
                            .id(("sort", col.index()))
                            .role(Role::Button)
                            .aria_label(format!("{} {title}", lang.sort_by()))
                            .aria_selected(on)
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .h(px(control::SM))
                            .px(px(control::PAD))
                            .text_size(px(text::SM))
                            .text_color(if on || dragged { p.ink } else { p.mid })
                            .cursor_pointer()
                            .when(dragged, |d| {
                                d.rounded(px(radius::SM)).bg(p.soft).border_1().border_color(p.line)
                            })
                            .hover(|d| d.text_color(p.ink))
                            .active(|d| d.opacity(0.7))
                            .child(if col == BoardColumn::LastCommit { lang.last() } else { title })
                            .when(on, |d| d.child(arrow.draw(icon::SM, p.ink)))
                            .tooltip_show_delay(HELP_AFTER)
                            .tooltip(move |window, cx| {
                                help_card(&dashboard, window, cx, move |d| {
                                    Some(help::title(sort, d.since, &d.clock))
                                })
                            })
                            .when(col.is_movable(), |d| {
                                d.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, e: &MouseDownEvent, _, _| {
                                        this.column_drag = Some(ColumnDrag::Pending {
                                            column: col,
                                            start_x: f32::from(e.position.x),
                                        });
                                    }),
                                )
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if matches!(
                                    this.column_drag,
                                    None | Some(ColumnDrag::Pending { .. })
                                ) {
                                    this.column_drag = None;
                                    this.sort_by(sort, window, cx);
                                }
                            }))
                            .test_support(),
                    )
            },
        ))
    }

    fn small_title(&self) -> Div {
        div()
            .absolute()
            .top(px(28.))
            .flex()
            .whitespace_nowrap()
            .text_size(px(text::XS))
            .line_height(px(14.))
            .text_color(self.palette.mid)
    }

    /// What each part of a number cell is, over the numbers themselves.
    fn subtitles(&self, order: &[BoardColumn; COLUMN_COUNT], columns: &Columns) -> Vec<Div> {
        let lang = self.clock.lang;
        let widths = self.frame.widths(columns);
        let last = last_visible(order, columns.shows_last_commit);
        let part = |width: f32, text: &'static str| div().flex_none().w(px(width)).child(text);
        let one = |column: Column| {
            let i = slot(column);
            let board = BoardColumn::from_column(column);
            let moves = !matches!(column, Column::Commits | Column::Merged);
            // Over the number, or under the title when the number has no other parts.
            let first = part(widths.pill, lang.counts(column))
                .map(|d| if moves { d.flex().justify_end().pr(px(9.)) } else { d.pl(px(10.)) });
            let closes = moves && column != Column::Unreleased;
            let words = columns.shows_words;
            let trailing = match column {
                Column::Prs if words => Some(lang.standing()),
                Column::Unreleased if columns.shows_release => Some(lang.since_release()),
                _ => None,
            };
            self.small_title()
                .left(px(columns.x(board)))
                .child(first)
                .when(moves && words, |d| {
                    let opened = widths.opened[i];
                    d.child(part(opened, lang.opened_in_period()).ml(px(6.)))
                })
                .when(closes && words, |d| d.child(part(widths.closed[i], lang.closed_in_it())))
                .children(trailing.map(|text| div().ml(px(4.)).child(text)))
        };
        let mut all: Vec<_> = Column::ALL.into_iter().map(one).collect();
        if columns.shows_last_commit {
            let col = BoardColumn::LastCommit;
            let caption = self
                .small_title()
                .left(px(columns.x(col)))
                .w(px(columns.w(col)))
                .map(|d| {
                    if col == last {
                        d.justify_end().pr(px(10.))
                    } else {
                        d.justify_start().pl(px(10.))
                    }
                })
                .child(lang.commit());
            all.push(caption);
        }
        all
    }

    /// One box that slides between cells; the text of each cell sits above it.
    fn selection(&self, window: &Window) -> Option<AnyElement> {
        let to = self.place(window)?;
        let from = self.slide_from.unwrap_or(to);
        let shape = div().absolute().rounded(px(radius::SM)).bg(self.palette.ink);
        let place = move |d: Div, t: f32| {
            let at = |i: usize| px(from[i] + (to[i] - from[i]) * t);
            d.left(at(0)).top(at(1)).w(at(2)).h(at(3))
        };
        Some(if self.slide == 0 {
            place(shape, 1.).into_any_element()
        } else {
            shape
                .with_animation(("selection", self.slide), ease(motion::BASE), place)
                .into_any_element()
        })
    }

    fn row(
        &self,
        index: usize,
        row: &Row,
        order: &[BoardColumn; COLUMN_COUNT],
        columns: &Columns,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let row_h = self.row_h();
        let x = |col: BoardColumn| px(columns.x(col));
        let widths = self.frame.widths(columns);
        let last = last_visible(order, columns.shows_last_commit);
        // A zero of a repo that is still being read would be taken for an answer.
        let awaited = row.unread && self.is_reading(&row.name);
        // Said once for the row, however many of its numbers are on the way.
        let said = awaited.then(|| {
            div()
                .id(SharedString::from(format!("{}/awaited", row.name)))
                .role(Role::Status)
                .aria_label(format!("{}: {}", row.name, self.clock.lang.loading()))
                .absolute()
                .test_support()
        });
        let content = div()
            .id(SharedString::from(format!("row/{}", row.repo.as_deref().unwrap_or(""))))
            .role(Role::Row)
            .absolute()
            .left_0()
            .right_0()
            .h(px(row_h))
            .border_t_1()
            .border_color(p.line)
            .child(self.name(row, cx).left(x(BoardColumn::Project)).test_support())
            .child(
                self.status(row, columns.w(BoardColumn::Status), cx)
                    .left(x(BoardColumn::Status))
                    .test_support(),
            )
            .children(said)
            .children(Column::ALL.into_iter().enumerate().map(|(i, column)| {
                let cell = self.number(row, column, &row.cells[i], awaited, columns, cx);
                cell.left(x(BoardColumn::from_column(column))).test_support()
            }))
            .child(
                self.chips(row, cx).left(x(BoardColumn::Prs) + px(widths.cell(Column::Prs) + 4.)),
            )
            .when(columns.shows_release, |d| {
                let left = x(BoardColumn::Unreleased) + px(widths.cell(Column::Unreleased) + 4.);
                let tag = self.caption(row.release.clone()).left(left);
                d.child(tag.text_color(p.tone(row.release_tone)))
            })
            .when(columns.shows_last_commit, |d| {
                let col = BoardColumn::LastCommit;
                let caption =
                    self.caption(row.last_commit.clone()).left(x(col)).w(px(columns.w(col))).map(
                        |d| {
                            if col == last {
                                d.justify_end().pr(px(10.))
                            } else {
                                d.justify_start().pl(px(10.))
                            }
                        },
                    );
                d.child(caption)
            });
        let to = index as f32 * row_h;
        if row.moved == 0 {
            return content.top(px(to)).into_any_element();
        }
        let from = row.from as f32 * row_h;
        content
            // Opaque only while it travels: at rest the selection box shows through.
            .with_animation(("moved", row.moved), ease(motion::BASE), move |d, t| {
                d.top(px(from + (to - from) * t)).when(t < 1., |d| d.bg(p.card))
            })
            .into_any_element()
    }

    fn caption(&self, text: SharedString) -> Div {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .text_size(px(text::SM))
            .text_color(self.palette.mid)
            .child(text)
    }

    /// A clickable area of a row. The selected one takes the colour of the card.
    fn hit(
        &self,
        row: &Row,
        view: View,
        width: f32,
        height: f32,
        label: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let to = Selected { repo: row.repo.clone(), view };
        let on = self.selected == to;
        let top = (self.row_h() - height) / 2.;
        // The totals stand on a tinted row.
        let under = if row.repo.is_none() { On::Soft } else { On::Card };
        let plain = !on && !matches!(view, View::Column(_));
        div()
            .id(SharedString::from(format!("{}/{view:?}", row.repo.as_deref().unwrap_or(""))))
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(on)
            .absolute()
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .flex()
            .items_center()
            // A number answers the pointer in its pill.
            .map(|d| {
                if plain {
                    d.pressable(p, under)
                } else {
                    d.rounded(px(radius::SM)).cursor_pointer()
                }
            })
            .when(on, |d| d.text_color(p.card))
            .on_click(cx.listener(move |this, _, window, cx| {
                let to = if this.selected == to { Selected::home() } else { to.clone() };
                this.select(to, window, cx)
            }))
    }

    fn is_on(&self, row: &Row, view: View) -> bool {
        self.selected.view == view && self.selected.repo == row.repo
    }

    fn name(&self, row: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = format!("{}: {}", row.name, self.clock.lang.history());
        self.hit(row, View::History, row.name_w, self.row_h().min(40.) - 4., label, cx)
            .px(px(10.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(row.name.clone())
    }

    fn status(&self, row: &Row, room: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let on = self.is_on(row, View::Status);
        let label = format!("{}: {}", row.name, row.status.all());
        let room = room - 8.;
        let fit = row.status.fit(room);
        // When not even one fits, it keeps the room that is left.
        let (shown, width) = fit.unwrap_or((1, room));
        let rest = row.status.rest[shown - 1].clone();
        let dot = || div().flex_none().w(px(5.)).child("·").when(!on, |d| d.text_color(p.mid));
        self.hit(row, View::Status, width, self.row_h().min(40.) - 4., label, cx)
            .pl(px(if row.mark.is_some() { 8. } else { 32. }))
            .gap(px(6.))
            .overflow_hidden()
            .text_size(px(text::MD))
            .children(row.mark.as_ref().map(|m| self.mark(m, on)))
            .children(row.status.reasons.iter().take(shown).enumerate().flat_map(
                |(n, (text, tone))| {
                    let reason = slide_in(text)
                        .when(n == 0, |d| d.min_w_0().truncate())
                        .when(!on, |d| d.text_color(p.tone(*tone)));
                    [(n > 0).then(dot), Some(reason)].into_iter().flatten()
                },
            ))
            .when(fit.is_some() && !rest.is_empty(), |d| {
                let rest = div().flex_none().whitespace_nowrap().child(rest);
                d.child(dot()).child(rest.when(!on, |d| d.text_color(p.mid)))
            })
            .map(|d| self.explain(d, row, View::Status, cx))
    }

    fn number(
        &self,
        row: &Row,
        column: Column,
        cell: &Cell,
        awaited: bool,
        columns: &Columns,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let widths = self.frame.widths(columns);
        let view = View::Column(column);
        let on = self.is_on(row, view);
        let empty = cell.count == 0;
        let label = format!("{}: {} {}", row.name, cell.count, self.clock.lang.column(column));
        let group: SharedString = format!("{}/{column:?}", row.name).into();
        // What was read before a failure stays in sight.
        let figure = match awaited && empty {
            true => ui::skeleton(p, SharedString::from(format!("{group}/wait")), px(18.))
                .into_any_element(),
            false => roll(&cell.text).into_any_element(),
        };
        // Named, so it can answer a press anywhere in its cell.
        let pill = div()
            .id(SharedString::from(format!("{group}/pill")))
            .flex_none()
            .flex()
            .justify_end()
            .items_center()
            .w(px(widths.pill))
            .h(px(30.))
            .px(px(9.))
            .rounded(px(radius::SM))
            .overflow_hidden()
            .text_size(px(text::LG))
            .when(!empty, |d| d.font_weight(FontWeight::SEMIBOLD))
            .when(!empty && !on, |d| {
                d.bg(if row.repo.is_none() { p.card } else { p.soft })
                    .group_hover(group.clone(), |d| d.bg(p.line))
                    .group_active(group.clone(), |d| d.bg(p.press))
            })
            .when(empty && !on, |d| d.text_color(p.mid))
            .child(figure);
        let delta = |text: &Live<SharedString>, width: f32| slide_in(text).flex_none().w(px(width));
        let hit = self.hit(row, view, widths.cell(column), 30., label, cx);
        // A zero opens nothing: it keeps its place but takes no clicks.
        let hit = if empty {
            div()
                .id(SharedString::from(format!("{group}/0")))
                .absolute()
                .top(px((self.row_h() - 30.) / 2.))
                .flex()
                .items_center()
                .h(px(30.))
        } else {
            hit.group(group)
        };
        let hit = hit.gap(px(6.)).child(pill).when(
            !matches!(column, Column::Commits | Column::Merged),
            |d| {
                d.child(
                    div()
                        .flex()
                        .text_size(px(text::SM))
                        .child(delta(&cell.opened, widths.opened[slot(column)]))
                        .when(column != Column::Unreleased, |d| {
                            d.child(
                                delta(&cell.closed, widths.closed[slot(column)])
                                    .when(!on, |d| d.text_color(p.mid)),
                            )
                        }),
                )
            },
        );
        self.explain(hit, row, view, cx)
    }

    /// Opens one PR of a row, next to the other PRs of its repo.
    fn open_pr(&mut self, repo: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let space = &self.snapshot.spaces[self.space];
        let Some(r) = space.own().iter().position(|r| r.name == repo) else { return };
        let at = space.find(space.owner_of(r), space.repos[r].plain_name(), id);
        let Some(at) = at else { return };
        let view = view_of(&space.repos[at.0].items[at.1]);
        self.select(Selected { repo: Some(repo.to_string().into()), view }, window, cx);
        self.open_item(at, window, cx);
    }

    fn chips(&self, row: &Row, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        div().absolute().top_0().bottom_0().flex().items_center().children(row.chips.iter().map(
            |chip| {
                let icon = chip.mark.value.0;
                let one = chip.one.clone();
                let prs = Selected { repo: row.repo.clone(), view: View::Column(Column::Prs) };
                let dashboard = cx.entity().downgrade();
                let repo = row.repo.clone();
                div()
                    .id(SharedString::from(format!("chip/{}/{icon:?}", row.name)))
                    .role(Role::Button)
                    .aria_label(format!("{}: {}", row.name, chip.label))
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .gap(px(3.))
                    .pr(px(6.))
                    .cursor_pointer()
                    .active(|d| d.opacity(0.6))
                    .child(self.mark(&chip.mark, false))
                    .child(roll(&chip.count).text_size(px(text::SM)).text_color(p.mid))
                    .tooltip_show_delay(HELP_AFTER)
                    .tooltip(move |window, cx| {
                        let repo = repo.clone();
                        help_card(&dashboard, window, cx, move |d| {
                            let space = &d.snapshot.spaces[d.space];
                            help::state(space, repo.as_deref(), icon, &d.clock)
                        })
                    })
                    .on_click(cx.listener(move |this, _, window, cx| match &one {
                        Some((repo, id)) => this.open_pr(repo, id, window, cx),
                        None => this.select(prs.clone(), window, cx),
                    }))
                    .test_support()
            },
        ))
    }

    /// Says a cell in full when the pointer rests on it.
    fn explain(
        &self,
        cell: Stateful<Div>,
        row: &Row,
        view: View,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let dashboard = cx.entity().downgrade();
        let repo = row.repo.clone();
        cell.tooltip_show_delay(HELP_AFTER).tooltip(move |window, cx| {
            let repo = repo.clone();
            help_card(&dashboard, window, cx, move |d| {
                let space = &d.snapshot.spaces[d.space];
                help::cell(space, repo.as_deref(), view, d.since, &d.clock)
            })
        })
    }

    fn mark(&self, mark: &Live<Mark>, on: bool) -> AnyElement {
        let (icon, tone) = mark.value;
        let color = if on { self.palette.card } else { self.palette.tone(tone) };
        let icon = icon.draw(icon::LG, color);
        if mark.id == 0 {
            return icon.into_any_element();
        }
        // The box keeps its size while the icon pops, so its neighbours stay still.
        div()
            .flex_none()
            .size(px(icon::LG))
            .flex()
            .items_center()
            .justify_center()
            .child(icon.with_animation(("pop", mark.id), ease(motion::BASE), |icon, t| {
                icon.size(px(icon::LG * (0.4 + 0.6 * t))).opacity(t)
            }))
            .into_any_element()
    }
}

/// Said again on every frame, so it never tells another number than the cell under it.
fn help_card(
    dashboard: &WeakEntity<Dashboard>,
    window: &mut Window,
    cx: &mut App,
    say: impl Fn(&Dashboard) -> Option<Help> + 'static,
) -> AnyView {
    let Some(d) = dashboard.upgrade() else { return Tooltip::new("").build(window, cx) };
    let p = d.read(cx).palette;
    let dashboard = dashboard.clone();
    let card = move |_: &mut Window, cx: &mut App| {
        let help = dashboard.upgrade().and_then(|d| say(d.read(cx)));
        div().children(help.map(|help| {
            let title = help.title.clone();
            help.draw(p).id("help").role(Role::Tooltip).aria_label(title).test_support()
        }))
    };
    ui::floating(Tooltip::element(card), p)
        .rounded(px(radius::LG))
        .px(px(14.))
        .py(px(10.))
        .build(window, cx)
}

/// A changed number rolls in from the side it grew from.
fn roll(text: &Live<SharedString>) -> Div {
    let from = if text.grew { 10. } else { -10. };
    moving(text, move |d, t| d.top(px(from * (1. - t))).opacity(t))
}

fn slide_in(text: &Live<SharedString>) -> Div {
    moving(text, |d, t| d.left(px(-6. * (1. - t))).opacity(t))
}

fn moving(text: &Live<SharedString>, step: impl Fn(Div, f32) -> Div + 'static) -> Div {
    let inner = div().relative().child(text.value.clone());
    div().whitespace_nowrap().child(match text.id {
        0 => inner.into_any_element(),
        id => inner.with_animation(("changed", id), ease(motion::BASE), step).into_any_element(),
    })
}

impl Focusable for Dashboard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frames += 1;
        // A menu that is no longer drawn would still take the keys.
        if self.menu == Some(Menu::Periods) && self.shows_periods(window) {
            self.close_menu();
        }
        // Kept for the whole frame: lists draw their rows after this returns.
        if let Some((from, since)) = self.fade {
            let to = Palette::new(self.palette.dark);
            let spent = cx.background_executor().now().saturating_duration_since(since);
            let t = spent.as_secs_f32() * 1000. / motion::SLOW as f32;
            if t < 1. {
                self.palette = from.towards(&to, curve(t));
                let me = cx.entity_id();
                window.on_next_frame(move |_, cx| cx.notify(me));
            } else {
                (self.palette, self.fade) = (to, None);
            }
        }
        let p = self.palette;
        let pictures = self.reading.as_ref().and_then(|r| r.page.as_ref());
        let pictures = pictures.map(|page| page.pictures.clone());
        let picture = pictures.and_then(|pictures| self.picture(pictures, window, cx));
        self.with_shortcuts(div().id("dashboard"), cx)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if let Some(ColumnDrag::Pending { column, start_x }) = this.column_drag {
                    let x = f32::from(e.position.x);
                    if e.pressed_button != Some(MouseButton::Left) {
                        this.column_drag = None;
                    } else if (x - start_x).abs() >= 4. {
                        this.column_drag = Some(ColumnDrag::Active { column, pointer_x: x });
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if this.column_drag.is_some() {
                        this.finish_column_drag(window, cx);
                    }
                }),
            )
            .capture_any_mouse_down(
                cx.listener(|this, _, window, _| this.waiting.clicked(this.start, window)),
            )
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.ink)
            .font_family(FONT)
            .font_features(tabular())
            .text_size(px(text::BASE))
            .line_height(px(text::LINE))
            .child(self.header(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px(px(MARGIN))
                    .pb(px(20.))
                    .map(|d| match self.big {
                        true => d.child(self.strip(cx)).child(div().flex_none().h(px(SPLIT))),
                        false => d.child(self.board(window, cx)).child(self.splitter(cx)),
                    })
                    .child(self.panel(cx)),
            )
            .children(self.connect_card(cx))
            .children(picture)
            .children(self.dragging(cx))
            .children(self.commands_list(cx))
            .children(self.toast())
    }
}
