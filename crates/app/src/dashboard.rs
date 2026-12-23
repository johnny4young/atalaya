use crate::{
    columns::Columns,
    frame::{CHIP, Cell, Frame, Input, Live, Mark, Row, slot},
    icons::Icon,
    library::Library,
    palette::Palette,
    reading::{Reading, view_of},
    zoom::Zoom,
};
use atalaya_core::{Clock, Column, Lang, Line, Since, Snapshot, Sort, Space, View};
use gpui_kit::{
    base::{TestSupportExt as _, animation::cubic_bezier},
    component::{Theme, ThemeMode, TitleBar, tooltip::Tooltip},
    prelude::*,
    *,
};
use std::{collections::HashSet, rc::Rc, time::Duration};

const HEAD: f32 = 36.;
const MARGIN: f32 = 24.;
const INSET: f32 = 10.;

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

pub struct Dashboard {
    pub(crate) snapshot: Snapshot,
    pub(crate) clock: Clock,
    pub(crate) space: usize,
    since: Since,
    sort: Sort,
    reversed: bool,
    pub(crate) selected: Selected,
    /// Sections the user folded or unfolded against their default.
    pub(crate) flipped: HashSet<String>,
    pub(crate) lines: Rc<Vec<Line>>,
    pub(crate) list: UniformListScrollHandle,
    pub(crate) palette: Palette,
    /// Set once the user picks a theme; until then the system's is followed.
    dark: Option<bool>,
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
    menu: bool,
    pub(crate) pointed: bool,
    /// Repos the demo events happen in.
    pub(crate) actors: Option<Vec<usize>>,
}

pub(crate) fn ease(ms: u64) -> Animation {
    Animation::new(Duration::from_millis(ms)).with_easing(cubic_bezier(0.2, 0.8, 0.2, 1.))
}

fn tabular() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

fn build(d: &Dashboard, before: Option<&Frame>, window: &Window) -> Frame {
    frame_of(
        &d.snapshot.spaces[d.space],
        &d.clock,
        d.clock.from(d.since),
        (d.sort, d.reversed),
        d.refresh,
        before,
        window,
    )
}

fn frame_of(
    space: &Space,
    clock: &Clock,
    from: i64,
    (sort, reversed): (Sort, bool),
    refresh: u64,
    before: Option<&Frame>,
    window: &Window,
) -> Frame {
    let measure = |text: &str, size: f32, weight: FontWeight| {
        if text.is_empty() {
            return 0.;
        }
        let font = Font { weight, features: tabular(), ..font(".SystemUIFont") };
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
    Frame::new(Input { space, clock, from, sort, reversed, refresh, before, measure: &measure })
}

impl Dashboard {
    pub fn new(
        snapshot: Snapshot,
        library: Library,
        lang: Lang,
        demo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let clock = Clock::of(&snapshot, lang);
        let from = clock.from(Since::default());
        let frame =
            frame_of(&snapshot.spaces[0], &clock, from, (Sort::Status, false), 0, None, window);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // A text that is no longer on screen takes the keyboard with it.
        cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx)).detach();
        cx.observe_window_appearance(window, |this, window, cx| this.paint_theme(window, cx))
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
            dark: None,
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
            menu: false,
            pointed: false,
            actors: None,
        };
        this.relist();
        this.paint_theme(window, cx);
        if demo {
            crate::demo::start(window, cx);
        }
        this
    }

    fn paint_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let system =
            matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let dark = self.dark.unwrap_or(system);
        self.palette = Palette::new(dark);
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        let theme = Theme::global_mut(cx);
        (theme.link, theme.link_hover) = (self.palette.run, self.palette.ink);
        (theme.border, theme.table_hover) = (self.palette.line, self.palette.soft);
        cx.notify();
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.palette.card == Palette::new(true).card;
        self.dark = Some(!now);
        self.paint_theme(window, cx);
    }

    fn change_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clock.lang = self.clock.lang.other();
        gpui_kit::component::set_locale(&self.clock.lang.code().to_lowercase());
        // Built from nothing: a translation is not a change in the data, so nothing animates.
        self.frame = build(self, None, window);
        self.slide_from = None;
        self.relist();
        cx.notify();
    }

    fn row_h(&self) -> f32 {
        if self.frame.rows.len() > 13 { 34. } else { 40. }
    }

    fn columns(&self, window: &Window) -> Columns {
        let width = f32::from(window.viewport_size().width) - 2. * (MARGIN + INSET);
        Columns::fit(width, self.frame.needed, self.frame.release)
    }

    fn place(&self, window: &Window) -> Option<[f32; 4]> {
        let row = self.frame.row_of(self.selected.repo.as_deref())?;
        Some(self.frame.place((row, self.selected.view), &self.columns(window), self.row_h()))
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
        let from = self.clock.from(self.since);
        let lines =
            atalaya_core::lines(space, repo, self.selected.view, from, &self.clock, &self.flipped);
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

    fn set_since(&mut self, since: Since, window: &mut Window, cx: &mut Context<Self>) {
        self.since = since;
        self.update_board(window, cx);
    }

    fn open_space(&mut self, space: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_item(window, cx);
        self.menu = false;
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
        if self.zoom.is_some() {
            cx.stop_propagation();
            return self.picture_key(key, window, cx);
        }
        if key == "f" {
            return self.expand(window, cx);
        }
        if self.reading.is_some() {
            cx.stop_propagation();
            return self.reading_key(key, window, cx);
        }
        let step = match key {
            "escape" if self.menu => {
                self.menu = false;
                return cx.notify();
            }
            "enter" => return self.open_first(window, cx),
            "escape" => return self.select(Selected::home(), window, cx),
            "up" => (0, -1),
            "down" => (0, 1),
            "left" => (-1, 0),
            "right" => (1, 0),
            _ => return,
        };
        cx.stop_propagation();
        let mut views = vec![View::History, View::Status];
        views.extend(Column::ALL.map(View::Column));
        let Some(row) = self.frame.row_of(self.selected.repo.as_deref()) else { return };
        let column = views.iter().position(|v| *v == self.selected.view).unwrap_or(1);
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

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let lang = self.clock.lang;
        let space = &self.snapshot.spaces[self.space];
        let visit = format!("{} {}", lang.last_visit(), self.clock.hour(self.snapshot.last_visit));
        let periods: [(Since, SharedString); 3] = [
            (Since::LastVisit, visit.into()),
            (Since::Today, lang.today().into()),
            (Since::Week, lang.last_week().into()),
        ];
        let menu = self.menu.then(|| {
            let options = self.snapshot.spaces.iter().enumerate().map(|(i, s)| {
                div()
                    .id(("space", i))
                    .role(Role::MenuItem)
                    .aria_label(s.name.clone())
                    .px(px(12.))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(i == self.space, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .hover(|d| d.bg(p.soft))
                    .child(SharedString::from(s.name.clone()))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_space(i, window, cx)),
                    )
                    .test_support()
            });
            deferred(
                div()
                    .absolute()
                    .top(px(38.))
                    .left_0()
                    .min_w(px(210.))
                    .p(px(6.))
                    .rounded(px(12.))
                    .bg(p.card)
                    .border_1()
                    .border_color(p.line)
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.menu = false;
                        cx.notify()
                    }))
                    .children(options),
            )
        });
        TitleBar::new()
            .h(px(56.))
            .bg(p.bg)
            .border_0()
            .child(
                div()
                    .relative()
                    .child(
                        div()
                            .id("spaces")
                            .role(Role::Button)
                            .aria_label(format!("{}: {}", lang.space(), space.name))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .h(px(34.))
                            .px(px(10.))
                            .rounded(px(9.))
                            .cursor_pointer()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .hover(|d| d.bg(p.card))
                            .child(SharedString::from(space.name.clone()))
                            .child(Icon::Open.draw(14., p.mid))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.menu = !this.menu;
                                cx.notify()
                            }))
                            .test_support(),
                    )
                    .children(menu),
            )
            .child(div().text_color(p.mid).child(lang.repos(space.repos.len())))
            .child(div().flex_1())
            .child(div().flex().gap(px(2.)).children(periods.into_iter().enumerate().map(
                |(i, (since, text))| {
                    let on = since == self.since;
                    div()
                        .id(("since", i))
                        .role(Role::Button)
                        .aria_label(text.clone())
                        .aria_selected(on)
                        .flex()
                        .items_center()
                        .h(px(30.))
                        .px(px(12.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .map(|d| match on {
                            true => d.bg(p.card).font_weight(FontWeight::SEMIBOLD),
                            false => d.text_color(p.mid).hover(|d| d.text_color(p.ink)),
                        })
                        .child(text)
                        .on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.set_since(since, window, cx)
                            }),
                        )
                        .test_support()
                },
            )))
            .child(
                div()
                    .id("language")
                    .role(Role::Button)
                    .aria_label(format!("{}: {}", lang.language(), lang.name()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(34.))
                    .ml(px(8.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(|d| d.bg(p.card))
                    .child(lang.code())
                    .on_click(cx.listener(|this, _, window, cx| this.change_language(window, cx)))
                    .test_support(),
            )
            .child(
                div()
                    .id("theme")
                    .role(Role::Button)
                    .aria_label(lang.change_theme())
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(34.))
                    .mr(px(MARGIN - 8.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(|d| d.bg(p.card))
                    .child(Icon::Theme.draw(18., p.ink))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_theme(window, cx)))
                    .test_support(),
            )
    }

    fn board(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let row_h = self.row_h();
        let columns = self.columns(window);
        let body_h = self.frame.rows.len() as f32 * row_h;
        // Ends on half a row when it does not fit, so it is plain that there is more below.
        let limit = f32::from(window.viewport_size().height) * 0.52 - HEAD;
        let limit = ((limit / row_h - 0.5).floor() + 0.5) * row_h;
        div()
            .id("board")
            .role(Role::Table)
            .aria_label(self.clock.lang.projects())
            .flex_none()
            .bg(p.card)
            .rounded(px(16.))
            .px(px(INSET))
            .pb(px(4.))
            .on_hover(cx.listener(|this, over, _, _| this.pointed = *over))
            .child(self.titles(&columns, cx))
            .child(
                div().id("rows").h(px(body_h.min(limit))).overflow_y_scroll().child(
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
                                .map(|(i, row)| self.row(i, row, &columns, cx)),
                        ),
                ),
            )
    }

    fn titles(&self, columns: &Columns, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let lang = self.clock.lang;
        let mut titles = vec![(Sort::Name, lang.project()), (Sort::Status, lang.status())];
        titles.extend(Column::ALL.map(|c| (Sort::Column(c), lang.column(c))));
        if columns.shows_last_commit {
            titles.push((Sort::LastCommit, lang.last_commit()));
        }
        div().relative().h(px(HEAD)).children(titles.into_iter().enumerate().map(
            |(i, (sort, title))| {
                let on = self.sort == sort;
                let arrow = if self.reversed { Icon::Up } else { Icon::Down };
                div()
                    .absolute()
                    .top(px(4.))
                    .left(px(columns.x[i]))
                    .w(px(columns.w[i]))
                    .flex()
                    .when(sort == Sort::LastCommit, |d| d.justify_end())
                    .child(
                        div()
                            .id(("sort", i))
                            .role(Role::Button)
                            .aria_label(format!("{} {title}", lang.sort_by()))
                            .aria_selected(on)
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .h(px(28.))
                            .px(px(10.))
                            .text_size(px(13.))
                            .text_color(if on { p.ink } else { p.mid })
                            .cursor_pointer()
                            .hover(|d| d.text_color(p.ink))
                            .child(title)
                            .when(on, |d| d.child(arrow.draw(14., p.ink)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.sort_by(sort, window, cx)
                            }))
                            .test_support(),
                    )
            },
        ))
    }

    /// One box that slides between cells; the text of each cell sits above it.
    fn selection(&self, window: &Window) -> Option<AnyElement> {
        let to = self.place(window)?;
        let from = self.slide_from.unwrap_or(to);
        let shape = div().absolute().rounded(px(9.)).bg(self.palette.ink);
        let place = move |d: Div, t: f32| {
            let at = |i: usize| px(from[i] + (to[i] - from[i]) * t);
            d.left(at(0)).top(at(1)).w(at(2)).h(at(3))
        };
        Some(if self.slide == 0 {
            place(shape, 1.).into_any_element()
        } else {
            shape.with_animation(("selection", self.slide), ease(200), place).into_any_element()
        })
    }

    fn row(
        &self,
        index: usize,
        row: &Row,
        columns: &Columns,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let row_h = self.row_h();
        let x = |i: usize| px(columns.x[i]);
        let content = div()
            .id(SharedString::from(format!("row/{}", row.repo.as_deref().unwrap_or(""))))
            .role(Role::Row)
            .absolute()
            .left_0()
            .right_0()
            .h(px(row_h))
            .border_t_1()
            .border_color(p.line)
            .child(self.name(row, cx).left(x(0)).test_support())
            .child(self.status(row, columns.w[1], cx).left(x(1)).test_support())
            .children(Column::ALL.into_iter().enumerate().map(|(i, column)| {
                self.number(row, column, &row.cells[i], cx).left(x(i + 2)).test_support()
            }))
            .child(self.chips(row, cx).left(x(2) + px(self.frame.widths.cell(Column::Prs) + 4.)))
            .when(columns.shows_release, |d| {
                let left = x(6) + px(self.frame.widths.cell(Column::Unreleased) + 4.);
                let tag = self.caption(row.release.clone()).left(left);
                d.child(tag.text_color(p.tone(row.release_tone)))
            })
            .when(columns.shows_last_commit, |d| {
                d.child(self.caption(row.last_commit.clone()).right(px(10.)))
            });
        let to = index as f32 * row_h;
        if row.moved == 0 {
            return content.top(px(to)).into_any_element();
        }
        let from = row.from as f32 * row_h;
        content
            // Opaque only while it travels: at rest the selection box shows through.
            .with_animation(("moved", row.moved), ease(220), move |d, t| {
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
            .text_size(px(13.))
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
        let hover = if row.repo.is_none() { p.card } else { p.soft };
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
            .rounded(px(9.))
            .cursor_pointer()
            .when(!on && !matches!(view, View::Column(_)), |d| d.hover(|d| d.bg(hover)))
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
        let label = format!("{}: {}", row.name, row.all_reasons);
        let reasons = row.all_reasons.clone();
        self.hit(row, View::Status, row.status_w.min(room), self.row_h().min(40.) - 4., label, cx)
            .pl(px(if row.mark.is_some() { 8. } else { 34. }))
            .gap(px(8.))
            .overflow_hidden()
            .text_size(px(14.))
            .children(row.mark.as_ref().map(|m| self.mark(m, on)))
            .child(slide_in(&row.reason).when(!on, |d| d.text_color(p.tone(row.tone))))
            .when(!row.more.value.is_empty(), |d| {
                let more = slide_in(&row.more).text_size(px(13.));
                d.child(more.when(!on, |d| d.text_color(p.mid)))
                    .tooltip(move |window, cx| Tooltip::new(reasons.clone()).build(window, cx))
            })
    }

    fn number(
        &self,
        row: &Row,
        column: Column,
        cell: &Cell,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let widths = self.frame.widths;
        let view = View::Column(column);
        let on = self.is_on(row, view);
        let empty = cell.count == 0;
        let label = format!("{}: {} {}", row.name, cell.count, self.clock.lang.column(column));
        let group: SharedString = format!("{}/{column:?}", row.name).into();
        let pill = div()
            .flex_none()
            .flex()
            .justify_end()
            .items_center()
            .w(px(widths.pill))
            .h(px(30.))
            .px(px(9.))
            .rounded(px(9.))
            .overflow_hidden()
            .text_size(px(16.))
            .when(!empty, |d| d.font_weight(FontWeight::SEMIBOLD))
            .when(!empty && !on, |d| {
                d.bg(if row.repo.is_none() { p.card } else { p.soft })
                    .group_hover(group.clone(), |d| d.bg(p.line))
            })
            .when(empty && !on, |d| d.text_color(p.mid))
            .child(roll(&cell.text));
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
        hit.gap(px(6.)).child(pill).when(column != Column::Done, |d| {
            d.child(
                div()
                    .flex()
                    .text_size(px(13.))
                    .child(delta(&cell.opened, widths.opened).font_weight(FontWeight::SEMIBOLD))
                    .when(column != Column::Unreleased, |d| {
                        d.child(
                            delta(&cell.closed, widths.closed).when(!on, |d| d.text_color(p.mid)),
                        )
                    }),
            )
        })
    }

    /// Opens one PR of a row, next to the other PRs of its repo.
    fn open_pr(&mut self, repo: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let space = &self.snapshot.spaces[self.space];
        let Some(at) = space.find(repo, id) else { return };
        let view = view_of(&space.repos[at.0].items[at.1]);
        self.select(Selected { repo: Some(repo.to_string().into()), view }, window, cx);
        self.open_item(at, window, cx);
    }

    fn chips(&self, row: &Row, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        div().absolute().top_0().bottom_0().flex().items_center().children(row.chips.iter().map(
            |chip| {
                let label = chip.label.clone();
                let one = row.repo.clone().filter(|_| chip.count.is_none());
                let id = chip.key.clone();
                div()
                    .id(SharedString::from(format!("chip/{}/{}", row.name, chip.key)))
                    .role(if one.is_some() { Role::Button } else { Role::Image })
                    .aria_label(label.clone())
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .map(|d| match &chip.count {
                        Some(_) => d.mr(px(8.)),
                        None => d.w(px(CHIP)),
                    })
                    .child(self.mark(&chip.mark, false))
                    .children(
                        chip.count.as_ref().map(|n| roll(n).text_size(px(13.)).text_color(p.mid)),
                    )
                    .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                    .when_some(one, |d, repo| {
                        d.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                            this.open_pr(&repo, &id, window, cx)
                        }))
                    })
                    .test_support()
            },
        ))
    }

    fn mark(&self, mark: &Live<Mark>, on: bool) -> AnyElement {
        let (icon, tone) = mark.value;
        let color = if on { self.palette.card } else { self.palette.tone(tone) };
        let icon = icon.draw(18., color);
        if mark.id == 0 {
            return icon.into_any_element();
        }
        // The box keeps its size while the icon pops, so its neighbours stay still.
        div()
            .flex_none()
            .size(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .child(icon.with_animation(("pop", mark.id), ease(220), |icon, t| {
                icon.size(px(18. * (0.4 + 0.6 * t))).opacity(t)
            }))
            .into_any_element()
    }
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
        id => inner.with_animation(("changed", id), ease(200), step).into_any_element(),
    })
}

impl Focusable for Dashboard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let pictures = self.reading.as_ref().and_then(|r| r.page.as_ref());
        let pictures = pictures.map(|page| page.pictures.clone());
        let picture = pictures.and_then(|pictures| self.picture(pictures, window, cx));
        div()
            .id("dashboard")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.ink)
            .font_family(".SystemUIFont")
            .font_features(tabular())
            .text_size(px(15.))
            .line_height(px(22.))
            .child(self.header(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(MARGIN))
                    .pb(px(20.))
                    .map(|d| match self.big {
                        true => d.child(self.strip(cx)),
                        false => d.child(self.board(window, cx)),
                    })
                    .child(self.panel(cx)),
            )
            .children(picture)
            .children(self.toast())
    }
}
