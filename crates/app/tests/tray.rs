//! End-to-end system tray / menu bar lifecycle, background polling, freshness, and recovery tests.
use atalaya::{
    Dashboard, LiveSession, keys, menu, notify,
    tray::{
        self, BackendFactory, OpenWindowFn, QuitFn, TrayBackend, TrayCommand, TrayFreshness,
        TrayView,
    },
};
use atalaya_core::{Ci, Item, Kind, Lang, Level, Repo, Snapshot, Space, iso};
use atalaya_github::{Door, Fault, Home, Own, Pick, Saved, Settings, Source};
use futures::channel::mpsc::UnboundedSender;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Entity, QuitMode, SystemNotificationResponse, TestAppContext,
    VisualTestContext, WeakEntity,
    component::TitleBar,
    open_window,
    test::{TestQueryExt, TestWindowExt},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

fn recent_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1_760_000_000, |d| d.as_secs() as i64)
}

#[derive(Default)]
struct State {
    me: &'static str,
    door_fault: Option<Fault>,
    main_state: &'static str,
    extra_main_state: &'static str,
    sso_on_extra: bool,
    sso_all: bool,
    logged_out_on_search: bool,
    login_result: Option<Fault>,
    pulses: usize,
}

#[derive(Clone)]
struct Fake {
    state: Arc<Mutex<State>>,
}

impl Fake {
    fn new(me: &'static str) -> (Self, Arc<Mutex<State>>) {
        let state = Arc::new(Mutex::new(State {
            me,
            door_fault: None,
            main_state: "SUCCESS",
            extra_main_state: "SUCCESS",
            sso_on_extra: false,
            sso_all: false,
            logged_out_on_search: false,
            login_result: None,
            pulses: 0,
        }));
        (Self { state: state.clone() }, state)
    }

    fn pulse(&self, query: &str, state: &State) -> Value {
        let now = recent_now();
        let mut answer = json!({
            "rateLimit": {"remaining": 4990, "resetAt": iso(now)},
            "viewer": {"login": state.me, "repositories": {"nodes": []}},
        });
        for n in 0..20 {
            let Some((_, rest)) = query.split_once(&format!("r{n}:repository(")) else { break };
            let asked = rest.split(')').next().unwrap();
            let is_extra = asked.contains("\"web\"");
            let main = if is_extra { state.extra_main_state } else { state.main_state };
            answer[format!("r{n}")] = json!({
                "defaultBranchRef": {
                    "name": "main",
                    "target": {
                        "oid": "abc",
                        "committedDate": iso(now - 60),
                        "statusCheckRollup": {"state": main}
                    }
                },
                "latestRelease": null,
                "viewerPermission": "ADMIN",
                "hasVulnerabilityAlertsEnabled": true,
                "vulnerabilityAlerts": {"nodes": []},
                "lastIssue": {"nodes": []},
                "issues": {"totalCount": 0},
                "lastPull": {"nodes": []},
                "pullRequests": {"totalCount": 0, "nodes": []},
            });
        }
        answer
    }
}

impl Door for Fake {
    fn open(&self) -> Result<Arc<dyn Source>, Fault> {
        let fault = self.state.lock().unwrap().door_fault.clone();
        match fault {
            Some(f) => Err(f),
            None => Ok(Arc::new(self.clone())),
        }
    }

    fn log_in(&self, say: &dyn Fn(String)) -> Result<(), Fault> {
        say("ABCD-1234".into());
        match self.state.lock().unwrap().login_result.clone() {
            Some(f) => Err(f),
            None => Ok(()),
        }
    }

    fn updated(&self) -> Result<(), Fault> {
        Ok(())
    }
}

impl Source for Fake {
    fn graphql(&self, query: &str) -> Result<Value, Fault> {
        let mut state = self.state.lock().unwrap();
        if query.contains("rateLimit") {
            state.pulses += 1;
            return Ok(self.pulse(query, &state));
        }
        if query.contains("search(") && state.logged_out_on_search {
            return Err(Fault::LoggedOut);
        }
        if state.sso_all || (state.sso_on_extra && query.contains("\"web\"")) {
            return Err(Fault::Sso);
        }
        Ok(json!({
            "repository": {
                "issues": {"pageInfo": {"hasNextPage": false, "endCursor": null}, "nodes": []},
                "pullRequests": {"pageInfo": {"hasNextPage": false, "endCursor": null}, "nodes": []}
            }
        }))
    }

    fn rest(&self, _path: &str) -> Result<String, Fault> {
        Ok("[]".into())
    }

    fn picture(&self, _url: &str) -> Result<Vec<u8>, Fault> {
        Ok(vec![])
    }
}

#[derive(Default)]
struct FakeTrayState {
    started: usize,
    shutdowns: usize,
    fail_start: bool,
    views: Vec<TrayView>,
    tx: Option<UnboundedSender<TrayCommand>>,
}

impl FakeTrayState {
    fn latest(&self) -> Option<&TrayView> {
        self.views.last()
    }

    fn send(&self, cmd: TrayCommand) {
        self.tx.as_ref().expect("tray backend must be running").unbounded_send(cmd).unwrap();
    }
}

struct FakeTrayBackend {
    shared: Arc<Mutex<FakeTrayState>>,
    closed: bool,
}

impl TrayBackend for FakeTrayBackend {
    fn update(&mut self, view: &TrayView) {
        self.shared.lock().unwrap().views.push(view.clone());
    }

    fn shutdown(&mut self) {
        if !self.closed {
            self.closed = true;
            let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            s.shutdowns += 1;
        }
    }
}

impl Drop for FakeTrayBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn fake_factory(shared: Arc<Mutex<FakeTrayState>>) -> BackendFactory {
    Rc::new(move |view, tx| {
        let mut s = shared.lock().unwrap();
        if s.fail_start {
            anyhow::bail!("fake tray unavailable");
        }
        s.started += 1;
        s.views.push(view);
        s.tx = Some(tx);
        Ok(Box::new(FakeTrayBackend { shared: shared.clone(), closed: false }))
    })
}

struct TempHome(PathBuf);

impl TempHome {
    fn new(name: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "atalaya-tray-test-{name}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn home(&self) -> Home {
        Home { folder: self.0.clone() }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn seed_account(home: &Home, me: &str, picks: Vec<Pick>, board: Option<Snapshot>) {
    let store = home.store(me).unwrap();
    store.save_own(&Own { picks, ..Own::default() }).unwrap();
    if let Some(board) = board {
        let mut saved = Saved::new(recent_now());
        saved.me = me.into();
        saved.board = board;
        for space in &saved.board.spaces {
            for r in space.own() {
                saved
                    .marks
                    .insert(format!("{}/{}", space.owner, r.plain_name()), Default::default());
            }
        }
        store.save(&saved).unwrap();
    }
}

fn repo(name: &str) -> Repo {
    Repo { alerts_hidden: false, unread: false, ..Repo::empty(name) }
}

fn space(owner: &str, repos: Vec<Repo>) -> Space {
    Space { name: owner.into(), owner: owner.into(), repos, group: false }
}

fn pr_item(id: &str, title: &str, ci: Option<Ci>) -> Item {
    let now = recent_now();
    Item {
        kind: Kind::Pr,
        id: id.into(),
        title: title.into(),
        by: None,
        opened: now - 60,
        touched: now,
        updated: now,
        closed: None,
        merged: false,
        draft: false,
        ci,
        review: None,
        review_requested: false,
        conflict: false,
        labels: vec![],
        size: 0,
        files: vec![],
        images: 0,
        unchecked: 0,
        base_ref: None,
        head_ref: None,
        stack: None,
    }
}

type WindowSlot = Rc<RefCell<Option<(AnyWindowHandle, WeakEntity<Dashboard>)>>>;

struct Harness {
    session: Entity<LiveSession>,
    router: notify::Router,
    opens: Rc<RefCell<usize>>,
    quits: Rc<RefCell<usize>>,
    quits_with_open_window: Rc<RefCell<usize>>,
    last_window: WindowSlot,
}

fn setup_harness(
    home: Home,
    fake: Fake,
    lang: Lang,
    tray_state: Arc<Mutex<FakeTrayState>>,
    offline_grace: Duration,
    cx: &mut TestAppContext,
) -> Harness {
    let opens = Rc::new(RefCell::new(0usize));
    let quits = Rc::new(RefCell::new(0usize));
    let quits_with_open_window = Rc::new(RefCell::new(0usize));
    let last_window: WindowSlot = Rc::new(RefCell::new(None));

    let (session, router) = cx.update(|cx| {
        gpui_kit::init(cx);
        menu::init(cx);
        cx.set_app_identity(notify::APP_ID, notify::APP_NAME);
        let router = notify::install(cx);
        let session = cx.new(|_| LiveSession::new(home, Arc::new(fake), lang));

        let opener: OpenWindowFn = {
            let session = session.clone();
            let router = router.clone();
            let opens = opens.clone();
            let last_window = last_window.clone();
            Rc::new(move |cx: &mut App| {
                *opens.borrow_mut() += 1;
                let session = session.clone();
                let router = router.clone();
                let last_window = last_window.clone();
                let opening = open_window(TitleBar::window_options(), cx, move |window, cx| {
                    cx.new(|cx| Dashboard::online_session(session, window, cx))
                });
                cx.spawn(async move |cx| {
                    if let Ok((handle, view)) = opening.await {
                        cx.update(|cx| {
                            *last_window.borrow_mut() = Some((handle, view.downgrade()));
                            router.attach(handle, view.downgrade(), cx);
                            tray::attach_window(handle, view.downgrade(), cx);
                        });
                    }
                })
                .detach();
            })
        };

        let quit_fn: QuitFn = {
            let quits = quits.clone();
            let quits_with_open_window = quits_with_open_window.clone();
            Rc::new(move |cx: &mut App| {
                *quits.borrow_mut() += 1;
                if !cx.windows().is_empty() {
                    *quits_with_open_window.borrow_mut() += 1;
                }
            })
        };

        tray::install_with(
            session.clone(),
            router.clone(),
            fake_factory(tray_state.clone()),
            opener,
            quit_fn,
            offline_grace,
            cx,
        );
        (session, router)
    });

    Harness { session, router, opens, quits, quits_with_open_window, last_window }
}

impl Harness {
    fn open_initial(&self, cx: &mut TestAppContext) -> VisualTestContext {
        cx.update(tray::open_app);
        cx.run_until_parked();
        let (handle, _) = self.last_window.borrow().clone().expect("window opened");
        let mut vcx = VisualTestContext::from_window(handle, cx);
        vcx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        vcx
    }

    fn current_window(&self, cx: &mut TestAppContext) -> VisualTestContext {
        let (handle, _) = self.last_window.borrow().clone().expect("window opened");
        VisualTestContext::from_window(handle, cx)
    }

    fn close_all_windows(&self, cx: &mut TestAppContext) {
        cx.update(|cx| {
            for w in cx.windows() {
                w.update(cx, |_, window, _| window.remove_window()).ok();
            }
        });
        cx.run_until_parked();
    }
}

#[cfg(target_os = "macos")]
fn view_menu_tray_checked(cx: &TestAppContext) -> Option<bool> {
    let menus = cx.update(|cx| cx.get_menus())?;
    let view = menus.into_iter().find(|m| m.name.as_ref() == "View")?;
    view.items.into_iter().find_map(|item| match item {
        gpui_kit::OwnedMenuItem::Action { name, checked, .. } if name == "Menu bar badge" => {
            Some(checked)
        }
        _ => None,
    })
}

#[gpui_kit::test]
async fn default_off_starts_no_tray_and_closing_quits(cx: &mut TestAppContext) {
    assert_eq!(tray::quit_mode(true), QuitMode::Explicit);
    assert_eq!(tray::quit_mode(false), QuitMode::LastWindowClosed);

    let temp = TempHome::new("default-off");
    let home = temp.home();
    let (fake, _) = Fake::new("ana");
    seed_account(&home, "ana", vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }], None);
    home.save_settings(&Settings { account: "ana".into(), ..Settings::default() }).unwrap();

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
    let _vcx = h.open_initial(cx);

    assert_eq!(tray_state.lock().unwrap().started, 0);
    assert!(!cx.update(|cx| tray::is_alive(cx)));
    #[cfg(target_os = "macos")]
    assert_eq!(view_menu_tray_checked(cx), Some(false));

    h.close_all_windows(cx);
    assert_eq!(*h.quits.borrow(), 1, "closing window with tray off triggers quit");
}

#[gpui_kit::test]
async fn toggle_on_refresh_close_poll_and_notifications_without_duplicates(
    cx: &mut TestAppContext,
) {
    let temp = TempHome::new("bg-poll");
    let home = temp.home();
    let (fake, state) = Fake::new("ana");
    seed_account(
        &home,
        "ana",
        vec![Pick { owner: "ana".into(), repos: vec!["api".into(), "web".into()] }],
        None,
    );
    home.save_settings(&Settings {
        account: "ana".into(),
        notifications: true,
        ..Settings::default()
    })
    .unwrap();

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
    let mut vcx = h.open_initial(cx);

    // Toggle tray ON while window is open.
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::ToggleTray), cx));
    cx.run_until_parked();
    assert!(temp.home().settings().tray);
    assert!(cx.update(|cx| tray::is_alive(cx)));
    assert_eq!(tray_state.lock().unwrap().started, 1);
    #[cfg(target_os = "macos")]
    assert_eq!(view_menu_tray_checked(cx), Some(true));

    // Refresh with BOTH window and tray active (proves one-way LiveEvent has zero borrow panics).
    state.lock().unwrap().main_state = "FAILURE";
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::Refresh), cx));
    cx.run_until_parked();
    {
        let ts = tray_state.lock().unwrap();
        let view = ts.latest().unwrap();
        assert_eq!(view.freshness, TrayFreshness::Fresh);
        assert_eq!(view.summary.bad, 1);
        assert_eq!(view.badge_text(), Some("1"));
        assert_eq!(view.summary.repos.len(), 1);
        assert_eq!(view.summary.repos[0].repo, "api");
    }

    // Close window while tray is ON -> must NOT quit.
    h.close_all_windows(cx);
    assert_eq!(*h.quits.borrow(), 0);
    assert!(cx.update(|cx| cx.windows().is_empty()));

    // Wait 60s (IN_VIEW) -> should NOT poll yet because window is closed (OUT_OF_VIEW = 5 min).
    let pulses_before = state.lock().unwrap().pulses;
    cx.background_executor.advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(
        state.lock().unwrap().pulses,
        pulses_before,
        "windowless session waits for OUT_OF_VIEW (5 min), not IN_VIEW (60 s)"
    );

    // Flip `web` to FAILURE and advance 5 min -> polls, updates tray, and fires 1 notification.
    state.lock().unwrap().extra_main_state = "FAILURE";
    cx.background_executor.advance_clock(Duration::from_secs(5 * 60));
    cx.run_until_parked();
    assert!(state.lock().unwrap().pulses > pulses_before);
    {
        let ts = tray_state.lock().unwrap();
        let view = ts.latest().unwrap();
        assert_eq!(view.summary.bad, 2);
        assert_eq!(view.badge_text(), Some("2"));
    }
    let notices = cx.shown_system_notifications();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].tag.as_ref(), "repo:ana/web");

    // Another 5 min poll with same failure must NOT emit duplicate notification.
    cx.background_executor.advance_clock(Duration::from_secs(5 * 60));
    cx.run_until_parked();
    assert_eq!(cx.shown_system_notifications().len(), 1, "no duplicate notification");
}

#[gpui_kit::test]
async fn reopen_while_background_refresh_in_flight_does_not_block_and_receives_completion(
    cx: &mut TestAppContext,
) {
    let temp = TempHome::new("inflight");
    let home = temp.home();
    let (fake, state) = Fake::new("ana");
    seed_account(&home, "ana", vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }], None);
    home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
        .unwrap();

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
    let _vcx = h.open_initial(cx);
    h.close_all_windows(cx);

    // Start a background refresh while closed, then reopen synchronously BEFORE the
    // background task completes to prove reopen attaches cleanly mid-refresh and receives
    // completion once the refresh finishes.
    state.lock().unwrap().main_state = "FAILURE";
    cx.update(tray::refresh);
    assert!(
        cx.read(|cx| h.session.read(cx).is_refreshing()),
        "background refresh must be in-flight"
    );

    let handle =
        cx.add_window(|window, cx| Dashboard::online_session(h.session.clone(), window, cx));
    cx.update(|cx| {
        let view = handle.entity(cx).unwrap();
        h.router.attach(handle.into(), view.downgrade(), cx);
        tray::attach_window(handle.into(), view.downgrade(), cx);
    });
    assert!(
        cx.read(|cx| h.session.read(cx).is_refreshing()),
        "window attached before in-flight refresh completed"
    );
    assert_eq!(cx.update(|cx| cx.windows().len()), 1);

    // Drain in-flight background refresh -> reopened Dashboard receives the completed board.
    cx.run_until_parked();
    assert!(!cx.read(|cx| h.session.read(cx).is_refreshing()));
    let mut vcx = VisualTestContext::from_window(handle.into(), cx);
    vcx.update(|window, cx| window.render_frame(cx));
    assert!(
        vcx.update(|window, _| window.try_find_by_label("api: main is failing").is_some()),
        "reopened window receives completion of in-flight refresh"
    );
}

#[gpui_kit::test]
async fn tray_repo_click_and_notification_click_reopen_and_focus_without_duplicate_windows(
    cx: &mut TestAppContext,
) {
    let temp = TempHome::new("clicks");
    let home = temp.home();
    let (fake, state) = Fake::new("ana");
    state.lock().unwrap().main_state = "FAILURE";
    let mut api = repo("api");
    api.main_failing = true;
    api.items.push(pr_item("7", "Broken PR", Some(Ci::Failure)));
    let now = recent_now();
    let board =
        Snapshot { now, last_visit: now - 10, spaces: vec![space("ana", vec![api, repo("web")])] };
    seed_account(
        &home,
        "ana",
        vec![Pick { owner: "ana".into(), repos: vec!["api".into(), "web".into()] }],
        Some(board),
    );
    home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
        .unwrap();

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
    let _vcx = h.open_initial(cx);
    assert_eq!(*h.opens.borrow(), 1);

    // Close window, then click failing repo in tray -> reopens focused on api's Status view.
    h.close_all_windows(cx);
    tray_state
        .lock()
        .unwrap()
        .send(TrayCommand::OpenRepo { owner: "ana".into(), repo: "api".into() });
    cx.run_until_parked();
    assert_eq!(*h.opens.borrow(), 2);
    assert_eq!(cx.update(|cx| cx.windows().len()), 1);
    let mut vcx = h.current_window(cx);
    vcx.update(|window, cx| window.render_frame(cx));
    assert!(
        vcx.update(
            |window, _| window.find_by_label("api: main is failing").selected() == Some(true)
        )
    );

    // Clicking repo while window is already open focuses directly without opening a second window.
    tray_state
        .lock()
        .unwrap()
        .send(TrayCommand::OpenRepo { owner: "ana".into(), repo: "web".into() });
    cx.run_until_parked();
    assert_eq!(*h.opens.borrow(), 2, "must not open a second window");
    vcx.update(|window, cx| window.render_frame(cx));
    assert!(
        vcx.update(|window, _| window.find_by_label("web: No warnings").selected() == Some(true))
    );

    // Close window, then click desktop notification -> reopens and navigates to that PR/repo.
    h.close_all_windows(cx);
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag: "repo:ana/api".into(),
        action_id: None,
    });
    cx.run_until_parked();
    assert_eq!(*h.opens.borrow(), 3);
    assert_eq!(cx.update(|cx| cx.windows().len()), 1);
    let mut vcx = h.current_window(cx);
    vcx.update(|window, cx| window.render_frame(cx));
    assert!(
        vcx.update(
            |window, _| window.find_by_label("api: main is failing").selected() == Some(true)
        )
    );
    let _ = h.router;
}

#[gpui_kit::test]
async fn freshness_sso_logged_out_mid_login_and_account_switch(cx: &mut TestAppContext) {
    // 1. First run without `gh`: Stale (never "Checking repositories…" or "No warnings").
    {
        let temp = TempHome::new("no-gh");
        let home = temp.home();
        let (fake, state) = Fake::new("ana");
        state.lock().unwrap().door_fault = Some(Fault::NoGh);
        home.save_settings(&Settings { tray: true, ..Settings::default() }).unwrap();

        let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
        let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
        let _vcx = h.open_initial(cx);

        let ts = tray_state.lock().unwrap();
        let view = ts.latest().unwrap();
        assert!(matches!(view.freshness, TrayFreshness::Stale { .. }), "{view:?}");
        assert_ne!(view.header_text(), "Checking repositories…");
        assert_ne!(view.header_text(), "No warnings");
        assert!(view.header_text().contains("Connect GitHub"), "{}", view.header_text());
        h.close_all_windows(cx);
    }

    // 2. One SSO repo alongside one failing repo stays Fresh with red badge and SSO in tooltip.
    {
        let temp = TempHome::new("sso-fresh");
        let home = temp.home();
        let (fake, state) = Fake::new("ana");
        {
            let mut s = state.lock().unwrap();
            s.main_state = "FAILURE";
            s.sso_on_extra = true;
        }
        seed_account(
            &home,
            "ana",
            vec![Pick { owner: "ana".into(), repos: vec!["api".into(), "web".into()] }],
            None,
        );
        home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
            .unwrap();

        let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
        let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
        let _vcx = h.open_initial(cx);
        {
            let ts = tray_state.lock().unwrap();
            let view = ts.latest().unwrap();
            assert_eq!(view.freshness, TrayFreshness::Fresh);
            assert_eq!(view.summary.level, Level::Bad);
            assert_eq!(view.badge_text(), Some("1"));
            assert!(
                view.tooltip_text().contains("SSO required"),
                "tooltip must surface repo-level SSO note: {}",
                view.tooltip_text()
            );
        }

        // 3. LoggedOut while closed -> Stale (preserving red warning), re-knocks at OUT_OF_VIEW and recovers.
        h.close_all_windows(cx);
        {
            let mut s = state.lock().unwrap();
            s.sso_on_extra = false;
            s.logged_out_on_search = true;
            s.door_fault = Some(Fault::LoggedOut);
        }
        tray_state.lock().unwrap().send(TrayCommand::Refresh);
        cx.run_until_parked();
        {
            let ts = tray_state.lock().unwrap();
            let view = ts.latest().unwrap();
            assert!(matches!(view.freshness, TrayFreshness::Stale { .. }), "{view:?}");
            assert_eq!(view.summary.level, Level::Bad, "stale preserves red warning level");
        }
        {
            let mut s = state.lock().unwrap();
            s.logged_out_on_search = false;
            s.door_fault = None;
        }
        cx.background_executor.advance_clock(Duration::from_secs(5 * 60));
        cx.run_until_parked();
        {
            let ts = tray_state.lock().unwrap();
            let view = ts.latest().unwrap();
            assert_eq!(
                view.freshness,
                TrayFreshness::Fresh,
                "recovered after re-knock at OUT_OF_VIEW"
            );
        }

        // 4. Account switch while closed (Fault::Switched) switches cleanly.
        seed_account(
            &temp.home(),
            "bob",
            vec![Pick { owner: "bob".into(), repos: vec!["api".into()] }],
            None,
        );
        {
            let mut s = state.lock().unwrap();
            s.me = "bob";
            s.main_state = "SUCCESS";
        }
        tray_state.lock().unwrap().send(TrayCommand::Refresh);
        cx.run_until_parked();
        assert_eq!(temp.home().settings().account, "bob");
        {
            let ts = tray_state.lock().unwrap();
            let view = ts.latest().unwrap();
            assert_eq!(view.freshness, TrayFreshness::Fresh);
            assert_eq!(view.summary.bad, 0);
        }

        // 5. Closing mid-login (`connect.login`) and finishing in browser recovers tray cleanly.
        {
            let mut s = state.lock().unwrap();
            s.door_fault = Some(Fault::LoggedOut);
            s.logged_out_on_search = true;
        }
        tray_state.lock().unwrap().send(TrayCommand::Refresh);
        cx.run_until_parked();
        tray_state.lock().unwrap().send(TrayCommand::OpenApp);
        cx.run_until_parked();
        let mut vcx = h.current_window(cx);
        vcx.update(|window, cx| window.render_frame(cx));
        vcx.update(|window, cx| {
            let btn = window.find_by_label("Connect GitHub").path().last().unwrap().clone();
            window.click(btn, cx);
        });
        cx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        vcx.update(|window, cx| {
            let btn = window.find_by_label("Log in with GitHub").path().last().unwrap().clone();
            window.click(btn, cx);
        });

        // Close window immediately while `connect.login` is still pending on `LiveSession`
        // (before `door.log_in` finishes in the background).
        cx.update(|cx| {
            for w in cx.windows() {
                w.update(cx, |_, window, _| window.remove_window()).ok();
            }
        });
        assert!(cx.update(|cx| cx.windows().is_empty()));

        // Browser finishes login while closed -> session knocks and recovers.
        {
            let mut s = state.lock().unwrap();
            s.door_fault = None;
            s.logged_out_on_search = false;
        }
        cx.run_until_parked();
        {
            let ts = tray_state.lock().unwrap();
            let view = ts.latest().unwrap();
            assert_eq!(
                view.freshness,
                TrayFreshness::Fresh,
                "finishing login while closed recovers tray"
            );
        }
        let _ = h.session;
    }
}

#[gpui_kit::test]
async fn leave_exits_cleanly_with_window_open_and_with_window_closed(cx: &mut TestAppContext) {
    // Case A: window open -> leave removes window first, never calls quit_fn while window is open.
    {
        let temp = TempHome::new("leave-open");
        let home = temp.home();
        let (fake, _) = Fake::new("ana");
        seed_account(
            &home,
            "ana",
            vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }],
            None,
        );
        home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
            .unwrap();

        let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
        let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
        let _vcx = h.open_initial(cx);

        tray_state.lock().unwrap().send(TrayCommand::Quit);
        cx.run_until_parked();
        assert_eq!(tray_state.lock().unwrap().shutdowns, 1);
        assert!(cx.update(|cx| cx.windows().is_empty()));
        assert_eq!(*h.quits.borrow(), 1);
        assert_eq!(
            *h.quits_with_open_window.borrow(),
            0,
            "leave must remove open windows before calling quit_fn"
        );
    }

    // Case B: window closed -> leave calls quit_fn directly.
    {
        let temp = TempHome::new("leave-closed");
        let home = temp.home();
        let (fake, _) = Fake::new("ana");
        seed_account(
            &home,
            "ana",
            vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }],
            None,
        );
        home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
            .unwrap();

        let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
        let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
        let _vcx = h.open_initial(cx);
        h.close_all_windows(cx);
        assert_eq!(*h.quits.borrow(), 0);

        cx.update(tray::leave);
        cx.run_until_parked();
        assert_eq!(tray_state.lock().unwrap().shutdowns, 1);
        assert_eq!(*h.quits.borrow(), 1);
    }
}

#[gpui_kit::test]
async fn linux_runtime_host_loss_grace_fallback_and_recovery(cx: &mut TestAppContext) {
    let temp = TempHome::new("host-loss");
    let home = temp.home();
    let (fake, _) = Fake::new("ana");
    seed_account(&home, "ana", vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }], None);
    home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
        .unwrap();

    let grace = Duration::from_secs(5);
    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let h = setup_harness(home, fake, Lang::En, tray_state.clone(), grace, cx);
    let _vcx = h.open_initial(cx);

    // (c) Available within grace period cancels fallback.
    h.close_all_windows(cx);
    tray_state.lock().unwrap().send(TrayCommand::Unavailable);
    cx.run_until_parked();
    cx.background_executor.advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    tray_state.lock().unwrap().send(TrayCommand::Available);
    cx.run_until_parked();
    cx.background_executor.advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    assert!(cx.update(|cx| tray::is_alive(cx)));
    assert!(cx.update(|cx| cx.windows().is_empty()), "host recovered within grace period");

    // (a) Host lost while closed -> grace expires -> reopens window and disables tray_alive.
    tray_state.lock().unwrap().send(TrayCommand::Unavailable);
    cx.run_until_parked();
    cx.background_executor.advance_clock(grace);
    cx.run_until_parked();
    assert!(!cx.update(|cx| tray::is_alive(cx)));
    assert_eq!(cx.update(|cx| cx.windows().len()), 1, "reopened window so user is never stranded");

    // Recover host, then (b) host lost while window IS open -> grace expires -> closing later quits.
    tray_state.lock().unwrap().send(TrayCommand::Available);
    cx.run_until_parked();
    assert!(cx.update(|cx| tray::is_alive(cx)));
    tray_state.lock().unwrap().send(TrayCommand::Unavailable);
    cx.run_until_parked();
    cx.background_executor.advance_clock(grace);
    cx.run_until_parked();
    assert!(!cx.update(|cx| tray::is_alive(cx)));
    h.close_all_windows(cx);
    assert_eq!(*h.quits.borrow(), 1, "closing window after host loss must quit");
}

#[gpui_kit::test]
async fn startup_failure_preserves_setting_while_toggle_on_failure_reverts(
    cx: &mut TestAppContext,
) {
    // Toggle-on failure: reverts settings.tray = false and shows toast.
    {
        let temp = TempHome::new("toggle-fail");
        let home = temp.home();
        let (fake, _) = Fake::new("ana");
        seed_account(
            &home,
            "ana",
            vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }],
            None,
        );
        home.save_settings(&Settings { account: "ana".into(), tray: false, ..Settings::default() })
            .unwrap();

        let tray_state =
            Arc::new(Mutex::new(FakeTrayState { fail_start: true, ..Default::default() }));
        let h = setup_harness(home, fake, Lang::En, tray_state, Duration::from_secs(5), cx);
        let mut vcx = h.open_initial(cx);

        vcx.update(|window, cx| window.dispatch_action(Box::new(keys::ToggleTray), cx));
        cx.run_until_parked();
        assert!(!temp.home().settings().tray, "toggle-on failure must revert settings.tray");
        assert!(!cx.update(|cx| tray::is_alive(cx)));
        vcx.update(|window, cx| window.render_frame(cx));
        assert!(vcx.update(|window, _| {
            window.try_find_by_label("System tray is not available").is_some()
        }));
    }

    // Launch-time failure: preserves settings.tray = true on disk, keeps LastWindowClosed, toasts on window open.
    {
        let temp = TempHome::new("launch-fail");
        let home = temp.home();
        let (fake, _) = Fake::new("ana");
        seed_account(
            &home,
            "ana",
            vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }],
            None,
        );
        home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
            .unwrap();

        let tray_state =
            Arc::new(Mutex::new(FakeTrayState { fail_start: true, ..Default::default() }));
        let h = setup_harness(home, fake, Lang::En, tray_state, Duration::from_secs(5), cx);
        assert!(!cx.update(|cx| tray::is_alive(cx)));
        assert!(temp.home().settings().tray, "launch failure must preserve settings.tray on disk");

        let mut vcx = h.open_initial(cx);
        vcx.update(|window, cx| window.render_frame(cx));
        assert!(vcx.update(|window, _| {
            window.try_find_by_label("System tray is not available").is_some()
        }));
        h.close_all_windows(cx);
        assert_eq!(*h.quits.borrow(), 1, "launch failure keeps close-to-quit for the session");
    }
}

#[gpui_kit::test]
async fn toggle_off_language_switch_refresh_now_and_double_open_dedup(cx: &mut TestAppContext) {
    let temp = TempHome::new("misc");
    let home = temp.home();
    let (fake, state) = Fake::new("ana");
    seed_account(&home, "ana", vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }], None);
    home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
        .unwrap();

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
    let mut vcx = h.open_initial(cx);

    // Language switch updates TrayView language immediately.
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::ChangeLanguage), cx));
    cx.run_until_parked();
    {
        let ts = tray_state.lock().unwrap();
        let view = ts.latest().unwrap();
        assert_eq!(view.lang, Lang::Es);
        assert_eq!(view.open_label(), "Abrir Atalaya");
        assert_eq!(view.refresh_label(), "Actualizar ahora");
    }

    // Refresh now while open and while closed.
    let before = state.lock().unwrap().pulses;
    tray_state.lock().unwrap().send(TrayCommand::Refresh);
    cx.run_until_parked();
    assert!(state.lock().unwrap().pulses > before);

    h.close_all_windows(cx);
    let before = state.lock().unwrap().pulses;
    tray_state.lock().unwrap().send(TrayCommand::Refresh);
    cx.run_until_parked();
    assert!(state.lock().unwrap().pulses > before);

    // Double-trigger Open Atalaya while closed opens only ONE window.
    let opens_before = *h.opens.borrow();
    tray_state.lock().unwrap().send(TrayCommand::OpenApp);
    tray_state.lock().unwrap().send(TrayCommand::OpenApp);
    cx.run_until_parked();
    assert_eq!(*h.opens.borrow(), opens_before + 1, "double OpenApp must deduplicate");
    assert_eq!(cx.update(|cx| cx.windows().len()), 1);

    // Toggle tray OFF shuts down backend, persists false, and closing window quits.
    let mut vcx = h.current_window(cx);
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::ToggleTray), cx));
    cx.run_until_parked();
    assert!(!temp.home().settings().tray);
    assert!(!cx.update(|cx| tray::is_alive(cx)));
    assert_eq!(tray_state.lock().unwrap().shutdowns, 1);

    h.close_all_windows(cx);
    assert_eq!(*h.quits.borrow(), 1);
}

#[gpui_kit::test]
async fn open_window_failure_resets_opening_and_allows_retry_and_quits_when_no_tray(
    cx: &mut TestAppContext,
) {
    // Case A: Tray alive, first open fails -> open_failed resets `opening` so retry opens window.
    {
        let temp = TempHome::new("open-fail-retry");
        let home = temp.home();
        let (fake, _) = Fake::new("ana");
        seed_account(
            &home,
            "ana",
            vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }],
            None,
        );
        home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
            .unwrap();

        let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
        let attempts = Rc::new(RefCell::new(0usize));
        let quits = Rc::new(RefCell::new(0usize));
        cx.update(|cx| {
            gpui_kit::init(cx);
            menu::init(cx);
            cx.set_app_identity(notify::APP_ID, notify::APP_NAME);
            let router = notify::install(cx);
            let session = cx.new(|_| LiveSession::new(home, Arc::new(fake), Lang::En));
            let opener: OpenWindowFn = {
                let session = session.clone();
                let router = router.clone();
                let attempts = attempts.clone();
                Rc::new(move |cx: &mut App| {
                    let n = {
                        let mut a = attempts.borrow_mut();
                        *a += 1;
                        *a
                    };
                    if n == 1 {
                        cx.spawn(async move |cx| {
                            cx.update(tray::open_failed);
                        })
                        .detach();
                        return;
                    }
                    let session = session.clone();
                    let router = router.clone();
                    let opening = open_window(TitleBar::window_options(), cx, move |window, cx| {
                        cx.new(|cx| Dashboard::online_session(session, window, cx))
                    });
                    cx.spawn(async move |cx| {
                        if let Ok((handle, view)) = opening.await {
                            cx.update(|cx| {
                                router.attach(handle, view.downgrade(), cx);
                                tray::attach_window(handle, view.downgrade(), cx);
                            });
                        }
                    })
                    .detach();
                })
            };
            let quit_fn: QuitFn = {
                let quits = quits.clone();
                Rc::new(move |_| *quits.borrow_mut() += 1)
            };
            tray::install_with(
                session,
                router,
                fake_factory(tray_state.clone()),
                opener,
                quit_fn,
                Duration::from_secs(5),
                cx,
            );
        });

        tray_state.lock().unwrap().send(TrayCommand::OpenApp);
        cx.run_until_parked();
        assert_eq!(*attempts.borrow(), 1);
        assert!(cx.update(|cx| cx.windows().is_empty()));
        assert_eq!(*quits.borrow(), 0, "tray is alive so transient open error does not quit");

        // Second OpenApp must NOT be locked out by a stuck `opening == true`.
        tray_state.lock().unwrap().send(TrayCommand::OpenApp);
        cx.run_until_parked();
        assert_eq!(*attempts.borrow(), 2);
        assert_eq!(cx.update(|cx| cx.windows().len()), 1, "retry opened main window");
        assert!(
            cx.update(|cx| cx.windows()[0].update(cx, |_, w, _| w.is_window_active()).unwrap()),
            "PendingOpen::App activates the reopened window"
        );
        cx.update(|cx| {
            for w in cx.windows() {
                w.update(cx, |_, window, _| window.remove_window()).ok();
            }
        });
        cx.run_until_parked();
    }

    // Case B: Tray off + open fails -> open_failed triggers quit so app is never stranded invisible.
    {
        let temp = TempHome::new("open-fail-quit");
        let home = temp.home();
        let (fake, _) = Fake::new("ana");
        home.save_settings(&Settings { account: "ana".into(), tray: false, ..Settings::default() })
            .unwrap();
        let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
        let quits = Rc::new(RefCell::new(0usize));
        cx.update(|cx| {
            let router = notify::install(cx);
            let session = cx.new(|_| LiveSession::new(home, Arc::new(fake), Lang::En));
            let opener: OpenWindowFn = Rc::new(|cx| {
                cx.spawn(async move |cx| {
                    cx.update(tray::open_failed);
                })
                .detach();
            });
            let quit_fn: QuitFn = {
                let quits = quits.clone();
                Rc::new(move |_| *quits.borrow_mut() += 1)
            };
            tray::install_with(
                session,
                router,
                fake_factory(tray_state),
                opener,
                quit_fn,
                Duration::from_secs(5),
                cx,
            );
            tray::open_app(cx);
        });
        cx.run_until_parked();
        assert_eq!(*quits.borrow(), 1, "failed initial open with tray off exits cleanly");
    }
}

#[gpui_kit::test]
async fn closing_window_before_deferred_attach_detaches_session_and_skips_dead_handle(
    cx: &mut TestAppContext,
) {
    let temp = TempHome::new("early-close");
    let home = temp.home();
    let (fake, state) = Fake::new("ana");
    seed_account(&home, "ana", vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }], None);
    home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
        .unwrap();

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);

    // Build window synchronously (`attach_window` has not run yet), then close it immediately.
    let handle =
        cx.add_window(|window, cx| Dashboard::online_session(h.session.clone(), window, cx));
    let view = cx.update(|cx| handle.entity(cx).unwrap());
    cx.update(|cx| {
        handle.update(cx, |_, window, _| window.remove_window()).ok();
    });
    // Now run the deferred attach calls with the already-closed handle.
    cx.update(|cx| {
        h.router.attach(handle.into(), view.downgrade(), cx);
        tray::attach_window(handle.into(), view.downgrade(), cx);
    });
    cx.run_until_parked();

    // Session must be detached (polls at OUT_OF_VIEW 5 min, not IN_VIEW 60 s).
    let pulses_before = state.lock().unwrap().pulses;
    cx.background_executor.advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(
        state.lock().unwrap().pulses,
        pulses_before,
        "session detached even when window closed before deferred attach_window"
    );

    // Subsequent OpenApp still opens a fresh window cleanly (no dead handle / stuck `opening`).
    let opens_before = *h.opens.borrow();
    tray_state.lock().unwrap().send(TrayCommand::OpenApp);
    cx.run_until_parked();
    assert_eq!(*h.opens.borrow(), opens_before + 1);
    assert_eq!(cx.update(|cx| cx.windows().len()), 1);
}

#[gpui_kit::test]
async fn static_and_demo_mode_omit_tray_toggle_from_command_palette(cx: &mut TestAppContext) {
    let now = recent_now();
    let board =
        Snapshot { now, last_visit: now - 3600, spaces: vec![space("ana", vec![repo("api")])] };
    cx.update(|cx| {
        gpui_kit::init(cx);
        menu::init(cx);
    });

    for demo in [false, true] {
        let board = board.clone();
        let handle = cx.add_window(|window, cx| {
            Dashboard::new(
                board,
                atalaya::Library::beside(std::path::Path::new("board.json")),
                Lang::En,
                demo,
                window,
                cx,
            )
        });
        let mut vcx = VisualTestContext::from_window(handle.into(), cx);
        vcx.update(|window, cx| {
            window.dispatch_action(Box::new(keys::OpenCommands), cx);
            window.render_frame(cx);
        });
        assert!(vcx.update(|window, _| {
            window.try_find_by_label("Menu bar badge, Action").is_none()
                && window.try_find_by_label("System tray icon, Action").is_none()
        }));
        vcx.update(|window, _| window.remove_window());
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
async fn leave_cancels_inflight_open_and_blocks_post_leave_reopen(cx: &mut TestAppContext) {
    let temp = TempHome::new("leave-inflight");
    let home = temp.home();
    let (fake, _state) = Fake::new("ana");
    seed_account(&home, "ana", vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }], None);
    home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
        .unwrap();

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let opens = Rc::new(RefCell::new(0usize));
    let quits = Rc::new(RefCell::new(0usize));
    let session = cx.update(|cx| {
        gpui_kit::init(cx);
        menu::init(cx);
        let router = notify::install(cx);
        let session = cx.new(|_| LiveSession::new(home, Arc::new(fake), Lang::En));
        let opens_c = opens.clone();
        let opener: tray::OpenWindowFn = Rc::new(move |_cx| {
            *opens_c.borrow_mut() += 1;
        });
        let quits_c = quits.clone();
        let quit_fn: tray::QuitFn = Rc::new(move |_cx| {
            *quits_c.borrow_mut() += 1;
        });
        tray::install_with(
            session.clone(),
            router,
            fake_factory(tray_state.clone()),
            opener,
            quit_fn,
            Duration::from_secs(5),
            cx,
        );
        session
    });

    // Simulate async open_window in flight while windowless, then leave() runs before attach_window.
    cx.update(tray::open_app);
    assert_eq!(*opens.borrow(), 1);
    cx.update(tray::leave);
    assert_eq!(*quits.borrow(), 1);

    // Late window completion arrives after leave().
    let handle = cx.add_window(|window, cx| Dashboard::online_session(session.clone(), window, cx));
    let view = cx.update(|cx| handle.entity(cx).unwrap());
    cx.update(|cx| tray::attach_window(handle.into(), view.downgrade(), cx));
    cx.run_until_parked();
    assert!(
        cx.update(|cx| cx.windows().is_empty()),
        "attach_window after leave must remove the late window instead of keeping it open"
    );

    // Post-leave open requests must never spawn another window.
    cx.update(|cx| {
        tray::open_app(cx);
        tray::open_repo("ana".into(), "api".into(), cx);
        tray::open_notice("repo:ana/api".into(), cx);
    });
    cx.run_until_parked();
    assert_eq!(*opens.borrow(), 1, "post-leave open requests must not invoke opener");
}

#[gpui_kit::test]
async fn stale_command_from_stopped_backend_does_not_poison_restarted_tray(
    cx: &mut TestAppContext,
) {
    let temp = TempHome::new("stale-cmd");
    let home = temp.home();
    let (fake, _state) = Fake::new("ana");
    seed_account(&home, "ana", vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }], None);
    home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
        .unwrap();

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
    let mut vcx = h.open_initial(cx);
    let old_tx = tray_state.lock().unwrap().tx.clone().unwrap();

    // Toggle tray OFF then back ON so a fresh backend starts.
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::ToggleTray), cx));
    cx.run_until_parked();
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::ToggleTray), cx));
    cx.run_until_parked();
    assert!(cx.read(tray::is_alive));

    // Stale Unavailable sent from the stopped backend must not affect the restarted tray.
    let _ = old_tx.unbounded_send(TrayCommand::Unavailable);
    cx.run_until_parked();
    cx.background_executor.advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    assert!(cx.read(tray::is_alive), "stale Unavailable must not take down restarted tray");

    h.close_all_windows(cx);
    assert_eq!(*h.quits.borrow(), 0, "closing window must stay alive in restarted tray");
}

#[gpui_kit::test]
async fn all_repos_sso_failure_does_not_advance_freshness_timestamp(cx: &mut TestAppContext) {
    let temp = TempHome::new("sso-all-at");
    let home = temp.home();
    let (fake, state) = Fake::new("ana");
    let old_at = recent_now() - 120;
    let cached = Snapshot {
        now: old_at,
        last_visit: old_at - 3600,
        spaces: vec![space("ana", vec![repo("api")])],
    };
    seed_account(
        &home,
        "ana",
        vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }],
        Some(cached),
    );
    home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
        .unwrap();
    // Mark `api` unread=false in saved board, with missing mark commit so refresh fetches items
    // and hits per-repo Fault::Sso on the only repo.
    state.lock().unwrap().sso_all = true;

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
    let _vcx = h.open_initial(cx);

    assert_eq!(
        cx.read(|cx| h.session.read(cx).last_updated()),
        old_at,
        "all-repo SSO failure must not advance session freshness timestamp"
    );
}

#[gpui_kit::test]
async fn unchanged_poll_does_not_trigger_redundant_tray_updates(cx: &mut TestAppContext) {
    let temp = TempHome::new("no-redundant-updates");
    let home = temp.home();
    let (fake, _state) = Fake::new("ana");
    seed_account(&home, "ana", vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }], None);
    home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
        .unwrap();

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let h = setup_harness(home, fake, Lang::En, tray_state.clone(), Duration::from_secs(5), cx);
    let _vcx = h.open_initial(cx);
    h.close_all_windows(cx);

    let views_before = tray_state.lock().unwrap().views.len();
    cx.update(tray::refresh);
    cx.run_until_parked();
    assert_eq!(
        tray_state.lock().unwrap().views.len(),
        views_before,
        "unchanged poll must not trigger redundant native tray backend updates"
    );
}

#[gpui_kit::test]
async fn pending_repo_open_survives_closing_previous_opening_window_before_attach(
    cx: &mut TestAppContext,
) {
    let temp = TempHome::new("pending-open-race");
    let home = temp.home();
    let (fake, state) = Fake::new("ana");
    state.lock().unwrap().main_state = "FAILURE";
    seed_account(&home, "ana", vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }], None);
    home.save_settings(&Settings { account: "ana".into(), tray: true, ..Settings::default() })
        .unwrap();

    let tray_state = Arc::new(Mutex::new(FakeTrayState::default()));
    let opens = Rc::new(RefCell::new(0usize));
    let deferred = Rc::new(RefCell::new(None));
    let session = cx.update(|cx| {
        gpui_kit::init(cx);
        menu::init(cx);
        let router = notify::install(cx);
        let session = cx.new(|_| LiveSession::new(home, Arc::new(fake), Lang::En));
        let opens_c = opens.clone();
        let deferred_c = deferred.clone();
        let session_c = session.clone();
        let router_c = router.clone();
        let opener: tray::OpenWindowFn = Rc::new(move |cx| {
            let count = {
                let mut n = opens_c.borrow_mut();
                *n += 1;
                *n
            };
            let session = session_c.clone();
            let router = router_c.clone();
            let deferred = deferred_c.clone();
            let opening = cx.open_window(gpui_kit::WindowOptions::default(), move |window, cx| {
                cx.new(|cx| Dashboard::online_session(session, window, cx))
            });
            cx.spawn(async move |cx| {
                if let Ok(handle) = opening.await {
                    let view = cx.update(|cx| handle.entity(cx).unwrap());
                    if count == 1 {
                        // Hold window #1's attach so the test can close it first.
                        *deferred.borrow_mut() =
                            Some((AnyWindowHandle::from(handle), view.downgrade()));
                    } else {
                        cx.update(|cx| {
                            router.attach(handle.into(), view.downgrade(), cx);
                            tray::attach_window(handle.into(), view.downgrade(), cx);
                        });
                    }
                }
            })
            .detach();
        });
        tray::install_with(
            session.clone(),
            router,
            fake_factory(tray_state.clone()),
            opener,
            Rc::new(|_| {}),
            Duration::from_secs(5),
            cx,
        );
        session
    });

    // Window #1 opens, attach is held; wait for initial poll then close window #1 before attach.
    cx.update(tray::open_app);
    cx.run_until_parked();
    let (handle1, view1) = deferred.borrow_mut().take().expect("window #1 opened");
    cx.update(|cx| {
        handle1.update(cx, |_, window, _| window.remove_window()).ok();
    });
    // While window #1's attach hasn't run (`opening == true`), user clicks a repo in the tray.
    cx.update(|cx| tray::open_repo("ana".into(), "api".into(), cx));
    // Now stale attach_window for closed window #1 runs.
    cx.update(|cx| tray::attach_window(handle1, view1, cx));
    cx.run_until_parked();

    assert_eq!(*opens.borrow(), 2, "stale attach_window must replay pending repo open");
    let windows = cx.update(|cx| cx.windows());
    assert_eq!(windows.len(), 1);
    let mut vcx = VisualTestContext::from_window(windows[0], cx);
    vcx.update(|window, cx| window.render_frame(cx));
    assert!(
        vcx.update(|window, _| window.try_find_by_label("api: main is failing").is_some()),
        "replayed repo open must focus ana/api Status view"
    );
    let _ = session;
}
