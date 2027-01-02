//! The board kept up to date from GitHub, with few requests and out of the window's thread.
use crate::{
    dashboard::Dashboard,
    icons::Icon,
    keys,
    library::Library,
    theme::{control, icon},
    ui::{self, On},
    updates::Way,
};
use atalaya_core::{Baseline, Clock, Lang, Snapshot, Space, detect};
use atalaya_github::{
    Door, Fault, Home, Own, Pick, Report, Saved, Settings, Source, Store, active, list, newer,
    refresh,
};
use futures::StreamExt;
use gpui_kit::{base::TestSupportExt as _, prelude::*, *};
use std::{
    cmp::Reverse,
    collections::HashSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const IN_VIEW: i64 = 60;
const OUT_OF_VIEW: i64 = 5 * 60;
/// The user may be putting in place what is missing.
const AFTER_CLOSED: Duration = Duration::from_secs(3);
const AFTER_TROUBLE: i64 = 20;
const AFTER_A_LIMIT: i64 = 10 * 60;
/// Requests kept for the user's other tools.
const RESERVE: usize = 1000;
/// Between two looks for a new version of Atalaya.
const VERSION: Duration = Duration::from_secs(24 * 60 * 60);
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
    /// What is kept of the account in use. `None` until the first one is known.
    pub store: Option<Store>,
    pub own: Own,
    pub me: String,
    pub access: Access,
    saved: Arc<Mutex<Saved>>,
    /// Repos of a refresh in progress still to be read for the first time.
    busy: Option<usize>,
    again: bool,
    /// Repos were just chosen and the refresh that reads them has not started.
    pub due: bool,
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
    news: Option<News>,
    baseline: Baseline,
}

/// Says there is a new version when nothing installs it by itself.
struct News {
    way: Way,
    looked: Option<Instant>,
    version: Option<String>,
    look: Task<()>,
}

impl Online {
    /// Notes why GitHub did not answer. A session it turned down has to be renewed by the user.
    fn failed(&mut self, fault: Fault) {
        if matches!(fault, Fault::NoGh | Fault::LoggedOut) {
            self.refused = true;
            self.fault = None;
            let old = self.connect.old.clone().filter(|_| fault == Fault::LoggedOut);
            self.access = Access::Closed(old.unwrap_or(fault));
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
        Fault::Sso => lang.sso(),
        _ => lang.trouble(),
    }
}

fn freshness_details(
    lang: Lang,
    hour: Option<&str>,
    fault: Option<&Fault>,
    gone: &[String],
) -> String {
    let mut details = vec![];
    details.extend(hour.map(|hour| lang.updated_at(hour)));
    match fault {
        Some(Fault::Sso) => details.push(lang.sso_help().into()),
        Some(Fault::Other(why)) => details.push(why.clone()),
        _ => {}
    }
    details.extend(gone.iter().map(|repo| format!("{repo}: {}", Fault::Gone)));
    details.join(". ")
}

/// What was kept of an account, ready to go on with it.
fn open(store: Option<&Store>, account: &str) -> (Own, Saved) {
    let own = store.map(Store::own).unwrap_or_default();
    let mut saved = store.and_then(Store::saved).unwrap_or_else(|| Saved::new(now()));
    // An earlier version noted there whoever refreshed it last.
    if !saved.me.eq_ignore_ascii_case(account) {
        saved.me = account.into();
    }
    if saved.board.spaces.is_empty() {
        let (name, owner) = ("Personal".into(), saved.me.clone());
        saved.board.spaces.push(Space { name, owner, repos: vec![], group: false });
    }
    (own, saved)
}

/// When a board was last known to be right.
fn known_at(saved: &Saved) -> i64 {
    if saved.marks.is_empty() { 0 } else { saved.board.now }
}

fn baseline_of(saved: &Saved) -> Baseline {
    let mut baseline = Baseline::default();
    if !saved.marks.is_empty() {
        let halfway = saved.marks.iter().filter(|(_, mark)| mark.halfway);
        baseline.advance(&saved.board, &halfway.map(|(repo, _)| repo.clone()).collect());
    }
    baseline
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
        let store = home.store(&settings.account);
        let (own, saved) = open(store.as_ref(), &settings.account);
        let at = known_at(&saved);
        let baseline = baseline_of(&saved);
        let (mut board, me) = (saved.board.clone(), saved.me.clone());
        let file = store.as_ref().map(Store::board_file);
        let library = Library::beside(&file.unwrap_or_else(|| home.folder.join("board.json")));
        let online = Online {
            door,
            home,
            settings,
            store,
            own,
            me,
            access: Access::Asking,
            saved: Arc::new(Mutex::new(saved)),
            busy: None,
            again: false,
            due: false,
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
            news: None,
            baseline,
        };
        let (dark, split) = (online.settings.dark, online.settings.split);
        let column_order = online.settings.column_order.clone();
        board.now = now();
        let mut this = Self::new(board, library, chosen.unwrap_or(lang), false, window, cx);
        this.online = Some(online);
        crate::menu::write(
            this.clock.lang,
            this.online.as_ref().map(|o| o.settings.notifications),
            cx,
        );
        this.restore(dark, split, column_order.as_deref(), window, cx);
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
        let (own, now) = (&mut online.own, now());
        if own.last_visit == 0 {
            own.last_visit = now;
        } else if own.last_seen > 0 && now - own.last_seen > AWAY {
            own.last_visit = own.last_seen;
        }
        own.last_seen = now;
        self.keep_own(|_| {});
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

    pub(crate) fn toggle_notifications(&mut self, cx: &mut Context<Self>) {
        let Some(online) = &self.online else { return };
        let on = !online.settings.notifications;
        self.keep(|s| s.notifications = on);
        crate::menu::write(self.clock.lang, Some(on), cx);
        if on {
            cx.show_system_notification(crate::notify::enabled(self.clock.lang));
        }
        cx.notify();
    }

    pub(crate) fn keep_own(&mut self, change: impl FnOnce(&mut Own)) {
        let Some(online) = &mut self.online else { return };
        change(&mut online.own);
        if let Some(Err(error)) = online.store.as_ref().map(|store| store.save_own(&online.own)) {
            eprintln!("atalaya: settings: {error}");
        }
    }

    /// Puts on screen what is kept of the account `gh` has now. What is still being read for
    /// the other one ends in its own store. Returns whether it could.
    pub(crate) fn enter(&mut self, me: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(online) = &mut self.online else { return false };
        if online.store.is_some() && online.me.eq_ignore_ascii_case(me) {
            return true;
        }
        let Some(store) = online.home.store(me) else {
            online.failed(Fault::Other(format!("cannot keep a board for {me:?}")));
            return false;
        };
        let (own, saved) = open(Some(&store), me);
        let mut board = saved.board.clone();
        board.gather();
        self.library = Library::beside(&store.board_file());
        (online.at, online.me) = (known_at(&saved), saved.me.clone());
        online.baseline = baseline_of(&saved);
        (online.own, online.saved) = (own, Arc::new(Mutex::new(saved)));
        online.store = Some(store);
        (online.fault, online.pause) = (None, 0);
        (online.gone, online.created) = (vec![], vec![]);
        self.listed = None;
        self.picker = None;
        if self.commands.is_some() {
            self.close_commands(window, cx);
        }
        self.close_item(window, cx);
        self.keep(|s| s.account = me.into());
        self.note_visit();
        let last_visit = self.online.as_ref().map_or(0, |online| online.own.last_visit);
        self.snapshot = Snapshot { now: now(), last_visit, ..board };
        self.clock = Clock::of(&self.snapshot, self.clock.lang);
        self.open_space(0, window, cx);
        true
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
                if online.own.picks.is_empty() {
                    self.welcome(window, cx);
                } else {
                    self.sync(window, cx);
                }
            }
            Err(fault) => {
                online.access = Access::Closed(fault);
                // The user may be installing it or logging in from a terminal right now.
                online.timer = cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(AFTER_CLOSED).await;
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
                        if !this.enter(&me, window, cx) {
                            return this.schedule(window, cx);
                        }
                        let Some(online) = &mut this.online else { return };
                        if !online.own.picks.is_empty() {
                            return this.sync(window, cx);
                        }
                        let mut picks = active(&all, &me, now());
                        if picks.is_empty() {
                            picks.push(Pick { owner: me.clone(), repos: vec![] });
                        }
                        online.saved.lock().unwrap().me = me.clone();
                        online.me = me;
                        this.keep_own(|own| (own.picks, own.repos_seen) = (picks, now()));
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
        atalaya_github::arrange(&mut board, &online.me, &online.own.picks);
        self.replace(board, window, cx);
    }

    pub(crate) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(online) = &mut self.online else { return };
        let Access::Open(source) = &online.access else { return self.knock(window, cx) };
        if online.busy.is_some() {
            online.again = true;
            return;
        }
        let store = online.store.clone().filter(|_| !online.own.picks.is_empty());
        let Some(store) = store else { return self.welcome(window, cx) };
        (online.busy, online.due) = (Some(0), false);
        online.timer = Task::ready(());
        let (source, saved, home) = (source.clone(), online.saved.clone(), online.home.clone());
        let picks = online.own.picks.clone();
        let (send, mut steps) = futures::channel::mpsc::unbounded::<(Snapshot, usize)>();
        let (chosen, from) = (picks.clone(), online.saved.clone());
        let done = cx.background_spawn(async move {
            let mut saved = saved.lock().unwrap();
            saved.arrange(&picks);
            store.allow(&saved.board);
            let mut step = |board: &Snapshot, left| {
                send.unbounded_send((board.clone(), left)).ok();
            };
            let report = refresh(&*source, &mut saved, now(), &mut step)?;
            store.save(&saved)?;
            store.allow(&saved.board);
            // Before the collaborations are known, some of theirs could go too.
            if saved.mine_at > 0
                && let Err(error) = store.clean(&saved.board)
            {
                home.log(&format!("{} cleaning: {error}", now()));
            }
            Ok((saved.board.clone(), saved.me.clone(), report))
        });
        online.work = cx.spawn_in(window, async move |this, cx| {
            // What the user changed meanwhile wins over what was being read.
            let ours = |this: &Self| {
                this.online.as_ref().is_some_and(|online| Arc::ptr_eq(&online.saved, &from))
            };
            let current = |this: &Self| {
                ours(this) && this.online.as_ref().is_some_and(|o| o.own.picks == chosen)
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
                if ours(this) {
                    let current = current(this);
                    return this.synced(done, current, window, cx);
                }
                // The account changed meanwhile, and this says nothing about the new one.
                if let Some(online) = &mut this.online {
                    (online.busy, online.again) = (None, false);
                }
                this.sync(window, cx);
            })
            .ok();
        });
        cx.notify();
    }

    /// From now on shows new versions, with the command that gets them.
    pub fn announce(&mut self, way: Way) {
        if let Some(online) = &mut self.online {
            let look = Task::ready(());
            online.news = Some(News { way, looked: None, version: None, look });
        }
    }

    fn look_for_version(&mut self, cx: &mut Context<Self>) {
        let Some(Online { news: Some(news), access: Access::Open(source), .. }) = &mut self.online
        else {
            return;
        };
        let clock = cx.background_executor().now();
        if news.looked.is_some_and(|looked| clock - looked < VERSION) {
            return;
        }
        news.looked = Some(clock);
        let source = source.clone();
        let found = cx.background_spawn(async move { newer(&*source, env!("CARGO_PKG_VERSION")) });
        news.look = cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                let Some(online) = &mut this.online else { return };
                let Some(news) = &mut online.news else { return };
                match found {
                    Ok(version) => news.version = version,
                    Err(fault) => {
                        // Without an answer, the next refresh asks again.
                        news.looked = None;
                        online.home.log(&format!("{} version: {fault}", now()));
                    }
                }
                cx.notify();
            })
            .ok();
        });
    }

    pub(crate) fn has_news(&self) -> bool {
        self.online
            .as_ref()
            .and_then(|o| o.news.as_ref())
            .is_some_and(|news| news.version.is_some())
    }

    /// The new version. One click copies the command that gets it.
    pub(crate) fn new_version(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (p, lang) = (self.palette, self.clock.lang);
        let news = self.online.as_ref()?.news.as_ref()?;
        let version = news.version.as_ref()?;
        let (command, says) = ((news.way.command)(version), (news.way.says)(lang));
        let text = format!("Atalaya {version}");
        let chip = ui::button(p, "version", format!("{text}: {says}"), On::Ground)
            .px(px(control::PAD))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.run)
            .child(Icon::Download.draw(icon::SM, p.run))
            .child(text)
            .tooltip(ui::tip(p, says))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy(command.clone(), this.clock.lang.command_copied(), cx)
            }));
        Some(chip.test_support().into_any_element())
    }

    fn synced(
        &mut self,
        done: Result<(Snapshot, String, Report), Fault>,
        current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.clock.lang;
        let Some(online) = &mut self.online else { return };
        online.busy = None;
        online.tried = Some(cx.background_executor().now());
        let again = std::mem::take(&mut online.again) || !current;
        match done {
            Ok((board, me, report)) => {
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
                let failed_keys: HashSet<String> =
                    gone.iter().chain(&failed).map(|(repo, _)| repo.clone()).collect();
                if current {
                    if online.settings.notifications && !window.is_window_active() {
                        let notices = detect(&online.baseline, &board);
                        if let Some(notice) = crate::notify::build(lang, &notices, board.now) {
                            cx.show_system_notification(notice);
                        }
                    }
                    online.baseline.advance(&board, &failed_keys);
                }
                online.gone = gone.into_iter().map(|(repo, _)| repo).collect();
                let faults = failed.into_iter().map(|(_, fault)| fault);
                let worst = faults.min_by_key(|fault| Reverse(fault.reach()));
                if let Some(fault @ (Fault::NoGh | Fault::LoggedOut)) = worst {
                    online.failed(fault);
                    if current {
                        self.replace(board, window, cx);
                    }
                    self.schedule(window, cx);
                    return cx.notify();
                }
                online.connect = Default::default();
                online.fault = worst;
                if online.fault.is_none() {
                    online.at = board.now;
                }
                if current {
                    self.replace(board, window, cx);
                }
                self.look_for_version(cx);
            }
            Err(Fault::Switched(me)) if !online.me.eq_ignore_ascii_case(&me) => {
                if self.enter(&me, window, cx) {
                    return self.sync(window, cx);
                }
            }
            Err(fault) => {
                online.failed(fault);
                if online.refused {
                    self.schedule(window, cx);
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
    pub(crate) fn schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(online) = &mut self.online else { return };
        if online.refused && matches!(online.access, Access::Closed(Fault::Outdated(_))) {
            return self.await_update(window, cx);
        }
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

    /// Waits for a newer `gh` without asking GitHub, which already turned down the session.
    fn await_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(online) = &mut self.online else { return };
        let door = online.door.clone();
        online.timer = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(AFTER_CLOSED).await;
                let door = door.clone();
                if cx.background_spawn(async move { door.updated() }).await.is_ok() {
                    break;
                }
            }
            this.update_in(cx, |this, window, cx| {
                if let Some(online) = &mut this.online {
                    online.connect.old = None;
                }
                this.knock(window, cx);
            })
            .ok();
        });
    }

    /// Puts a newer board on screen, with the same things selected and open.
    fn replace(&mut self, mut board: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        let name = |board: &Snapshot, space: usize, (r, i): (usize, usize)| {
            let space = &board.spaces[space];
            let repo = &space.repos[r];
            (space.owner_of(r).to_string(), repo.plain_name().to_string(), repo.items[i].key())
        };
        let (space, old) = (self.space, &self.snapshot);
        let place = self.reading.as_ref().and_then(|r| self.position(r.at));
        let places = self.reading.as_ref().map(|r| (r.at, r.trail.clone()));
        let places = places.map(|(at, trail)| {
            let trail: Vec<_> = trail.into_iter().map(|at| name(old, space, at)).collect();
            (name(old, space, at), trail)
        });
        let owner = old.spaces[space].owner.clone();
        // By what it is, since its shown name changes when another of the same name comes or goes.
        let chosen = self.selected.repo.as_ref().and_then(|name| {
            let space = &old.spaces[space];
            let r = space.own().iter().position(|r| r.name == **name)?;
            Some((space.owner_of(r).to_string(), space.repos[r].plain_name().to_string()))
        });

        if let Some(online) = &self.online {
            board.last_visit = online.own.last_visit;
        }
        board.now = now();
        board.gather();
        // The first repo of another owner would go unseen from the space there was. What was
        // among all of them stays first, also when only one space is left.
        let first = board.spaces[0].is_all() && !old.spaces[0].is_all();
        let found = if first || old.spaces[space].is_all() {
            Some(0)
        } else {
            board.spaces.iter().position(|s| s.owner == owner)
        };
        self.space = found.unwrap_or(0);
        let old = std::mem::replace(&mut self.snapshot, board);
        cx.background_spawn(async move { drop(old) }).detach();

        let space = &self.snapshot.spaces[self.space];
        let row = |owner: &str, repo: &str| {
            (0..space.repos.len())
                .find(|&r| space.repos[r].plain_name() == repo && space.owner_of(r) == owner)
        };
        let find = |(owner, repo, key): &(String, String, String)| {
            let r = row(owner, repo)?;
            Some((r, space.repos[r].items.iter().position(|i| i.key() == *key)?))
        };
        let places = places
            .map(|(at, trail)| (find(&at), trail.iter().filter_map(find).collect::<Vec<_>>()));
        let chosen = chosen.and_then(|(owner, repo)| row(&owner, &repo));
        let chosen = chosen.and_then(|r| space.own().get(r)).map(|r| r.name.clone().into());
        if found.is_none() || self.selected.repo.is_some() && chosen.is_none() {
            self.selected = crate::dashboard::Selected::home();
        } else {
            self.selected.repo = chosen;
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
        self.snapshot.last_visit = online.own.last_visit;
        self.clock = Clock::of(&self.snapshot, self.clock.lang);
        self.update_board(window, cx);
    }

    /// How many repos the user created since they last looked at the list.
    pub(crate) fn new_repos(&self) -> usize {
        let Some(online) = &self.online else { return 0 };
        let chosen = |full: &str| {
            let (owner, name) = full.split_once('/').unwrap_or_default();
            let of = |p: &Pick| p.owner == owner && p.repos.iter().any(|r| r == name);
            online.own.picks.iter().any(of)
        };
        let new = |(name, at): &&(String, i64)| *at > online.own.repos_seen && !chosen(name);
        online.created.iter().filter(new).count()
    }

    /// Whether a chosen repo is being read or about to be. One GitHub no longer has never is.
    pub(crate) fn is_reading(&self, repo: &str) -> bool {
        let space = &self.snapshot.spaces[self.space];
        let key = space
            .own()
            .iter()
            .position(|r| r.name == repo)
            .map(|r| format!("{}/{}", space.owner_of(r), space.repos[r].plain_name()));
        let reads = |online: &Online| {
            let coming = online.busy.is_some() || online.due || online.fault.is_none();
            key.is_none_or(|key| !online.gone.contains(&key)) && coming
        };
        self.online.as_ref().is_some_and(|o| matches!(o.access, Access::Open(_)) && reads(o))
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
        let details = freshness_details(lang, hour.as_deref(), online.fault.as_ref(), &online.gone);
        // What it shows goes in the name, because a description may be read late or not at all.
        let label = if closed { text.clone() } else { format!("{text}, {}", lang.refresh()) };
        let chip = ui::button(p, "refresh", label, On::Ground)
            .px(px(control::PAD))
            .text_color(tone)
            .when(online.busy.is_some(), |d| d.opacity(0.6))
            .child(icon.draw(icon::SM, tone))
            .child(text)
            .tooltip(ui::tip_keys(p, details, keys::REFRESH))
            .on_click(cx.listener(|this, _, window, cx| this.refresh(window, cx)));
        Some(chip.test_support().into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Fault, Lang, freshness_details, said};

    #[test]
    fn sso_label_and_tooltip_are_localized_without_affecting_other_faults() {
        assert_eq!(said(&Fault::Sso, Lang::En), "SSO required");
        assert_eq!(said(&Fault::Sso, Lang::Es), "Requiere SSO");

        let en = freshness_details(Lang::En, Some("10:00"), Some(&Fault::Sso), &[]);
        assert!(en.contains("gh auth refresh -h github.com"), "{en}");
        let es = freshness_details(Lang::Es, Some("10:00"), Some(&Fault::Sso), &[]);
        assert!(es.contains("Autoriza SSO"), "{es}");
        assert!(es.contains("gh auth refresh -h github.com"), "{es}");

        let other =
            freshness_details(Lang::En, Some("10:00"), Some(&Fault::Other("boom".into())), &[]);
        assert!(other.contains("boom") && !other.contains("gh auth refresh"), "{other}");

        let offline = freshness_details(Lang::En, Some("10:00"), Some(&Fault::Offline), &[]);
        assert!(!offline.contains("gh auth refresh"), "{offline}");
    }
}
