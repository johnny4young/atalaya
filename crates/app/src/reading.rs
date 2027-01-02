use crate::{
    dashboard::{Dashboard, Selected},
    icons::Icon,
    keys,
    library::{DECODING, Picture, Pictures, decode},
    online::{Access, now},
    palette::{Palette, Tone},
    theme::{Lift, control, ease, icon, motion, radius, text},
    ui::{self, On, Pressable},
};
use atalaya_core::{
    Ci, Column, Detail, File, Item, Kind, Lang, Line, View, github, happened, issue_in, lifespan,
    list_markdown,
};
use atalaya_github::{Fault, Source, Store, fetch, picture_file, picture_source};
use futures::{StreamExt, channel::mpsc::UnboundedSender};
use gpui_kit::{
    base::TestSupportExt as _,
    component::{
        ActiveTheme as _,
        text::{MarkdownExtensions, TextView, TextViewStyle},
    },
    prelude::*,
    *,
};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// About 75 characters, the widest a text reads well.
const TEXT_W: f32 = 660.;
const DIFF_LINE: f32 = 18.;
const DIFF_LINES: usize = 24;
const PICTURES_AT_ONCE: usize = 4;

/// A text ready to draw. Strings are shared, so a frame copies none of it.
enum Piece {
    Text(SharedString),
    Fold { title: SharedString, open: bool, inner: Vec<Piece> },
}

pub(crate) struct Page {
    pub detail: Detail,
    body: Vec<Piece>,
    comments: Vec<Vec<Piece>>,
    /// Addresses of every picture, in reading order.
    pub shots: Vec<String>,
    patches: Vec<Rc<Vec<SharedString>>>,
    pub pictures: Pictures,
    /// Dropping them cancels the pictures that are not decoded yet.
    decodes: Vec<Task<()>>,
}

pub(crate) struct Reading {
    /// Repo and item inside the space.
    pub at: (usize, usize),
    /// `None` until the stored text is read.
    pub page: Option<Page>,
    /// Where it was in the list, for when a refresh takes it out.
    pub place: Option<usize>,
    /// Items whose links led here, the latest last.
    pub trail: Vec<(usize, usize)>,
    scroll: ScrollHandle,
    /// Folds and files changed against how they start.
    flipped: HashSet<SharedString>,
    /// Side the new text comes in from.
    from: (f32, f32),
    /// What was stored has already been looked for.
    looked: bool,
    /// How the item was the last time its text was asked to GitHub.
    asked: Option<(i64, Option<Ci>)>,
    renewing: Option<Task<()>>,
    _load: Task<()>,
}

/// What arrives from GitHub about the open item.
enum News {
    Text(Box<Parsed>),
    Picture(String, String),
}

fn pieces(blocks: Vec<github::Block>) -> Vec<Piece> {
    let one = |b| match b {
        github::Block::Text(text) => Piece::Text(text.into()),
        github::Block::Fold { title, open, inner } => {
            Piece::Fold { title: title.into(), open, inner: pieces(inner) }
        }
    };
    blocks.into_iter().map(one).collect()
}

struct Parsed {
    detail: Detail,
    body: Vec<github::Block>,
    comments: Vec<Vec<github::Block>>,
    shots: Vec<String>,
}

fn parse(detail: Detail, home: &str, kind: Kind) -> Parsed {
    let body = github::blocks(&detail.body, home, kind != Kind::Commit);
    let comments: Vec<_> =
        detail.comments.iter().map(|c| github::blocks(&c.body, home, true)).collect();
    let mut shots = vec![];
    for url in std::iter::once(&body).chain(&comments).flat_map(|b| github::images(b)) {
        if !shots.contains(&url) {
            shots.push(url);
        }
    }
    Parsed { detail, body, comments, shots }
}

/// A page that only says why there is no text.
fn only(why: &str) -> Parsed {
    Parsed {
        detail: Detail::default(),
        body: vec![github::Block::Text(why.into())],
        comments: vec![],
        shots: vec![],
    }
}

/// Asks GitHub for a text, sends it and then its pictures, and keeps them all. It asks for no more
/// pictures once nobody listens.
fn bring(
    source: &dyn Source,
    store: &Store,
    (owner, name): (&str, &str),
    item: &Item,
    had: &HashMap<String, String>,
    send: &UnboundedSender<News>,
) -> Result<(), Fault> {
    let asked = Instant::now();
    let (detail, places) = fetch(source, owner, name, item, now())?;
    let mut parsed = parse(detail, &format!("{owner}/{name}"), item.kind);
    let mut missing = vec![];
    for url in &parsed.shots {
        let stored = had.get(url).cloned().unwrap_or_else(|| picture_file(url));
        if !stored.is_empty() && store.has_picture(&stored) {
            parsed.detail.images.insert(url.clone(), stored);
        } else {
            missing.push(url.clone());
        }
    }
    let detail = Mutex::new(parsed.detail.clone());
    send.unbounded_send(News::Text(Box::new(parsed))).ok();
    let missing = Mutex::new(missing.into_iter());
    std::thread::scope(|threads| {
        for _ in 0..PICTURES_AT_ONCE {
            threads.spawn(|| {
                while !send.is_closed() {
                    let Some(url) = missing.lock().unwrap().next() else { break };
                    let read = picture_source(&url, &places).map(|at| source.picture(at));
                    let file = match read {
                        Some(Ok(bytes)) => store.save_picture(owner, name, &url, &bytes).ok(),
                        Some(Err(Fault::Offline)) => {
                            // Read again the next time it is opened.
                            detail.lock().unwrap().as_of = 0;
                            None
                        }
                        _ => None,
                    };
                    let file = file.unwrap_or_default();
                    detail.lock().unwrap().images.insert(url.clone(), file.clone());
                    send.unbounded_send(News::Picture(url, file)).ok();
                }
            });
        }
    });
    let mut detail = detail.into_inner().unwrap();
    if missing.into_inner().unwrap().len() > 0 {
        // The rest are read the next time it is opened.
        detail.as_of = 0;
    }
    store.save_detail(owner, name, item, &detail, asked)?;
    Ok(())
}

impl Dashboard {
    pub(crate) fn open_item(
        &mut self,
        at: (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let step = self.reading.as_ref().and_then(|r| {
            let (now, next) = (self.position(r.at)?, self.position(at)?);
            Some(if next > now { 12. } else { -12. })
        });
        self.close_item(window, cx);
        let space = &self.snapshot.spaces[self.space];
        let repo = &space.repos[at.0];
        let item = &repo.items[at.1];
        let library = self.library.clone();
        let (owner, name, item) =
            (space.owner_of(at.0).to_string(), repo.plain_name().to_string(), item.clone());
        let load = cx.background_spawn(async move {
            let detail = library.read(&owner, &name, &item);
            detail.map(|d| d.map(|d| parse(d, &format!("{owner}/{name}"), item.kind)))
        });
        let load = cx.spawn(async move |this, cx| {
            let parsed = match load.await {
                Ok(parsed) => parsed,
                Err(error) => {
                    eprintln!("atalaya: {error:#}");
                    None
                }
            };
            this.update(cx, |this, cx| {
                let found = parsed.is_some();
                if let Some(parsed) = parsed {
                    this.show(parsed, cx);
                }
                if let Some(reading) = &mut this.reading {
                    reading.looked = true;
                }
                this.renew(cx);
                if !found && this.reading.as_ref().is_some_and(|r| r.renewing.is_none()) {
                    this.show(only(this.clock.lang.not_stored()), cx);
                }
            })
            .ok();
        });
        self.reading = Some(Reading {
            at,
            page: None,
            place: None,
            trail: vec![],
            scroll: ScrollHandle::new(),
            flipped: HashSet::new(),
            from: step.map_or((18., 0.), |y| (0., y)),
            looked: false,
            asked: None,
            renewing: None,
            _load: load,
        });
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn show(&mut self, parsed: Parsed, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.reading else { return };
        let Parsed { detail, body, comments, shots } = parsed;
        // A newer text keeps the pictures that are already on screen.
        let pictures = reading.page.take().map(|page| page.pictures).unwrap_or_default();
        let mut stored = vec![];
        for url in &shots {
            match detail.images.get(url) {
                Some(file) if !matches!(pictures.get(url), Picture::Ready { .. }) => {
                    stored.push((url.clone(), file.clone()))
                }
                None if self.online.is_some() => pictures.set(url, Picture::Loading),
                _ => {}
            }
        }
        let lines = |f: &File| f.patch.lines().map(|l| l.replace('\t', "    ").into()).collect();
        reading.page = Some(Page {
            patches: detail.files.iter().map(lines).map(Rc::new).collect(),
            detail,
            body: pieces(body),
            comments: comments.into_iter().map(pieces).collect(),
            shots,
            pictures,
            decodes: vec![],
        });
        for (url, file) in stored {
            self.load_picture(url, file, cx);
        }
        cx.notify();
    }

    fn load_picture(&mut self, url: String, file: String, cx: &mut Context<Self>) {
        let Some(page) = self.reading.as_mut().and_then(|r| r.page.as_mut()) else { return };
        let (library, pictures) = (self.library.clone(), page.pictures.clone());
        page.detail.images.insert(url.clone(), file.clone());
        if file.is_empty() {
            pictures.set(&url, Picture::Missing);
            return cx.notify();
        }
        pictures.set(&url, Picture::Loading);
        page.decodes.push(cx.spawn(async move |this, cx| {
            let ready = cx.background_spawn(async move {
                let _turn = DECODING.acquire().await;
                decode(&library, &file, false)
            });
            pictures.set(&url, ready.await.unwrap_or(Picture::Missing));
            this.update(cx, |_, cx| cx.notify()).ok();
        }));
    }

    /// Asks GitHub for the open text when what is stored may be old.
    pub(crate) fn renew(&mut self, cx: &mut Context<Self>) {
        let (Some(session), Some(reading)) = (self.online.clone(), &mut self.reading) else {
            return;
        };
        let (source, store) = {
            let online = session.read(cx);
            let Access::Open(source) = &online.access else { return };
            let Some(store) = online.store.clone() else { return };
            (source.clone(), store)
        };
        let space = &self.snapshot.spaces[self.space];
        let repo = &space.repos[reading.at.0];
        let item = &repo.items[reading.at.1];
        let state = (item.updated, item.ci);
        let old = |page: &Page| {
            let detail = &page.detail;
            detail.as_of == 0 || detail.as_of < item.updated || detail.lacks_thread_state()
        };
        let stale = match reading.asked {
            Some(asked) => asked != state,
            // Checks fail without the PR itself changing.
            None => reading.page.as_ref().is_none_or(old) || item.is_open(Kind::Pr),
        };
        if !reading.looked || !stale {
            return;
        }
        reading.asked = Some(state);
        let (owner, name, item) =
            (space.owner_of(reading.at.0).to_string(), repo.plain_name().to_string(), item.clone());
        let had = reading.page.as_ref().map(|p| p.detail.images.clone()).unwrap_or_default();
        let (send, mut news) = futures::channel::mpsc::unbounded();
        let done = cx.background_spawn(async move {
            bring(&*source, &store, (&owner, &name), &item, &had, &send)
        });
        reading.renewing = Some(cx.spawn(async move |this, cx| {
            while let Some(news) = news.next().await {
                this.update(cx, |this, cx| match news {
                    News::Text(parsed) => this.show(*parsed, cx),
                    News::Picture(url, file) => this.load_picture(url, file, cx),
                })
                .ok();
            }
            let done = done.await;
            this.update(cx, |this, cx| {
                let Err(fault) = done else { return };
                this.note(&fault, cx);
                let lang = this.clock.lang;
                let Some(reading) = &mut this.reading else { return };
                // The next refresh of the board tries again.
                reading.asked = None;
                match &reading.page {
                    Some(page) => {
                        for url in
                            page.shots.iter().filter(|u| !page.detail.images.contains_key(*u))
                        {
                            page.pictures.set(url, Picture::Missing);
                        }
                        cx.notify();
                    }
                    None if fault == Fault::Offline => this.show(only(lang.offline()), cx),
                    None if fault == Fault::Sso => {
                        this.show(only(&format!("{}. {}", lang.sso(), lang.sso_help())), cx)
                    }
                    None => this.show(only(&format!("{}. {fault}", lang.trouble())), cx),
                }
            })
            .ok();
        }));
    }

    pub(crate) fn close_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_picture(window, cx);
        if let Some(page) = self.reading.take().and_then(|r| r.page) {
            page.pictures.release(window, cx);
        }
        self.focus_board(window, cx);
        cx.notify();
    }

    /// Unless the search of an open list has the focus, which keeps what is being typed.
    fn focus_board(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.commands.is_none() && self.picker.is_none() {
            self.focus.focus(window, cx);
        }
    }

    /// Opens an item from another one, which stays one step back.
    fn visit(&mut self, at: (usize, usize), window: &mut Window, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.reading else { return };
        let mut trail = std::mem::take(&mut reading.trail);
        trail.push(reading.at);
        self.open_item(at, window, cx);
        self.set_trail(trail);
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.reading else { return };
        let mut trail = std::mem::take(&mut reading.trail);
        match trail.pop() {
            Some(at) => {
                self.open_item(at, window, cx);
                self.set_trail(trail);
            }
            None => self.close_item(window, cx),
        }
    }

    fn set_trail(&mut self, trail: Vec<(usize, usize)>) {
        if let Some(reading) = &mut self.reading {
            reading.trail = trail;
        }
    }

    fn items(&self) -> impl Iterator<Item = (usize, usize)> {
        self.lines.iter().filter_map(|l| match l {
            Line::Item { repo, item, .. } => Some((*repo, *item)),
            _ => None,
        })
    }

    /// Says which item it is also after a refresh moves it to another place.
    fn full_name(&self, at: (usize, usize)) -> String {
        let space = &self.snapshot.spaces[self.space];
        let repo = &space.repos[at.0];
        format!("{}/{}/{}", space.owner_of(at.0), repo.plain_name(), repo.items[at.1].key())
    }

    pub(crate) fn position(&self, at: (usize, usize)) -> Option<usize> {
        self.items().position(|i| i == at)
    }

    fn neighbour(&self, by: isize) -> Option<(usize, usize)> {
        let reading = self.reading.as_ref()?;
        let next = match (self.position(reading.at), reading.place) {
            (Some(now), _) => now.checked_add_signed(by)?,
            // The next one took its place.
            (None, Some(left)) if by > 0 => left,
            (None, left) => left?.checked_sub(1)?,
        };
        self.items().nth(next)
    }

    pub(crate) fn open_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.items().next();
        if let Some(at) = first {
            self.open_item(at, window, cx);
        }
    }

    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.neighbour(by) {
            self.open_item(at, window, cx);
        }
    }

    pub(crate) fn expand(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_column_drag(cx);
        self.big = !self.big;
        self.focus_board(window, cx);
        cx.notify();
    }

    pub(crate) fn reading_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reading) = &self.reading else { return };
        let page = f32::from(reading.scroll.bounds().size.height) * 0.9;
        let scroll = |by: f32| {
            let most = -reading.scroll.max_offset().y;
            let y = (reading.scroll.offset().y - px(by)).clamp(most, px(0.));
            reading.scroll.set_offset(point(px(0.), y));
        };
        match key {
            "escape" => return self.back(window, cx),
            "j" => return self.step(1, window, cx),
            "k" => return self.step(-1, window, cx),
            "c" => return self.copy_content(cx),
            "l" => return self.copy_link(cx),
            "down" => scroll(60.),
            "up" => scroll(-60.),
            "space" | "pagedown" => scroll(page),
            "pageup" => scroll(-page),
            "home" => scroll(f32::MIN),
            "end" => scroll(f32::MAX),
            _ => return,
        }
        cx.notify();
    }

    pub(crate) fn show_toast(&mut self, said: &'static str, cx: &mut Context<Self>) {
        let hide = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1800)).await;
            this.update(cx, |this, cx| {
                this.toast = None;
                cx.notify();
            })
            .ok();
        });
        self.toast = Some((said, hide));
        cx.notify();
    }

    pub(crate) fn copy(&mut self, text: String, said: &'static str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(said, cx);
    }

    fn copy_link(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.reading.as_ref().map(|r| r.at) else { return };
        let space = &self.snapshot.spaces[self.space];
        let repo = &space.repos[at.0];
        let url = repo.items[at.1].url(space.owner_of(at.0), repo.plain_name());
        self.copy(url, self.clock.lang.link_copied(), cx);
    }

    fn copy_content(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = &self.reading else { return };
        let Some(page) = &reading.page else { return };
        let space = &self.snapshot.spaces[self.space];
        let repo = &space.repos[reading.at.0];
        let item = &repo.items[reading.at.1];
        let text = page.detail.markdown(space.owner_of(reading.at.0), repo, item, &self.clock);
        self.copy(text, self.clock.lang.content_copied(), cx);
    }

    pub(crate) fn copy_list(&mut self, cx: &mut Context<Self>) {
        let text = list_markdown(&self.lines, &self.snapshot.spaces[self.space]);
        self.copy(text, self.clock.lang.list_copied(), cx);
    }

    /// Pictures open in place, known issues and PRs open here, and any other address is copied.
    fn follow(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picture) = url.strip_prefix(github::ZOOM) {
            return self.open_picture(picture, window, cx);
        }
        let space = &self.snapshot.spaces[self.space];
        let known = issue_in(url).and_then(|(owner, repo, id)| space.find(owner, repo, id));
        match known {
            Some(at) => self.visit(at, window, cx),
            None => self.copy(url.to_string(), self.clock.lang.link_copied(), cx),
        }
    }

    /// The buttons that end every header of the panel.
    pub(crate) fn expand_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.clock.lang;
        let (label, icon) =
            if self.big { (lang.shrink(), Icon::Shrink) } else { (lang.expand(), Icon::Expand) };
        ui::icon_button(self.palette, "expand", label, icon, On::Card, true, Some(keys::EXPAND))
            .on_click(cx.listener(|this, _, window, cx| this.expand(window, cx)))
            .test_support()
    }

    pub(crate) fn reader(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let lang = self.clock.lang;
        let reading = self.reading.as_ref()?;
        let list = match self.selected.view {
            View::Status => lang.status(),
            View::History => lang.history(),
            View::Column(c) => lang.column(c),
            View::Shared => lang.shared(),
        };
        let back = match reading.trail.last() {
            Some(&(r, i)) => {
                let repo = &self.snapshot.spaces[self.space].repos[r];
                format!("{} {}", repo.name, repo.items[i].reference())
            }
            None => list.to_string(),
        };
        let step = |id: &'static str, label: &'static str, icon: Icon, by: isize| {
            let on = self.neighbour(by).is_some();
            let keys = if by < 0 { "k" } else { "j" };
            ui::icon_button(p, id, label, icon, On::Card, on, Some(keys)).when(on, |d| {
                d.on_click(cx.listener(move |this, _, window, cx| this.step(by, window, cx)))
            })
        };
        let wide = |id: &'static str, label: &str, icon: Icon, keys: &'static str| {
            ui::button(p, id, label.to_string(), On::Card)
                .px(px(control::PAD))
                .text_size(px(text::MD))
                .child(icon.draw(icon::MD, p.ink))
                .child(label.to_string())
                .tooltip(ui::tip_keys(p, "", keys))
        };
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(52.))
            .px(px(12.))
            .border_b_1()
            .border_color(p.line)
            .child(
                wide("back", &back, Icon::Back, "escape")
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
                    .test_support(),
            )
            .child(step("previous", lang.previous(), Icon::Above, -1).test_support())
            .child(step("next", lang.next(), Icon::Open, 1).test_support())
            .child(div().flex_1())
            .child(
                wide("copy-content", lang.copy_content(), Icon::Copy, "c")
                    .on_click(cx.listener(|this, _, _, cx| this.copy_content(cx)))
                    .test_support(),
            )
            .child(
                wide("copy-link", lang.copy_link(), Icon::Link, "l")
                    .on_click(cx.listener(|this, _, _, cx| this.copy_link(cx)))
                    .test_support(),
            )
            .child(self.expand_button(cx));
        let (x, y) = reading.from;
        let shown = SharedString::from(format!("reading/{}", self.full_name(reading.at)));
        let aside = self.aside(reading, cx);
        let two = !aside.is_empty();
        let body = div()
            .id("reading")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&reading.scroll)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(36.))
                    .px(px(28.))
                    .pt(px(22.))
                    .pb(px(50.))
                    .when(!two, |d| d.justify_center())
                    .child(self.article(reading, cx))
                    .when(two, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w(px(280.))
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .children(aside),
                        )
                    }),
            );
        let body = div().relative().flex_1().min_h_0().child(body).with_animation(
            shown,
            ease(motion::BASE),
            move |d, t| d.left(px(x * (1. - t))).top(px(y * (1. - t))).opacity(t),
        );
        Some(div().size_full().flex().flex_col().child(header).child(body).into_any_element())
    }

    fn article(&self, reading: &Reading, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let lang = self.clock.lang;
        let space = &self.snapshot.spaces[self.space];
        let repo = &space.repos[reading.at.0];
        let item = &repo.items[reading.at.1];
        let (icon, tone) = Icon::of(item);
        let detail = reading.page.as_ref().map(|page| &page.detail);
        let mut facts = vec![match item.kind {
            Kind::Pr | Kind::Issue => format!("{} #{}", repo.name, item.id),
            _ => format!("{} {}", repo.name, item.id),
        }];
        facts.extend(detail.map(|d| d.author.clone()).filter(|a| !a.is_empty()));
        facts.push(happened(item, &self.clock));
        facts.extend(lifespan(item, &self.clock));
        if let Some(d) = detail.filter(|d| d.added + d.removed > 0) {
            facts.push(format!("+{} −{}", d.added, d.removed));
        }
        let label = |text: &String| ui::badge(p, text.clone(), None);
        let copy = |n: usize| format!("{} {}", lang.copy(), n + 1);
        let title = div()
            .flex()
            .gap(px(12.))
            .text_size(px(text::XL))
            .line_height(px(text::LINE_XL))
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().flex_none().pt(px(5.)).child(icon.draw(icon::LG, p.tone(tone))))
            .child(div().min_w_0().child(item.title.clone()));
        let meta = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(14.))
            .gap_y(px(6.))
            .mt(px(8.))
            .mb(px(16.))
            .text_size(px(text::SM))
            .text_color(p.mid)
            .children(facts)
            .children(item.labels.iter().map(label));
        let article =
            div().flex_1().min_w_0().max_w(px(TEXT_W)).overflow_hidden().child(title).child(meta);
        let Some(page) = &reading.page else {
            // Lines where the text will be, while it is read.
            let lines = [0.94, 1., 0.88, 0.97, 0.6].into_iter().enumerate();
            let lines = lines.map(|(n, wide)| ui::skeleton(p, ("awaited", n), relative(wide)));
            return article.child(
                div()
                    .id("text-awaited")
                    .role(Role::Status)
                    .aria_label(lang.loading())
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .pt(px(6.))
                    .children(lines)
                    .test_support(),
            );
        };
        let empty = page.body.is_empty() && matches!(item.kind, Kind::Pr | Kind::Issue);
        article
            .when(empty, |d| d.child(div().text_color(p.mid).child(lang.no_description())))
            .children(self.text("body".into(), &page.body, reading, page, cx))
            .children(page.comments.iter().enumerate().map(|(n, text)| {
                let comment = &page.detail.comments[n];
                let resolved = comment.resolved == Some(true);
                let outdated = comment.outdated == Some(true);
                div()
                    .mt(px(18.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .mb(px(8.))
                            .text_size(px(text::SM))
                            .text_color(p.mid)
                            .child(
                                div()
                                    .text_color(if resolved { p.mid } else { p.ink })
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(comment.author.clone()),
                            )
                            .child(lang.ago(&self.clock.age(comment.at)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_x(px(8.))
                                    .gap_y(px(4.))
                                    .children(
                                        comment.path.as_ref().map(|path| {
                                            div().min_w_0().truncate().child(path.clone())
                                        }),
                                    )
                                    .when(resolved, |d| {
                                        d.child(ui::badge(p, lang.resolved(), None))
                                    })
                                    .when(outdated, |d| {
                                        d.child(ui::badge(p, lang.outdated(), None))
                                    }),
                            )
                            .child(
                                ui::button(p, ("copy-comment", n), copy(n), On::Card)
                                    .h(px(control::SM))
                                    .px(px(8.))
                                    .child(Icon::Copy.draw(icon::SM, p.mid))
                                    .child(lang.copy())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let page =
                                            this.reading.as_ref().and_then(|r| r.page.as_ref());
                                        let Some(page) = page else { return };
                                        let text = page.detail.comments[n].markdown(&this.clock);
                                        this.copy(text, this.clock.lang.comment_copied(), cx)
                                    }))
                                    .test_support(),
                            ),
                    )
                    .child(div().when(resolved, |d| d.opacity(0.7)).children(self.text(
                        format!("comment/{n}"),
                        text,
                        reading,
                        page,
                        cx,
                    )))
            }))
    }

    fn text(
        &self,
        id: String,
        pieces: &[Piece],
        reading: &Reading,
        page: &Page,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.palette;
        let one = |(n, piece): (usize, &Piece)| {
            let id = SharedString::from(format!("{id}/{n}"));
            match piece {
                Piece::Text(text) => {
                    // Pictures in a table shrink to fit it; a wide table of text scrolls instead.
                    let in_table = |l: &str| l.starts_with('|') && l.contains(github::ZOOM);
                    let framed = text.lines().any(|l| in_table(l.trim_start()));
                    let pictures = page.pictures.clone();
                    let view = cx.weak_entity();
                    // The text keeps its own state, so its id has to say which item it is.
                    let key = SharedString::from(format!("{}/{id}", self.full_name(reading.at)));
                    TextView::markdown(key, text.clone())
                        .style(text_style(p, !framed))
                        .blockquote_style(
                            StyleRefinement::default()
                                .border_0()
                                .bg(p.soft)
                                .rounded(px(radius::MD))
                                .px(px(14.))
                                .py(px(8.))
                                .text_color(p.ink),
                        )
                        .inline_code_style(StyleRefinement::default().bg(p.soft))
                        .markdown_extensions(alerts(p, self.clock.lang))
                        .selectable(true)
                        .image_source(move |url| pictures.source(url))
                        .on_link_click(move |url, _, window, cx| {
                            view.update(cx, |this, cx| this.follow(url, window, cx)).ok();
                        })
                        .text_size(px(text::BASE))
                        .line_height(px(text::LINE_READING))
                        .into_any_element()
                }
                Piece::Fold { title, open, inner } => {
                    let open = *open != reading.flipped.contains(&id);
                    let content = open.then(|| self.text(id.to_string(), inner, reading, page, cx));
                    div()
                        .my(px(8.))
                        .rounded(px(radius::MD))
                        .border_1()
                        .border_color(p.line)
                        .child(self.fold(id, title.clone(), open, cx))
                        .children(content.map(|c| div().px(px(14.)).pb(px(12.)).children(c)))
                        .into_any_element()
                }
            }
        };
        pieces.iter().enumerate().map(one).collect()
    }

    fn fold(
        &self,
        id: SharedString,
        title: SharedString,
        open: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette;
        div()
            .id(id.clone())
            .role(Role::Button)
            .aria_label(title.clone())
            .aria_expanded(open)
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(36.))
            .px(px(control::PAD))
            .pressable(p, On::Card)
            .child(if open { Icon::Open } else { Icon::Closed }.draw(icon::MD, p.mid))
            .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(title))
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(reading) = &mut this.reading else { return };
                if !reading.flipped.remove(&id) {
                    reading.flipped.insert(id.clone());
                }
                cx.notify();
            }))
            .test_support()
    }

    fn card(&self) -> Div {
        div().rounded(px(radius::LG)).bg(self.palette.soft).p(px(14.)).text_size(px(text::MD))
    }

    /// Another item, opened with one click.
    fn jump(
        &self,
        id: String,
        at: (usize, usize),
        text: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let item = &self.snapshot.spaces[self.space].repos[at.0].items[at.1];
        let (icon, tone) = Icon::of(item);
        div()
            .id(SharedString::from(id))
            .role(Role::Button)
            .aria_label(text.clone())
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(control::SM))
            .px(px(6.))
            .pressable(p, On::Soft)
            .child(icon.draw(icon::MD, p.tone(tone)))
            .child(div().flex_1().min_w_0().truncate().child(text))
            .on_click(cx.listener(move |this, _, window, cx| this.visit(at, window, cx)))
    }

    /// What helps to decide about the item: pictures, relations, failures and changes.
    fn aside(&self, reading: &Reading, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let lang = self.clock.lang;
        let space = &self.snapshot.spaces[self.space];
        let repo = &space.repos[reading.at.0];
        let item = &repo.items[reading.at.1];
        let mut out = vec![];
        let Some(page) = &reading.page else { return out };
        let heading = |text: String| div().font_weight(FontWeight::SEMIBOLD).child(text);

        let shots: Vec<_> = page
            .shots
            .iter()
            .enumerate()
            .filter_map(|(n, url)| match page.pictures.get(url) {
                Picture::Missing => None,
                Picture::Loading => Some((n, url, None)),
                Picture::Ready { image, .. } => Some((n, url, Some(image))),
            })
            .map(|(n, url, image)| {
                let url = url.clone();
                div()
                    .id(("shot", n))
                    .role(Role::Button)
                    .aria_label(lang.picture(n + 1))
                    .h(px(150.))
                    .p(px(8.))
                    .rounded(px(radius::MD))
                    .bg(p.soft)
                    .border_1()
                    .border_color(p.line)
                    .cursor_pointer()
                    .hover(|d| d.border_color(p.mid))
                    .active(|d| d.bg(p.line))
                    .children(image.map(whole))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_picture(&url, window, cx)),
                    )
                    .test_support()
            })
            .collect();
        if !shots.is_empty() {
            out.push(div().grid().grid_cols(2).gap(px(10.)).children(shots).into_any_element());
        }

        for package in page.detail.audited() {
            let Some(at) = space.solved(package, Some(reading.at)) else { continue };
            let (other, fix) = (&space.repos[at.0], &space.repos[at.0].items[at.1]);
            let place = format!("{} {}", other.name, fix.reference());
            let text = format!("{place}: {}", fix.title);
            let said = format!("{package} {}", lang.already_fixed_in(&place));
            let jump = self.jump(format!("solved/{package}"), at, text, cx).test_support();
            out.push(self.card().child(heading(said)).child(jump).into_any_element());
        }

        let mono = cx.theme().mono_font_family.clone();
        const SHOWN_SHARED: usize = 4;
        let clashes = repo.clashes().into_iter().enumerate().filter_map(|(n, clash)| {
            let own = clash.prs.iter().position(|pr| std::ptr::eq(*pr, item))?;
            let order = clash.prs.iter().enumerate();
            let (place, other) = order.into_iter().find(|(_, pr)| !std::ptr::eq(**pr, item))?;
            let at = repo.items.iter().position(|i| std::ptr::eq(i, *other))?;
            let text = format!("{} {}", other.reference(), other.title);
            let first = if place < own { lang.merge_before() } else { lang.merge_after() };
            let note = if clash.files.len() > 1 {
                format!("{}, {first}", lang.changed_files(clash.files.len()))
            } else {
                first.to_string()
            };
            let jump = self
                .jump(format!("clash/{n}"), (reading.at.0, at), text.clone(), cx)
                .aria_label(format!("{text}, {note}, {}", clash.files.join(", ")))
                .child(div().flex_none().text_color(p.mid).child(note))
                .tooltip(ui::tip_files(p, lang, &clash.files))
                .test_support();
            let extra = clash.files.len().saturating_sub(SHOWN_SHARED);
            let chips = div()
                .id(("clash-files", n))
                .pl(px(30.))
                .pt(px(2.))
                .pb(px(4.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .children(
                    clash
                        .files
                        .iter()
                        .take(SHOWN_SHARED)
                        .map(|path| ui::file_chip(p, mono.clone(), *path, 0)),
                )
                .when(extra > 0, |d| {
                    let more = lang.more(extra);
                    d.child(
                        div()
                            .id(("clash-more", n))
                            .aria_label(more.clone())
                            .text_size(px(text::XS))
                            .text_color(p.mid)
                            .child(more)
                            .test_support(),
                    )
                })
                .tooltip(ui::tip_files(p, lang, &clash.files));
            Some(div().flex().flex_col().child(jump).child(chips))
        });
        let clashes: Vec<_> = clashes.collect();
        if !clashes.is_empty() {
            let card = self.card().child(heading(lang.shares_files().into())).children(clashes);
            out.push(card.into_any_element());
        }

        let unchecked = if item.merged { page.detail.unchecked() } else { vec![] };
        if !unchecked.is_empty() {
            let boxes = unchecked.into_iter().map(|text| {
                div()
                    .flex()
                    .gap(px(8.))
                    .mt(px(4.))
                    .child(div().pt(px(3.)).child(Icon::Unchecked.draw(icon::SM, p.mid)))
                    .child(div().flex_1().min_w_0().child(text.replace(['`', '*'], "")))
            });
            let card = self.card().child(heading(lang.left_unchecked().into())).children(boxes);
            out.push(card.into_any_element());
        }

        for (n, failure) in page.detail.failures.iter().enumerate() {
            let notes = failure.shown().enumerate().map(|(i, note)| {
                div()
                    .id(SharedString::from(format!("note/{n}/{i}")))
                    .mt(px(8.))
                    .max_h(px(220.))
                    .overflow_scroll()
                    .whitespace_nowrap()
                    .font_family(mono.clone())
                    .text_size(px(text::SM))
                    .line_height(px(18.))
                    .child(div().flex().flex_col().children(
                        note.trim_end().lines().map(|l| div().min_h(px(18.)).child(l.to_string())),
                    ))
            });
            let said = heading(lang.failed(&failure.name)).text_color(p.bad);
            let card = self.card().bg(p.bad.opacity(0.08)).child(said).children(notes);
            out.push(card.into_any_element());
        }

        let files = &page.detail.files;
        if !files.is_empty() {
            let list = files.iter().enumerate().map(|(n, file)| {
                let id = SharedString::from(format!("file/{}", file.path));
                let open = reading.flipped.contains(&id);
                div()
                    .child(self.file(id, file, open, cx))
                    .when(open, |d| d.child(self.patch(n, &page.patches[n], cx)))
            });
            let list: Vec<_> = list.collect();
            let label = match page.detail.total_files {
                Some(total) if files.len() < total => lang.changed_files_of(files.len(), total),
                _ => lang.changed_files(files.len()),
            };
            let count = heading(label).mt(px(6.)).mb(px(4.)).px(px(6.));
            out.push(div().child(count).children(list).into_any_element());
        }
        out
    }

    fn file(
        &self,
        id: SharedString,
        file: &File,
        open: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette;
        let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
        let path = SharedString::from(file.path.clone());
        div()
            .id(id.clone())
            .role(Role::Button)
            .aria_label(path.clone())
            .aria_expanded(open)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(control::SM))
            .px(px(6.))
            .text_size(px(text::SM))
            .pressable(p, On::Card)
            .child(if open { Icon::Open } else { Icon::Closed }.draw(icon::MD, p.mid))
            .child(div().flex_none().max_w(px(300.)).truncate().child(name.to_string()))
            .child(div().flex_1().min_w_0().truncate().text_color(p.mid).child(folder.to_string()))
            .child(div().flex_none().text_color(p.ok).child(format!("+{}", file.added)))
            .child(div().flex_none().text_color(p.bad).child(format!("−{}", file.removed)))
            .tooltip(ui::tip(p, path))
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(reading) = &mut this.reading else { return };
                if !reading.flipped.remove(&id) {
                    reading.flipped.insert(id.clone());
                }
                cx.notify();
            }))
            .test_support()
    }

    fn patch(&self, n: usize, lines: &Rc<Vec<SharedString>>, cx: &App) -> AnyElement {
        let p = self.palette;
        if lines.is_empty() {
            let none = div().px(px(30.)).py(px(6.)).text_size(px(text::SM)).text_color(p.mid);
            return none.child(self.clock.lang.no_diff()).into_any_element();
        }
        let height = lines.len().min(DIFF_LINES) as f32 * DIFF_LINE;
        let widest = (0..lines.len()).max_by_key(|&i| lines[i].chars().count());
        let shown = lines.clone();
        let list = uniform_list(("patch", n), lines.len(), move |range: Range<usize>, _, _| {
            let one = |i: usize| {
                let line = &shown[i];
                let color = match line.as_bytes().first() {
                    Some(b'+') => p.ok.opacity(0.13),
                    Some(b'-') => p.bad.opacity(0.11),
                    _ => transparent_black(),
                };
                div()
                    .h(px(DIFF_LINE))
                    .px(px(10.))
                    .whitespace_nowrap()
                    .bg(color)
                    .when(line.starts_with("@@"), |d| d.text_color(p.mid))
                    .child(line.clone())
            };
            range.map(one).collect::<Vec<_>>()
        });
        div()
            .my(px(4.))
            .rounded(px(radius::MD))
            .border_1()
            .border_color(p.line)
            .overflow_hidden()
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(px(text::SM))
            .line_height(px(DIFF_LINE))
            .child(
                list.with_width_from_item(widest)
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .h(px(height)),
            )
            .into_any_element()
    }

    /// Repos stay one click away while the panel takes the whole window.
    pub(crate) fn strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let view = self.selected.view;
        let chosen = self.frame.row_of(self.selected.repo.as_deref());
        // The row is inside what scrolls, so its box scrolls with the names.
        let names = self
            .strip
            .row(p, On::Ground, chosen, self.frames)
            .flex_none()
            .gap(px(4.))
            .children(self.frame.rows.iter().enumerate().map(|(i, row)| {
                let to = Selected { repo: row.repo.clone(), view };
                let on = self.selected == to;
                let mark = row.mark.as_ref().map(|m| m.value.0.draw(icon::MD, p.tone(m.value.1)));
                ui::segment(p, ("strip", i), row.name.clone(), on, On::Ground, self.strip.holds(i))
                    .role(Role::Button)
                    // Names stay in ink: here the icon says the state.
                    .text_color(p.ink)
                    .children(mark)
                    .child(row.name.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_item(window, cx);
                        this.select(to.clone(), window, cx)
                    }))
                    .test_support()
            }));
        div().id("strip").flex_none().flex().overflow_x_scroll().child(names)
    }

    pub(crate) fn toast(&self) -> Option<AnyElement> {
        let p = self.palette;
        let (said, _) = self.toast.as_ref()?;
        let pill = div()
            .id("toast")
            .role(Role::Status)
            .aria_label(*said)
            .px(px(16.))
            .py(px(9.))
            .rounded(px(radius::LG))
            .bg(p.ink)
            .text_color(p.card)
            .shadow(p.shadow(Lift::Overlay))
            .child(*said)
            .test_support();
        let place = div().absolute().bottom(px(28.)).left_0().right_0().flex().justify_center();
        let pill = ui::arrive(pill, SharedString::from(format!("toast/{said}")), (0., 8.));
        Some(deferred(place.child(pill)).with_priority(3).into_any_element())
    }
}

/// Opens the view an item belongs to when it is not in the list on screen.
pub(crate) fn view_of(item: &Item) -> View {
    match item.kind {
        _ if item.is_open(Kind::Pr) => View::Column(Column::Prs),
        _ if item.is_open(Kind::Issue) => View::Column(Column::Issues),
        _ => View::History,
    }
}

/// The picture, complete inside its box. `img` would take the height its width asks for.
fn whole(image: Arc<RenderImage>) -> impl IntoElement {
    let paint = move |room: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
        let place = ObjectFit::Contain.get_bounds(room, image.size(0));
        window.paint_image(place, place, Corners::all(px(4.)), image.clone(), 0, false).ok();
    };
    canvas(|_, _, _| (), paint).size_full()
}

fn text_style(p: Palette, scrolls: bool) -> TextViewStyle {
    let mut table = StyleRefinement::default().border_color(p.line).rounded(px(radius::MD));
    if scrolls {
        table.overflow.x = Some(Overflow::Scroll);
    }
    TextViewStyle::default()
        .heading_font_size(|level, _| match level {
            1 => px(text::HEAD),
            2 => px(text::LG),
            _ => px(text::BASE),
        })
        .code_block(
            StyleRefinement::default()
                .bg(p.soft)
                .rounded(px(radius::MD))
                .p(px(12.))
                .text_size(px(text::SM)),
        )
        .table(table)
        .table_head(StyleRefinement::default().bg(p.soft).text_color(p.ink))
        .table_cell(StyleRefinement::default().px(px(10.)).py(px(5.)))
}

/// The five notices of GitHub, as tinted boxes with their name.
fn alerts(p: Palette, lang: Lang) -> MarkdownExtensions {
    let kinds = [
        ("note", lang.note(), Icon::Info, Tone::Running),
        ("tip", lang.tip(), Icon::Info, Tone::Ok),
        ("important", lang.important(), Icon::Info, Tone::Ink),
        ("warning", lang.warning(), Icon::Attention, Tone::Attention),
        ("caution", lang.caution(), Icon::Bad, Tone::Bad),
    ];
    kinds.into_iter().fold(MarkdownExtensions::default(), |all, (name, title, icon, tone)| {
        let color = p.tone(tone);
        all.block_surface(name, move |_, _| {
            div()
                .flex()
                .flex_col()
                .rounded(px(radius::MD))
                .bg(color.opacity(0.07))
                .px(px(14.))
                .py(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mb(px(4.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color)
                        .child(icon.draw(icon::MD, color))
                        .child(title),
                )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{DECODING, News, PICTURES_AT_ONCE, Picture, bring, parse};
    use crate::{Dashboard, Library};
    use atalaya_core::{Detail, Kind, Lang, Snapshot};
    use atalaya_github::{Fault, Home, Source};
    use futures::channel::mpsc::{UnboundedReceiver, unbounded};
    use gpui_kit::{TestAppContext, VisualTestContext};
    use serde_json::{Value, json};
    use std::{
        collections::HashMap,
        sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };

    fn board() -> Snapshot {
        serde_json::from_str(include_str!("../../../fixtures/board.json")).unwrap()
    }

    /// The reader is closed while the first pictures of a text come, or its words if it has none.
    struct Closing {
        pictures: usize,
        reader: Mutex<Option<UnboundedReceiver<News>>>,
        asked: AtomicUsize,
    }

    impl Source for Closing {
        fn graphql(&self, _: &str) -> Result<Value, Fault> {
            if self.pictures == 0 {
                self.reader.lock().unwrap().take();
            }
            let all = |say: fn(usize) -> String| (0..self.pictures).map(say).collect::<String>();
            let body = all(|n| format!("![foto](https://example.com/{n}.png)\n\n"));
            let html = all(|n| {
                format!(
                    "<img src=\"https://camo.githubusercontent.com/{n}\" data-canonical-src=\"https://example.com/{n}.png\">"
                )
            });
            let none = json!({"pageInfo": {"hasNextPage": false}, "nodes": []});
            Ok(json!({"repository": {"it": {"author": {"login": "ana"}, "body": body,
                "bodyHTML": html, "updatedAt": "2026-01-01T00:00:00Z", "additions": 0,
                "deletions": 0, "comments": none, "reviews": none, "reviewThreads": none}}}))
        }

        fn rest(&self, _: &str) -> Result<String, Fault> {
            Ok("[]".into())
        }

        fn picture(&self, _: &str) -> Result<Vec<u8>, Fault> {
            self.reader.lock().unwrap().take();
            self.asked.fetch_add(1, Ordering::Relaxed);
            Ok(vec![0])
        }
    }

    /// Closes the reader of a text and gives how many pictures it asked for, the text that was kept
    /// and how many pictures stay when its repo leaves the board.
    fn close(pictures: usize) -> (usize, Detail, usize) {
        let folder =
            std::env::temp_dir().join(format!("atalaya-closing-{pictures}-{}", std::process::id()));
        let store = Home { folder: folder.clone() }.store("ana").unwrap();
        let board = board();
        let mut items = board.spaces[0].repos.iter().flat_map(|r| &r.items);
        let item = items.find(|i| i.kind == Kind::Pr).unwrap();
        let (send, reader) = unbounded();
        let source =
            Closing { pictures, reader: Mutex::new(Some(reader)), asked: AtomicUsize::new(0) };
        bring(&source, &store, ("ana", "faro"), item, &HashMap::new(), &send).unwrap();
        let library = Library::beside(&store.board_file());
        let kept = library.read("ana", "faro", item).unwrap();
        store.clean(&board).unwrap();
        let images = std::fs::read_dir(folder.join("accounts/ana/images"));
        let stay = images.map_or(0, |files| files.count());
        std::fs::remove_dir_all(folder).ok();
        (source.asked.into_inner(), kept.expect("the text is kept"), stay)
    }

    #[test]
    fn a_closed_reader_asks_for_no_more_pictures() {
        let (asked, kept, stay) = close(3 * PICTURES_AT_ONCE);
        assert!((1..=PICTURES_AT_ONCE).contains(&asked), "asked for {asked}");
        assert_eq!((kept.as_of, kept.images.len()), (0, asked), "the rest are read next time");
        assert_eq!(stay, 0, "its pictures leave with its repo");
    }

    #[test]
    fn a_closed_reader_keeps_a_whole_text() {
        let (_, kept, _) = close(0);
        assert!(kept.as_of > 0);
    }

    #[gpui_kit::test]
    fn a_closed_reader_decodes_no_picture(cx: &mut TestAppContext) {
        const SHOT: &str = "https://example.com/foto.png";
        let folder = std::env::temp_dir().join(format!("atalaya-turns-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("images")).unwrap();
        image::GrayImage::new(1, 1).save(folder.join("images/foto.png")).unwrap();
        let library = Library::beside(&folder.join("board.json"));
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Dashboard::new(board(), library, Lang::Es, false, window, cx)
        });
        // Every picture waits for its turn until these end.
        let turns: Vec<_> = std::iter::from_fn(|| DECODING.try_acquire()).collect();
        let open = |cx: &mut VisualTestContext| {
            view.update_in(cx, |this, window, cx| this.open_item((0, 0), window, cx));
            cx.run_until_parked();
            let detail = Detail {
                body: format!("![foto]({SHOT})"),
                images: [(SHOT.into(), "foto.png".into())].into(),
                ..Detail::default()
            };
            view.update(cx, |this, cx| this.show(parse(detail, "ana/faro", Kind::Pr), cx));
            cx.run_until_parked();
            view.read_with(cx, |this, _| {
                this.reading.as_ref().unwrap().page.as_ref().unwrap().pictures.clone()
            })
        };
        let left = open(cx);
        assert!(matches!(left.get(SHOT), Picture::Loading));
        let shown = open(cx);
        drop(turns);
        cx.run_until_parked();
        std::fs::remove_dir_all(folder).unwrap();
        assert!(matches!(shown.get(SHOT), Picture::Ready { .. }));
        assert!(!matches!(left.get(SHOT), Picture::Ready { .. }), "nobody frees it any more");
    }
}
