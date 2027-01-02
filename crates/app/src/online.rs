//! The board kept up to date from GitHub, with few requests and out of the window's thread.
use crate::{
    dashboard::Dashboard,
    icons::Icon,
    keys,
    library::Library,
    menu::MenuToggles,
    theme::{control, icon},
    tray::{TrayFreshness, TrayView},
    ui::{self, On},
    updates::Way,
};
use atalaya_core::{Baseline, Clock, Lang, Snapshot, Space, TraySummary, detect};
use atalaya_github::{
    Door, Fault, Home, Listed, Own, Pick, Report, Saved, Settings, Source, Store, active, list,
    newer, refresh,
};
use futures::StreamExt;
use gpui_kit::{base::TestSupportExt as _, prelude::*, *};
use std::{
    cmp::Reverse,
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const IN_VIEW: i64 = 60;
pub(crate) const OUT_OF_VIEW: i64 = 5 * 60;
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

/// One-way notifications from `LiveSession` to any open `Dashboard` view.
pub(crate) enum LiveEvent {
    BoardUpdated,
    AccountSwitched,
    OpenPicker(Option<Vec<Listed>>),
    StateChanged,
}

/// App-level GitHub polling session that outlives closing and reopening the main window.
pub struct LiveSession {
    pub(crate) door: Arc<dyn Door>,
    pub(crate) home: Home,
    pub(crate) settings: Settings,
    /// What is kept of the account in use. `None` until the first one is known.
    pub(crate) store: Option<Store>,
    pub(crate) own: Own,
    pub(crate) me: String,
    pub(crate) access: Access,
    saved: Arc<Mutex<Saved>>,
    /// Latest board snapshot kept for instant window reopen without locking `saved`.
    pub(crate) board: Snapshot,
    /// Repos of a refresh in progress still to be read for the first time.
    pub(crate) busy: Option<usize>,
    again: bool,
    /// Repos were just chosen and the refresh that reads them has not started.
    pub(crate) due: bool,
    pub(crate) fault: Option<Fault>,
    /// When it was last asked. The wait counts from here, not from when it is set again.
    tried: Option<Instant>,
    /// Repos on the board that GitHub no longer has.
    pub(crate) gone: Vec<String>,
    /// When the board was last known to be right.
    pub(crate) at: i64,
    /// Too few requests are left until then.
    pause: i64,
    /// GitHub turned down the session `gh` has. Asking again needs something new from the user.
    pub(crate) refused: bool,
    pub(crate) created: Vec<(String, i64)>,
    timer: Task<()>,
    work: Task<()>,
    welcoming: bool,
    /// The refresh after choosing repos, which goes on when the list closes.
    pub(crate) chosen: Task<()>,
    pub(crate) connect: crate::connect::Connect,
    pub(crate) news: Option<News>,
    baseline: Baseline,
    pub(crate) has_window: bool,
    pub(crate) window_active: bool,
    pub(crate) lang: Lang,
}

impl EventEmitter<LiveEvent> for LiveSession {}

/// Says there is a new version when nothing installs it by itself.
pub(crate) struct News {
    pub(crate) way: Way,
    looked: Option<Instant>,
    pub(crate) version: Option<String>,
    look: Task<()>,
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

fn closed_fault_label(fault: &Fault, lang: Lang) -> String {
    match fault {
        Fault::NoGh | Fault::Outdated(_) | Fault::LoggedOut => lang.connect().into(),
        other => said(other, lang).into(),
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

impl LiveSession {
    pub fn new(home: Home, door: Arc<dyn Door>, lang: Lang) -> Self {
        let settings = home.settings();
        let chosen = settings.lang.as_ref().and_then(|code| {
            Lang::ALL.into_iter().find(|lang| lang.code().eq_ignore_ascii_case(code))
        });
        let store = home.store(&settings.account);
        let (own, saved) = open(store.as_ref(), &settings.account);
        let at = known_at(&saved);
        let baseline = baseline_of(&saved);
        let (mut board, me) = (saved.board.clone(), saved.me.clone());
        board.now = now();
        board.last_visit = own.last_visit;
        board.gather();
        Self {
            door,
            home,
            settings,
            store,
            own,
            me,
            access: Access::Asking,
            saved: Arc::new(Mutex::new(saved)),
            board,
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
            welcoming: false,
            chosen: Task::ready(()),
            connect: Default::default(),
            news: None,
            baseline,
            has_window: false,
            window_active: false,
            lang: chosen.unwrap_or(lang),
        }
    }

    pub(crate) fn board_file(&self) -> PathBuf {
        self.store
            .as_ref()
            .map(Store::board_file)
            .unwrap_or_else(|| self.home.folder.join("board.json"))
    }

    pub(crate) fn menu_toggles(&self) -> MenuToggles {
        MenuToggles { notifications: self.settings.notifications, tray: self.settings.tray }
    }

    pub fn last_updated(&self) -> i64 {
        self.at
    }

    pub fn is_refreshing(&self) -> bool {
        self.busy.is_some()
    }

    /// From now on shows new versions, with the command that gets them. No-op if already set.
    pub fn announce(&mut self, way: Way) {
        if self.news.is_some() {
            return;
        }
        let look = Task::ready(());
        self.news = Some(News { way, looked: None, version: None, look });
    }

    pub(crate) fn set_lang(&mut self, lang: Lang, cx: &mut Context<Self>) {
        self.lang = lang;
        let code = lang.code().to_lowercase();
        self.keep(|s| s.lang = Some(code));
        cx.notify();
    }

    pub(crate) fn note(&self, fault: &Fault) {
        self.home.log(&format!("{} {fault}", now()));
    }

    pub(crate) fn keep(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        if let Err(error) = self.home.save_settings(&self.settings) {
            eprintln!("atalaya: settings: {error}");
        }
    }

    pub(crate) fn keep_own(&mut self, change: impl FnOnce(&mut Own)) {
        change(&mut self.own);
        if let Some(Err(error)) = self.store.as_ref().map(|store| store.save_own(&self.own)) {
            eprintln!("atalaya: settings: {error}");
        }
    }

    /// Notes that the user is here, or just was, and starts a new visit when they come back.
    pub(crate) fn note_visit(&mut self) {
        let now = now();
        if self.own.last_visit == 0 {
            self.own.last_visit = now;
        } else if self.own.last_seen > 0 && now - self.own.last_seen > AWAY {
            self.own.last_visit = self.own.last_seen;
        }
        self.own.last_seen = now;
        self.keep_own(|_| {});
    }

    fn set_board(&mut self, mut board: Snapshot) {
        board.last_visit = self.own.last_visit;
        board.now = now();
        board.gather();
        self.board = board;
    }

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

    /// Builds the current tray view with strict freshness priority (`Closed` before `Unknown`).
    pub fn tray_view(&self) -> TrayView {
        let mut board = self.board.clone();
        board.now = now();
        let clock = Clock::of(&board, self.lang);
        let summary = TraySummary::from_snapshot(&board, &clock);
        let freshness = match &self.access {
            Access::Closed(fault) => {
                TrayFreshness::Stale { fault: Some(closed_fault_label(fault, self.lang)) }
            }
            _ if self.fault.as_ref().is_some_and(|f| f.reach() > 0) => {
                let why = self.fault.as_ref().map(|f| said(f, self.lang).into());
                TrayFreshness::Stale { fault: why }
            }
            _ if self.at == 0 => TrayFreshness::Unknown,
            _ => TrayFreshness::Fresh,
        };
        let repo_fault = if let Some(fault) = self.fault.as_ref().filter(|f| f.reach() == 0) {
            Some(match fault {
                Fault::Other(why) => why.clone(),
                _ => said(fault, self.lang).into(),
            })
        } else if !self.gone.is_empty() {
            Some(
                self.gone
                    .iter()
                    .map(|repo| format!("{repo}: {}", Fault::Gone))
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        } else {
            None
        };
        let has_picks = self.own.picks.iter().any(|p| !p.repos.is_empty());
        let configured = has_picks || matches!(self.access, Access::Asking);
        TrayView { summary, freshness, repo_fault, lang: self.lang, configured }
    }

    /// Called when a `Dashboard` window attaches to this session.
    pub(crate) fn attach_window(&mut self, active: bool, cx: &mut Context<Self>) {
        self.has_window = true;
        self.window_active = active;
        self.note_visit();
        match &self.access {
            Access::Asking => self.knock(cx),
            Access::Closed(Fault::Outdated(_)) if self.refused => self.await_update(cx),
            Access::Closed(_) if !self.connect.is_busy() => self.knock(cx),
            Access::Closed(_) => {}
            Access::Open(_) => {
                if self.own.picks.is_empty() && self.busy.is_none() {
                    self.welcome(cx);
                } else {
                    self.schedule(cx);
                }
            }
        }
        cx.notify();
    }

    /// Called when the main window closes while the session keeps running in the tray.
    pub(crate) fn detach_window(&mut self, cx: &mut Context<Self>) {
        self.has_window = false;
        self.window_active = false;
        if self.welcoming {
            self.work = Task::ready(());
            self.welcoming = false;
        }
        match &self.access {
            Access::Open(_) => self.schedule(cx),
            Access::Closed(Fault::Outdated(_)) if self.refused => self.await_update(cx),
            Access::Closed(_) if !self.connect.is_busy() => self.schedule_reknock(cx),
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn window_activated(&mut self, active: bool, cx: &mut Context<Self>) {
        self.window_active = active;
        self.note_visit();
        self.schedule(cx);
        // The user may have logged in from a terminal.
        if active && self.refused && !self.connect.is_busy() {
            self.knock(cx);
        }
    }

    /// Puts on screen what is kept of the account `gh` has now. What is still being read for
    /// the other one ends in its own store. Returns whether it could.
    pub(crate) fn enter(&mut self, me: &str, cx: &mut Context<Self>) -> bool {
        if self.store.is_some() && self.me.eq_ignore_ascii_case(me) {
            return true;
        }
        let Some(store) = self.home.store(me) else {
            self.failed(Fault::Other(format!("cannot keep a board for {me:?}")));
            cx.emit(LiveEvent::StateChanged);
            cx.notify();
            return false;
        };
        let (own, saved) = open(Some(&store), me);
        let board = saved.board.clone();
        (self.at, self.me) = (known_at(&saved), saved.me.clone());
        self.baseline = baseline_of(&saved);
        (self.own, self.saved) = (own, Arc::new(Mutex::new(saved)));
        self.store = Some(store);
        (self.fault, self.pause) = (None, 0);
        (self.gone, self.created) = (vec![], vec![]);
        self.keep(|s| s.account = me.into());
        self.note_visit();
        self.set_board(board);
        cx.emit(LiveEvent::AccountSwitched);
        cx.notify();
        true
    }

    /// Recomputes `self.board` from `self.own.picks` without emitting `BoardUpdated`.
    pub(crate) fn arrange_board(&mut self) -> Snapshot {
        let mut board = self.board.clone();
        atalaya_github::arrange(&mut board, &self.me, &self.own.picks);
        self.set_board(board);
        self.board.clone()
    }

    /// Shows the repos just chosen before GitHub answers about them.
    pub(crate) fn arrange(&mut self, cx: &mut Context<Self>) {
        self.arrange_board();
        cx.emit(LiveEvent::BoardUpdated);
        cx.notify();
    }

    fn closed_wait(&self) -> Duration {
        if self.has_window { AFTER_CLOSED } else { Duration::from_secs(OUT_OF_VIEW as u64) }
    }

    fn schedule_reknock(&mut self, cx: &mut Context<Self>) {
        let wait = self.closed_wait();
        self.timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| this.knock(cx)).ok();
        });
    }

    /// Asks whether `gh` can be used, and goes on as soon as it can.
    pub(crate) fn knock(&mut self, cx: &mut Context<Self>) {
        let door = self.door.clone();
        let open = cx.background_spawn(async move { door.open() });
        self.timer = Task::ready(());
        self.welcoming = false;
        self.work = cx.spawn(async move |this, cx| {
            let opened = open.await;
            this.update(cx, |this, cx| this.answered(opened, cx)).ok();
        });
    }

    fn answered(&mut self, opened: Result<Arc<dyn Source>, Fault>, cx: &mut Context<Self>) {
        match opened {
            Ok(source) => {
                // After a refusal the card stays until GitHub takes the session.
                if std::mem::take(&mut self.refused) {
                    self.connect.asked();
                } else {
                    self.connect = Default::default();
                }
                self.access = Access::Open(source);
                if self.own.picks.is_empty() {
                    if self.has_window {
                        self.welcome(cx);
                    }
                } else {
                    self.sync(cx);
                }
            }
            Err(fault) => {
                self.access = Access::Closed(fault);
                // The user may be installing it or logging in from a terminal right now.
                self.schedule_reknock(cx);
            }
        }
        cx.emit(LiveEvent::StateChanged);
        cx.notify();
    }

    /// The first time, starts with the repos in use and shows the list to change them.
    fn welcome(&mut self, cx: &mut Context<Self>) {
        let Access::Open(source) = &self.access else { return };
        let source = source.clone();
        let all = cx.background_spawn(async move { list(&*source) });
        self.welcoming = true;
        self.work = cx.spawn(async move |this, cx| {
            let all = all.await;
            this.update(cx, |this, cx| {
                this.welcoming = false;
                match all {
                    Ok((me, all)) => {
                        if !this.enter(&me, cx) {
                            return this.schedule(cx);
                        }
                        if !this.own.picks.is_empty() {
                            return this.sync(cx);
                        }
                        let mut picks = active(&all, &me, now());
                        if picks.is_empty() {
                            picks.push(Pick { owner: me.clone(), repos: vec![] });
                        }
                        this.me = me;
                        this.keep_own(|own| (own.picks, own.repos_seen) = (picks, now()));
                        this.arrange(cx);
                        if this.has_window {
                            cx.emit(LiveEvent::OpenPicker(Some(all)));
                        }
                        this.sync(cx);
                    }
                    Err(fault) => {
                        this.tried = Some(cx.background_executor().now());
                        this.failed(fault);
                        this.schedule(cx);
                    }
                }
                cx.emit(LiveEvent::StateChanged);
                cx.notify();
            })
            .ok();
        });
    }

    pub(crate) fn sync(&mut self, cx: &mut Context<Self>) {
        let Access::Open(source) = &self.access else { return self.knock(cx) };
        if self.busy.is_some() {
            self.again = true;
            return;
        }
        let store = self.store.clone().filter(|_| !self.own.picks.is_empty());
        let Some(store) = store else {
            if self.has_window {
                self.welcome(cx);
            }
            return;
        };
        (self.busy, self.due) = (Some(0), false);
        self.timer = Task::ready(());
        self.welcoming = false;
        let (source, saved, home) = (source.clone(), self.saved.clone(), self.home.clone());
        let picks = self.own.picks.clone();
        let me_for_save = self.me.clone();
        let (send, mut steps) = futures::channel::mpsc::unbounded::<(Snapshot, usize)>();
        let (chosen, from) = (picks.clone(), self.saved.clone());
        let done = cx.background_spawn(async move {
            let mut saved = saved.lock().unwrap();
            if !me_for_save.is_empty() && !saved.me.eq_ignore_ascii_case(&me_for_save) {
                saved.me = me_for_save;
            }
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
        self.work = cx.spawn(async move |this, cx| {
            // What the user changed meanwhile wins over what was being read.
            let ours = |this: &Self| Arc::ptr_eq(&this.saved, &from);
            let current = |this: &Self| ours(this) && this.own.picks == chosen;
            while let Some((board, left)) = steps.next().await {
                this.update(cx, |this, cx| {
                    if current(this) {
                        this.set_board(board);
                        cx.emit(LiveEvent::BoardUpdated);
                    }
                    this.busy = Some(left);
                    cx.emit(LiveEvent::StateChanged);
                    cx.notify();
                })
                .ok();
            }
            let done = done.await;
            this.update(cx, |this, cx| {
                if ours(this) {
                    let current = current(this);
                    return this.synced(done, current, cx);
                }
                // The account changed meanwhile, and this says nothing about the new one.
                (this.busy, this.again) = (None, false);
                this.sync(cx);
            })
            .ok();
        });
        cx.emit(LiveEvent::StateChanged);
        cx.notify();
    }

    fn look_for_version(&mut self, cx: &mut Context<Self>) {
        if !self.has_window {
            return;
        }
        let (Some(news), Access::Open(source)) = (&mut self.news, &self.access) else {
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
                let Some(news) = &mut this.news else { return };
                match found {
                    Ok(version) => news.version = version,
                    Err(fault) => {
                        // Without an answer, the next refresh asks again.
                        news.looked = None;
                        this.home.log(&format!("{} version: {fault}", now()));
                    }
                }
                cx.emit(LiveEvent::StateChanged);
                cx.notify();
            })
            .ok();
        });
    }

    fn synced(
        &mut self,
        done: Result<(Snapshot, String, Report), Fault>,
        current: bool,
        cx: &mut Context<Self>,
    ) {
        self.busy = None;
        self.tried = Some(cx.background_executor().now());
        let again = std::mem::take(&mut self.again) || !current;
        match done {
            Ok((board, me, report)) => {
                self.me = me;
                self.created = report.created;
                self.pause = if report.left < RESERVE { report.resets } else { 0 };
                let (gone, failed): (Vec<_>, Vec<_>) =
                    report.failed.into_iter().partition(|(_, fault)| *fault == Fault::Gone);
                let known = std::mem::take(&mut self.gone);
                for (repo, fault) in gone.iter().chain(&failed) {
                    if !known.contains(repo) {
                        self.home.log(&format!("{} {repo}: {fault}", board.now));
                    }
                }
                let failed_keys: HashSet<String> =
                    gone.iter().chain(&failed).map(|(repo, _)| repo.clone()).collect();
                if current {
                    if self.settings.notifications && !(self.has_window && self.window_active) {
                        let notices = detect(&self.baseline, &board);
                        if let Some(notice) = crate::notify::build(self.lang, &notices, board.now) {
                            cx.show_system_notification(notice);
                        }
                    }
                    self.baseline.advance(&board, &failed_keys);
                }
                self.gone = gone.into_iter().map(|(repo, _)| repo).collect();
                let faults = failed.into_iter().map(|(_, fault)| fault);
                let worst = faults.min_by_key(|fault| Reverse(fault.reach()));
                if let Some(fault @ (Fault::NoGh | Fault::LoggedOut)) = worst {
                    self.failed(fault);
                    if current {
                        self.set_board(board);
                        cx.emit(LiveEvent::BoardUpdated);
                    }
                    self.schedule(cx);
                    cx.emit(LiveEvent::StateChanged);
                    cx.notify();
                    return;
                }
                self.connect = Default::default();
                self.fault = worst;
                let failed_lower: HashSet<String> =
                    failed_keys.iter().map(|k| k.to_ascii_lowercase()).collect();
                let any_succeeded = board.own_repos().any(|(owner, repo)| {
                    !failed_lower.contains(&format!(
                        "{}/{}",
                        owner.to_ascii_lowercase(),
                        repo.plain_name().to_ascii_lowercase()
                    ))
                });
                if self.fault.is_none()
                    || (self.fault.as_ref().is_some_and(|f| f.reach() == 0) && any_succeeded)
                {
                    self.at = board.now;
                }
                if current {
                    self.set_board(board);
                    cx.emit(LiveEvent::BoardUpdated);
                }
                self.look_for_version(cx);
            }
            Err(Fault::Switched(me)) if !self.me.eq_ignore_ascii_case(&me) => {
                if self.enter(&me, cx) {
                    return self.sync(cx);
                }
            }
            Err(fault) => {
                self.failed(fault);
                if self.refused {
                    self.schedule(cx);
                    cx.emit(LiveEvent::StateChanged);
                    cx.notify();
                    return;
                }
            }
        }
        if self.has_window && self.window_active {
            self.note_visit();
        }
        if again {
            self.sync(cx);
        } else {
            self.schedule(cx);
        }
        cx.emit(LiveEvent::StateChanged);
        cx.notify();
    }

    /// Sets when to refresh next. Nothing runs in between.
    pub(crate) fn schedule(&mut self, cx: &mut Context<Self>) {
        if self.refused && matches!(self.access, Access::Closed(Fault::Outdated(_))) {
            return self.await_update(cx);
        }
        if self.refused && matches!(self.access, Access::Closed(_)) {
            if !self.has_window && !self.connect.is_busy() {
                self.schedule_reknock(cx);
            }
            return;
        }
        if self.busy.is_some() || !matches!(self.access, Access::Open(_)) {
            return;
        }
        let every = if self.has_window && self.window_active { IN_VIEW } else { OUT_OF_VIEW };
        let clock = cx.background_executor().now();
        let waited = self.tried.map_or(0, |tried| (clock - tried).as_secs() as i64);
        let wait = match &self.fault {
            Some(Fault::Limited) => AFTER_A_LIMIT - waited,
            Some(Fault::Offline) => AFTER_TROUBLE.max(every / 3) - waited,
            Some(_) => every - waited,
            None => self.at + every - now(),
        };
        let wait = wait.max(self.pause - now()).max(0) as u64;
        self.timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(wait)).await;
            this.update(cx, |this, cx| this.sync(cx)).ok();
        });
    }

    /// Waits for a newer `gh` without asking GitHub, which already turned down the session.
    fn await_update(&mut self, cx: &mut Context<Self>) {
        let door = self.door.clone();
        let wait = self.closed_wait();
        self.timer = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(wait).await;
                let door = door.clone();
                if cx.background_spawn(async move { door.updated() }).await.is_ok() {
                    break;
                }
            }
            this.update(cx, |this, cx| {
                this.connect.old = None;
                this.knock(cx);
            })
            .ok();
        });
    }

    /// Runs `gh auth login` on the App-level session so closing the window mid-login recovers cleanly.
    pub(crate) fn log_in(&mut self, cx: &mut Context<Self>) {
        let door = self.door.clone();
        let (send, mut codes) = futures::channel::mpsc::unbounded::<String>();
        let done = cx.background_spawn(async move {
            door.log_in(&|code| {
                send.unbounded_send(code).ok();
            })
        });
        (self.connect.code, self.connect.trouble) = (None, None);
        self.connect.login = Some(cx.spawn(async move |this, cx| {
            while let Some(code) = codes.next().await {
                this.update(cx, |this, cx| {
                    this.connect.code = Some(code);
                    cx.emit(LiveEvent::StateChanged);
                    cx.notify();
                })
                .ok();
            }
            let done = done.await;
            this.update(cx, |this, cx| {
                // Knocking now would find the session that was there, and hide why this failed.
                if let Err(fault) = &done {
                    this.connect.asked();
                    if let Fault::Outdated(_) = fault {
                        this.connect.old = Some(fault.clone());
                        this.access = Access::Closed(fault.clone());
                    } else {
                        this.connect.trouble = Some(fault.to_string());
                    }
                    this.note(fault);
                    this.schedule(cx);
                    cx.emit(LiveEvent::StateChanged);
                    cx.notify();
                    return;
                }
                this.knock(cx);
            })
            .ok();
        }));
        cx.emit(LiveEvent::StateChanged);
        cx.notify();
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
        let session = cx.new(|_| LiveSession::new(home, door, lang));
        Self::online_session(session, window, cx)
    }

    /// Attaches a `Dashboard` view to an existing App-level `LiveSession`.
    pub fn online_session(
        session: Entity<LiveSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (mut board, library, session_lang, dark, split, column_order, toggles) = {
            let s = session.read(cx);
            (
                s.board.clone(),
                Library::beside(&s.board_file()),
                s.lang,
                s.settings.dark,
                s.settings.split,
                s.settings.column_order.clone(),
                s.menu_toggles(),
            )
        };
        board.now = now();
        let mut this = Self::new(board, library, session_lang, false, window, cx);
        this.online = Some(session.clone());
        let sub = cx.subscribe_in(&session, window, |this, session, event, window, cx| {
            this.on_live_event(session.clone(), event, window, cx);
        });
        this._online_sub = Some(sub);
        crate::menu::write(this.clock.lang, Some(toggles), cx);
        this.restore(dark, split, column_order.as_deref(), window, cx);
        let active = window.is_window_active();
        session.update(cx, |s, cx| s.attach_window(active, cx));
        this.tell_time(window, cx);
        cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            if let Some(session) = this.online.clone() {
                session.update(cx, |s, cx| s.window_activated(active, cx));
            }
            if active {
                this.tell_time(window, cx);
            }
        })
        .detach();
        this
    }

    fn on_live_event(
        &mut self,
        session: Entity<LiveSession>,
        event: &LiveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            LiveEvent::BoardUpdated => {
                let board = session.read(cx).board.clone();
                self.replace(board, window, cx);
            }
            LiveEvent::AccountSwitched => {
                let (file, board) = {
                    let s = session.read(cx);
                    (s.board_file(), s.board.clone())
                };
                self.library = Library::beside(&file);
                self.listed = None;
                self.picker = None;
                if self.commands.is_some() {
                    self.close_commands(window, cx);
                }
                self.close_item(window, cx);
                self.snapshot = board;
                self.clock = Clock::of(&self.snapshot, self.clock.lang);
                self.open_space(0, window, cx);
            }
            LiveEvent::OpenPicker(all) => {
                self.open_picker(all.clone(), window, cx);
            }
            LiveEvent::StateChanged => {
                cx.notify();
            }
        }
    }

    pub(crate) fn write_menu(&self, cx: &App) {
        let toggles = self.online.as_ref().map(|s| s.read(cx).menu_toggles());
        crate::menu::write(self.clock.lang, toggles, cx);
    }

    pub(crate) fn note(&self, fault: &Fault, cx: &App) {
        if let Some(session) = &self.online {
            session.read(cx).note(fault);
        }
    }

    pub(crate) fn keep(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        if let Some(session) = self.online.clone() {
            session.update(cx, |s, _| s.keep(change));
        }
    }

    pub(crate) fn toggle_notifications(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.online.clone() else { return };
        let on = !session.read(cx).settings.notifications;
        session.update(cx, |s, _| s.keep(|settings| settings.notifications = on));
        self.write_menu(cx);
        if on {
            cx.show_system_notification(crate::notify::enabled(self.clock.lang));
        }
        cx.notify();
    }

    pub(crate) fn toggle_tray(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.online.clone() else { return };
        let on = !session.read(cx).settings.tray;
        match crate::tray::set_enabled(on, cx) {
            Ok(()) => {
                session.update(cx, |s, cx| {
                    s.keep(|settings| settings.tray = on);
                    cx.notify();
                });
                self.write_menu(cx);
                cx.notify();
            }
            Err(_) => {
                session.update(cx, |s, cx| {
                    s.keep(|settings| settings.tray = false);
                    cx.notify();
                });
                self.write_menu(cx);
                self.show_toast(self.clock.lang.tray_unavailable(), cx);
                cx.notify();
            }
        }
    }

    pub(crate) fn keep_own(&mut self, change: impl FnOnce(&mut Own), cx: &mut Context<Self>) {
        if let Some(session) = self.online.clone() {
            session.update(cx, |s, _| s.keep_own(change));
        }
    }

    pub(crate) fn enter(&mut self, me: &str, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.online.clone() else { return false };
        session.update(cx, |s, cx| s.enter(me, cx))
    }

    /// Shows the repos just chosen before GitHub answers about them.
    pub(crate) fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.online.clone() else { return };
        let board = session.update(cx, |s, cx| {
            let board = s.arrange_board();
            cx.notify();
            board
        });
        self.replace(board, window, cx);
    }

    pub(crate) fn sync(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.online.clone() {
            session.update(cx, |s, cx| s.sync(cx));
        }
    }

    /// From now on shows new versions, with the command that gets them.
    pub fn announce(&mut self, way: Way, cx: &mut Context<Self>) {
        if let Some(session) = self.online.clone() {
            session.update(cx, |s, _| s.announce(way));
        }
    }

    pub(crate) fn has_news(&self, cx: &App) -> bool {
        self.online
            .as_ref()
            .and_then(|s| s.read(cx).news.as_ref())
            .is_some_and(|news| news.version.is_some())
    }

    /// The new version. One click copies the command that gets it.
    pub(crate) fn new_version(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (p, lang) = (self.palette, self.clock.lang);
        let session = self.online.as_ref()?.read(cx);
        let news = session.news.as_ref()?;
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

        if let Some(session) = &self.online {
            board.last_visit = session.read(cx).own.last_visit;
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
        let Some(session) = &self.online else { return };
        self.snapshot.now = now();
        self.snapshot.last_visit = session.read(cx).own.last_visit;
        self.clock = Clock::of(&self.snapshot, self.clock.lang);
        self.update_board(window, cx);
    }

    /// How many repos the user created since they last looked at the list.
    pub(crate) fn new_repos(&self, cx: &App) -> usize {
        let Some(session) = &self.online else { return 0 };
        let online = session.read(cx);
        let chosen = |full: &str| {
            let (owner, name) = full.split_once('/').unwrap_or_default();
            let of = |p: &Pick| p.owner == owner && p.repos.iter().any(|r| r == name);
            online.own.picks.iter().any(of)
        };
        let new = |(name, at): &&(String, i64)| *at > online.own.repos_seen && !chosen(name);
        online.created.iter().filter(new).count()
    }

    /// Whether a chosen repo is being read or about to be. One GitHub no longer has never is.
    pub(crate) fn is_reading(&self, repo: &str, cx: &App) -> bool {
        let space = &self.snapshot.spaces[self.space];
        let key = space
            .own()
            .iter()
            .position(|r| r.name == repo)
            .map(|r| format!("{}/{}", space.owner_of(r), space.repos[r].plain_name()));
        let reads = |online: &LiveSession| {
            let coming = online.busy.is_some() || online.due || online.fault.is_none();
            key.is_none_or(|key| !online.gone.contains(&key)) && coming
        };
        self.online.as_ref().is_some_and(|s| {
            let o = s.read(cx);
            matches!(o.access, Access::Open(_)) && reads(o)
        })
    }

    /// When the board was last right, or what is wrong. One click refreshes it.
    pub(crate) fn freshness(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (p, lang) = (self.palette, self.clock.lang);
        let online = self.online.as_ref()?.read(cx);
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
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        Some(chip.test_support().into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Dashboard, Door, Fault, Home, Lang, LiveSession, Source, freshness_details, said};
    use gpui_kit::{AppContext, TestAppContext};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct NoopDoor;
    impl Door for NoopDoor {
        fn open(&self) -> Result<Arc<dyn Source>, Fault> {
            Err(Fault::NoGh)
        }
        fn log_in(&self, _: &dyn Fn(String)) -> Result<(), Fault> {
            Err(Fault::NoGh)
        }
        fn updated(&self) -> Result<(), Fault> {
            Err(Fault::NoGh)
        }
    }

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

    #[gpui_kit::test]
    async fn reopen_and_tray_view_never_lock_saved_on_main_thread(cx: &mut TestAppContext) {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "atalaya-saved-lock-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let home = Home { folder: dir.clone() };

        let session = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::menu::init(cx);
            cx.new(|_| LiveSession::new(home, Arc::new(NoopDoor), Lang::En))
        });

        // Hold `saved` mutex on the test thread; any main-thread lock during reopen or tray_view
        // would deadlock immediately.
        let saved = cx.read(|cx| session.read(cx).saved.clone());
        let _guard = saved.lock().unwrap();
        let view = cx.read(|cx| session.read(cx).tray_view());
        assert_eq!(view.lang, Lang::En);

        let _handle =
            cx.add_window(|window, cx| Dashboard::online_session(session.clone(), window, cx));
        drop(_guard);
        cx.run_until_parked();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
