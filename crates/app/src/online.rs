//! The board kept up to date from GitHub, with few requests and out of the window's thread.
use crate::{dashboard::Dashboard, icons::Icon, library::Library};
use atalaya_core::{Clock, Lang, Snapshot, Space};
use atalaya_github::{
    Door, Fault, Home, Pick, Report, Saved, Settings, Source, active, list, refresh,
};
use futures::StreamExt;
use gpui_kit::{base::TestSupportExt as _, component::tooltip::Tooltip, prelude::*, *};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const IN_VIEW: i64 = 60;
const OUT_OF_VIEW: i64 = 5 * 60;
const AFTER_TROUBLE: i64 = 20;
const AFTER_A_LIMIT: i64 = 10 * 60;
/// Requests kept for the user's other tools.
const RESERVE: usize = 1000;
/// Coming back later than this starts a new visit.
const AWAY: i64 = 60 * 60;

pub(crate) enum Access {
    Asking,
    Closed(Fault),
    Open(Arc<dyn Source>),
}

pub(crate) struct Online {
    pub door: Arc<dyn Door>,
    pub home: Home,
    pub settings: Settings,
    pub me: String,
    pub access: Access,
    saved: Arc<Mutex<Saved>>,
    /// Repos of a refresh in progress still to be read for the first time.
    busy: Option<usize>,
    again: bool,
    fault: Option<Fault>,
    /// When it was last asked. The wait counts from here, not from when it is set again.
    tried: Option<Instant>,
    /// Repos on the board that GitHub no longer has.
    gone: Vec<String>,
    /// When the board was last known to be right.
    at: i64,
    /// Too few requests are left until then.
    pause: i64,
    /// GitHub turned down the session `gh` has. Asking again needs something new from the user.
    refused: bool,
    created: Vec<(String, i64)>,
    timer: Task<()>,
    work: Task<()>,
    /// The refresh after choosing repos, which goes on when the list closes.
    pub chosen: Task<()>,
    pub connect: crate::connect::Connect,
}

impl Online {
    /// Notes why GitHub did not answer. A session it turned down has to be renewed by the user.
    fn failed(&mut self, fault: Fault) {
        if matches!(fault, Fault::NoGh | Fault::LoggedOut) {
            self.refused = true;
            self.access = Access::Closed(fault);
        } else {
            self.home.log(&format!("{} {fault}", now()));
            self.fault = Some(fault);
        }
    }
}

pub(crate) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub(crate) fn said(fault: &Fault, lang: Lang) -> &'static str {
    match fault {
        Fault::Offline => lang.offline(),
        Fault::Limited => lang.limited(),
        _ => lang.trouble(),
    }
}

impl Dashboard {
    /// The board of this computer, kept in `home` and refreshed through `door`.
    pub fn online(
        home: Home,
        door: Arc<dyn Door>,
        lang: Lang,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = home.settings();
        let chosen = settings.lang.as_ref().and_then(|code| {
            Lang::ALL.into_iter().find(|lang| lang.code().eq_ignore_ascii_case(code))
        });
        let mut saved = home.saved().unwrap_or_else(|| Saved::new(now()));
        if saved.board.spaces.is_empty() {
            let (name, owner) = ("Personal".into(), saved.me.clone());
            saved.board.spaces.push(Space { name, owner, repos: vec![] });
        }
        let at = if saved.marks.is_empty() { 0 } else { saved.board.now };
        let (mut board, me) = (saved.board.clone(), saved.me.clone());
        let library = Library::beside(&home.board_file());
        let online = Online {
            door,
            home,
            settings,
            me,
            access: Access::Asking,
            saved: Arc::new(Mutex::new(saved)),
            busy: None,
            again: false,
            fault: None,
            tried: None,
            gone: vec![],
            at,
            pause: 0,
            refused: false,
            created: vec![],
            timer: Task::ready(()),
            work: Task::ready(()),
            chosen: Task::ready(()),
            connect: Default::default(),
        };
        let (dark, split) = (online.settings.dark, online.settings.split);
        board.now = now();
        let mut this = Self::new(board, library, chosen.unwrap_or(lang), false, window, cx);
        this.online = Some(online);
        this.restore(dark, split, window, cx);
        this.note_visit();
        this.tell_time(window, cx);
        cx.observe_window_activation(window, |this, window, cx| {
            this.note_visit();
            if window.is_window_active() {
                this.tell_time(window, cx);
            }
            this.schedule(window, cx);
            // The user may have logged in from a terminal.
            let idle = |o: &Online| o.refused && !o.connect.is_busy();
            if window.is_window_active() && this.online.as_ref().is_some_and(idle) {
                this.knock(window, cx);
            }
        })
        .detach();
        this.knock(window, cx);
        this
    }

    /// Notes that the user is here, or just was, and starts a new visit when they come back.
    fn note_visit(&mut self) {
        let Some(online) = &mut self.online else { return };
        let (settings, now) = (&mut online.settings, now());
        if settings.last_visit == 0 {
            settings.last_visit = now;
        } else if settings.last_seen > 0 && now - settings.last_seen > AWAY {
            settings.last_visit = settings.last_seen;
        }
        settings.last_seen = now;
        self.keep(|_| {});
    }

    pub(crate) fn note(&self, fault: &Fault) {
        if let Some(online) = &self.online {
            online.home.log(&format!("{} {fault}", now()));
        }
    }

    pub(crate) fn keep(&mut self, change: impl FnOnce(&mut Settings)) {
        let Some(online) = &mut self.online else { return };
        change(&mut online.settings);
        if let Err(error) = online.home.save_settings(&online.settings) {
            eprintln!("atalaya: settings: {error}");
        }
    }

    /// Asks whether `gh` can be used, and goes on as soon as it can.
    pub(crate) fn knock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(online) = &mut self.online else { return };
        let door = online.door.clone();
        let open = cx.background_spawn(async move { door.open() });
        online.timer = Task::ready(());
        online.work = cx.spawn_in(window, async move |this, cx| {
            let opened = open.await;
            this.update_in(cx, |this, window, cx| this.answered(opened, window, cx)).ok();
        });
    }

    fn answered(
        &mut self,
        opened: Result<Arc<dyn Source>, Fault>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(online) = &mut self.online else { return };
        match opened {
            Ok(source) => {
                // After a refusal the card stays until GitHub takes the session.
                if std::mem::take(&mut online.refused) {
                    online.connect.asked();
                } else {
                    online.connect = Default::default();
                }
                online.access = Access::Open(source);
                if online.settings.picks.is_empty() {
                    self.welcome(window, cx);
                } else {
                    self.sync(window, cx);
                }
            }
            Err(fault) => {
                online.access = Access::Closed(fault);
                // The user may be installing it or logging in from a terminal right now.
                online.timer = cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    this.update_in(cx, |this, window, cx| this.knock(window, cx)).ok();
                });
            }
        }
        cx.notify();
    }

    /// The first time, starts with the repos in use and shows the list to change them.
    fn welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Online { access: Access::Open(source), work, .. }) = &mut self.online else {
            return;
        };
        let source = source.clone();
        let all = cx.background_spawn(async move { list(&*source) });
        *work = cx.spawn_in(window, async move |this, cx| {
            let all = all.await;
            this.update_in(cx, |this, window, cx| {
                let Some(online) = &mut this.online else { return };
                match all {
                    Ok((me, all)) => {
                        let mut picks = active(&all, &me, now());
                        if picks.is_empty() {
                            picks.push(Pick { owner: me.clone(), repos: vec![] });
                        }
                        online.saved.lock().unwrap().me = me.clone();
                        online.me = me;
                        this.keep(|s| (s.picks, s.repos_seen) = (picks, now()));
                        this.arrange(window, cx);
                        this.open_picker(Some(all), window, cx);
                        this.sync(window, cx);
                    }
                    Err(fault) => {
                        online.tried = Some(cx.background_executor().now());
                        online.failed(fault);
                        this.schedule(window, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Shows the repos just chosen before GitHub answers about them.
    pub(crate) fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(online) = &self.online else { return };
        let mut board = self.snapshot.clone();
        atalaya_github::arrange(&mut board, &online.me, &online.settings.picks);
        self.replace(board, window, cx);
    }

    pub(crate) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(online) = &mut self.online else { return };
        let Access::Open(source) = &online.access else { return self.knock(window, cx) };
        if online.busy.is_some() {
            online.again = true;
            return;
        }
        if online.settings.picks.is_empty() {
            return self.welcome(window, cx);
        }
        online.busy = Some(0);
        online.timer = Task::ready(());
        let (source, saved, home) = (source.clone(), online.saved.clone(), online.home.clone());
        let picks = online.settings.picks.clone();
        let (send, mut steps) = futures::channel::mpsc::unbounded::<(Snapshot, usize)>();
        let chosen = picks.clone();
        let done = cx.background_spawn(async move {
            let mut saved = saved.lock().unwrap();
            saved.arrange(&picks);
            let mut step = |board: &Snapshot, left| {
                send.unbounded_send((board.clone(), left)).ok();
            };
            let report = refresh(&*source, &mut saved, now(), &mut step)?;
            home.save(&saved)?;
            Ok((saved.board.clone(), saved.me.clone(), report))
        });
        online.work = cx.spawn_in(window, async move |this, cx| {
            // What the user changed meanwhile wins over what was being read.
            let current = |this: &Self| {
                this.online.as_ref().is_some_and(|online| online.settings.picks == chosen)
            };
            while let Some((board, left)) = steps.next().await {
                this.update_in(cx, |this, window, cx| {
                    if current(this) {
                        this.replace(board, window, cx);
                    }
                    if let Some(online) = &mut this.online {
                        online.busy = Some(left);
                    }
                    cx.notify();
                })
                .ok();
            }
            let done = done.await;
            this.update_in(cx, |this, window, cx| {
                let current = current(this);
                this.synced(done, current, window, cx)
            })
            .ok();
        });
        cx.notify();
    }

    fn synced(
        &mut self,
        done: Result<(Snapshot, String, Report), Fault>,
        current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(online) = &mut self.online else { return };
        online.busy = None;
        online.tried = Some(cx.background_executor().now());
        let again = std::mem::take(&mut online.again) || !current;
        match done {
            Ok((board, me, report)) => {
                online.connect = Default::default();
                online.me = me;
                online.created = report.created;
                online.pause = if report.left < RESERVE { report.resets } else { 0 };
                let (gone, failed): (Vec<_>, Vec<_>) =
                    report.failed.into_iter().partition(|(_, fault)| *fault == Fault::Gone);
                let known = std::mem::take(&mut online.gone);
                for (repo, fault) in gone.iter().chain(&failed) {
                    if !known.contains(repo) {
                        online.home.log(&format!("{} {repo}: {fault}", board.now));
                    }
                }
                online.gone = gone.into_iter().map(|(repo, _)| repo).collect();
                online.fault = failed.into_iter().next().map(|(_, fault)| fault);
                if online.fault.is_none() {
                    online.at = board.now;
                }
                if current {
                    self.replace(board, window, cx);
                }
            }
            Err(fault) => {
                online.failed(fault);
                if online.refused {
                    return cx.notify();
                }
            }
        }
        if window.is_window_active() {
            self.note_visit();
        }
        if again {
            self.sync(window, cx);
        } else {
            self.schedule(window, cx);
        }
        cx.notify();
    }

    /// Sets when to refresh next. Nothing runs in between.
    fn schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(online) = &mut self.online else { return };
        if online.busy.is_some() || !matches!(online.access, Access::Open(_)) {
            return;
        }
        let every = if window.is_window_active() { IN_VIEW } else { OUT_OF_VIEW };
        let clock = cx.background_executor().now();
        let waited = online.tried.map_or(0, |tried| (clock - tried).as_secs() as i64);
        let wait = match &online.fault {
            Some(Fault::Limited) => AFTER_A_LIMIT - waited,
            Some(Fault::Offline) => AFTER_TROUBLE.max(every / 3) - waited,
            Some(_) => every - waited,
            None => online.at + every - now(),
        };
        let wait = wait.max(online.pause - now()).max(0) as u64;
        online.timer = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(wait)).await;
            this.update_in(cx, |this, window, cx| this.sync(window, cx)).ok();
        });
    }

    /// Puts a newer board on screen, with the same things selected and open.
    fn replace(&mut self, mut board: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        let name = |board: &Snapshot, space: usize, (r, i): (usize, usize)| {
            let space = &board.spaces[space];
            let repo = &space.repos[r];
            (space.owner_of(r).to_string(), repo.name.clone(), repo.items[i].key())
        };
        let (space, old) = (self.space, &self.snapshot);
        let place = self.reading.as_ref().and_then(|r| self.position(r.at));
        let places = self.reading.as_ref().map(|r| (r.at, r.trail.clone()));
        let places = places.map(|(at, trail)| {
            let trail: Vec<_> = trail.into_iter().map(|at| name(old, space, at)).collect();
            (name(old, space, at), trail)
        });
        let owner = old.spaces[space].owner.clone();

        if let Some(online) = &self.online {
            board.last_visit = online.settings.last_visit;
        }
        board.now = now();
        let found = board.spaces.iter().position(|s| s.owner == owner);
        self.space = found.unwrap_or(0);
        let old = std::mem::replace(&mut self.snapshot, board);
        cx.background_spawn(async move { drop(old) }).detach();

        let space = &self.snapshot.spaces[self.space];
        let find = |(owner, repo, key): &(String, String, String)| {
            let r = (0..space.repos.len())
                .find(|&r| space.repos[r].name == *repo && space.owner_of(r) == owner)?;
            Some((r, space.repos[r].items.iter().position(|i| i.key() == *key)?))
        };
        let places = places
            .map(|(at, trail)| (find(&at), trail.iter().filter_map(find).collect::<Vec<_>>()));
        let gone = |repo: &SharedString| !space.own().iter().any(|r| r.name == **repo);
        if found.is_none() || self.selected.repo.as_ref().is_some_and(gone) {
            self.selected = crate::dashboard::Selected::home();
        }
        match places {
            Some((Some(at), trail)) if found.is_some() => {
                if let Some(reading) = &mut self.reading {
                    (reading.at, reading.trail) = (at, trail);
                    reading.place = place.or(reading.place);
                }
            }
            Some(_) => self.close_item(window, cx),
            None => {}
        }
        self.clock = Clock::of(&self.snapshot, self.clock.lang);
        self.update_board(window, cx);
        self.renew(cx);
    }

    /// Ages and periods move on although nothing was read.
    fn tell_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(online) = &self.online else { return };
        self.snapshot.now = now();
        self.snapshot.last_visit = online.settings.last_visit;
        self.clock = Clock::of(&self.snapshot, self.clock.lang);
        self.update_board(window, cx);
    }

    /// How many repos the user created since they last looked at the list.
    pub(crate) fn new_repos(&self) -> usize {
        let Some(online) = &self.online else { return 0 };
        let chosen = |full: &str| {
            let (owner, name) = full.split_once('/').unwrap_or_default();
            let of = |p: &Pick| p.owner == owner && p.repos.iter().any(|r| r == name);
            online.settings.picks.iter().any(of)
        };
        let new = |(name, at): &&(String, i64)| *at > online.settings.repos_seen && !chosen(name);
        online.created.iter().filter(new).count()
    }

    /// When the board was last right, or what is wrong. One click refreshes it.
    pub(crate) fn freshness(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (p, lang) = (self.palette, self.clock.lang);
        let online = self.online.as_ref()?;
        let hour = (online.at > 0).then(|| self.clock.hour(online.at));
        let closed = matches!(online.access, Access::Closed(_));
        let trouble = online.fault.as_ref().map(|fault| said(fault, lang));
        let (icon, tone, text) = match (online.busy, trouble) {
            _ if closed => (Icon::Attention, p.attention, lang.connect().to_string()),
            (Some(left), _) if left > 0 => (Icon::Refresh, p.mid, lang.reading_repos(left)),
            (None, Some(trouble)) => (Icon::Attention, p.attention, trouble.to_string()),
            _ => (Icon::Refresh, p.mid, hour.clone().unwrap_or_else(|| lang.loading().into())),
        };
        let mut details = vec![];
        details.extend(hour.map(|hour| lang.updated_at(&hour)));
        if let Some(Fault::Other(why)) = &online.fault {
            details.push(why.clone());
        }
        details.extend(online.gone.iter().map(|repo| format!("{repo}: {}", Fault::Gone)));
        let details = details.join(". ");
        let label = if closed { lang.connect() } else { lang.refresh() };
        let chip = div()
            .id("refresh")
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(34.))
            .px(px(10.))
            .rounded(px(9.))
            .cursor_pointer()
            .text_color(tone)
            .hover(|d| d.bg(p.card))
            .when(online.busy.is_some(), |d| d.opacity(0.6))
            .child(icon.draw(15., tone))
            .child(text)
            .when(!details.is_empty(), |d| {
                d.tooltip(move |window, cx| Tooltip::new(details.clone()).build(window, cx))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if closed {
                    this.show_connect(cx);
                } else {
                    this.sync(window, cx);
                }
            }));
        Some(chip.test_support().into_any_element())
    }
}
