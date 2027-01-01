//! End-to-end desktop notification lifecycle and click-routing tests.
use atalaya::{Dashboard, keys, menu, notify};
use atalaya_core::{Ci, Item, Kind, Lang, Repo, Snapshot, Space, iso};
use atalaya_github::{Door, Fault, Home, Own, Pick, Saved, Settings, Source};
use gpui_kit::{
    AppContext, SystemNotificationResponse, TestAppContext, VisualTestContext,
    component::TitleBar,
    open_window,
    test::{TestQueryExt, TestWindowExt},
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

const START: i64 = 1_760_000_000;

#[derive(Default)]
struct State {
    me: &'static str,
    main_state: &'static str,
    pr_ci: &'static str,
    extra_repo_main_state: &'static str,
    shared_org_main_state: &'static str,
    /// The session ends halfway through a refresh.
    logged_out: bool,
}

#[derive(Clone)]
struct Fake {
    state: Arc<Mutex<State>>,
}

impl Fake {
    fn new(me: &'static str) -> (Self, Arc<Mutex<State>>) {
        let state = Arc::new(Mutex::new(State {
            me,
            main_state: "SUCCESS",
            pr_ci: "SUCCESS",
            extra_repo_main_state: "SUCCESS",
            shared_org_main_state: "SUCCESS",
            logged_out: false,
        }));
        (Self { state: state.clone() }, state)
    }

    fn pulse(&self, query: &str, state: &State) -> Value {
        let mut answer = json!({
            "rateLimit": {"remaining": 4990, "resetAt": iso(START)},
            "viewer": {"login": state.me, "repositories": {"nodes": []}},
        });
        for n in 0..20 {
            let Some((_, rest)) = query.split_once(&format!("r{n}:repository(")) else { break };
            let asked = rest.split(')').next().unwrap();
            let is_extra = asked.contains("\"web\"") || asked.contains("\"taller\"");
            let main = if asked.contains("\"shared-org\"") {
                state.shared_org_main_state
            } else if is_extra {
                state.extra_repo_main_state
            } else {
                state.main_state
            };
            let pr_nodes = if asked.contains("\"api\"") {
                vec![json!({
                    "number": 7,
                    "isDraft": false,
                    "mergeable": "MERGEABLE",
                    "statusCheckRollup": {
                        "state": state.pr_ci,
                        "contexts": {
                            "checkRunCountsByState": [{"state": state.pr_ci, "count": 1}],
                            "statusContextCountsByState": []
                        }
                    }
                })]
            } else {
                vec![]
            };
            answer[format!("r{n}")] = json!({
                "defaultBranchRef": {
                    "name": "main",
                    "target": {
                        "oid": "abc",
                        "committedDate": iso(START),
                        "statusCheckRollup": {"state": main}
                    }
                },
                "latestRelease": null,
                "viewerPermission": "ADMIN",
                "hasVulnerabilityAlertsEnabled": true,
                "vulnerabilityAlerts": {"nodes": []},
                "lastIssue": {"nodes": []},
                "issues": {"totalCount": 0},
                "lastPull": {"nodes": if pr_nodes.is_empty() { vec![] } else { vec![json!({"updatedAt": iso(START)})] }},
                "pullRequests": {"totalCount": pr_nodes.len(), "nodes": pr_nodes},
            });
        }
        answer
    }
}

impl Door for Fake {
    fn open(&self) -> Result<Arc<dyn Source>, Fault> {
        Ok(Arc::new(self.clone()))
    }
    fn log_in(&self, _: &dyn Fn(String)) -> Result<(), Fault> {
        Ok(())
    }
    fn updated(&self) -> Result<(), Fault> {
        Ok(())
    }
}

impl Source for Fake {
    fn graphql(&self, query: &str) -> Result<Value, Fault> {
        let state = self.state.lock().unwrap();
        if query.contains("rateLimit") {
            return Ok(self.pulse(query, &state));
        }
        if query.contains("search(") && state.logged_out {
            return Err(Fault::LoggedOut);
        }
        if query.contains("pullRequests(") {
            return Ok(json!({
                "repository": {
                    "pullRequests": {
                        "pageInfo": {"hasNextPage": false, "endCursor": null},
                        "nodes": [{
                            "number": 7,
                            "title": "Ship notifications",
                            "body": "Body",
                            "createdAt": iso(START - 60),
                            "updatedAt": iso(START),
                            "closedAt": null,
                            "mergedAt": null,
                            "additions": 2,
                            "deletions": 1,
                            "isDraft": false,
                            "author": {"__typename": "User", "login": state.me},
                            "files": {"nodes": []},
                            "labels": {"nodes": []}
                        }]
                    }
                }
            }));
        }
        Ok(json!({
            "repository": {
                "issues": {
                    "pageInfo": {"hasNextPage": false, "endCursor": null},
                    "nodes": []
                }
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

struct TempHome(PathBuf);

impl TempHome {
    fn new(name: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "atalaya-notify-test-{name}-{}-{}",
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
        let mut saved = Saved::new(START);
        saved.me = me.into();
        saved.board = board;
        saved.marks.insert(format!("{me}/api"), Default::default());
        store.save(&saved).unwrap();
    }
}

fn repo(name: &str) -> Repo {
    Repo {
        name: name.into(),
        owner: None,
        from: None,
        main_failing: false,
        main_cancelled: false,
        release: None,
        released_at: None,
        ahead: 0,
        release_pending: false,
        last_commit: None,
        ready: vec![],
        alerts_on: true,
        alerts_hidden: false,
        unread: false,
        alerts: vec![],
        alerts_total: None,
        batches: vec![],
        items: vec![],
    }
}

fn pr_item(id: &str, title: &str, ci: Option<Ci>) -> Item {
    Item {
        kind: Kind::Pr,
        id: id.into(),
        title: title.into(),
        by: None,
        opened: START - 60,
        touched: START,
        updated: START,
        closed: None,
        merged: false,
        ci,
        conflict: false,
        labels: vec![],
        size: 0,
        files: vec![],
        images: 0,
        unchecked: 0,
    }
}

fn setup_app(cx: &mut TestAppContext) -> notify::Router {
    cx.update(|cx| {
        gpui_kit::init(cx);
        menu::init(cx);
        cx.set_app_identity(notify::APP_ID, notify::APP_NAME);
        notify::install(cx)
    })
}

fn refresh(vcx: &mut VisualTestContext, cx: &mut TestAppContext) {
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::Refresh), cx));
    cx.run_until_parked();
}

fn click(vcx: &mut VisualTestContext, label: &str) {
    vcx.update(|window, cx| {
        let button = window.find_by_label(label).path().last().unwrap().clone();
        window.click(button, cx);
    });
}

#[cfg(target_os = "macos")]
fn view_menu_notifications_checked(cx: &TestAppContext) -> Option<bool> {
    let menus = cx.update(|cx| cx.get_menus())?;
    let view = menus.into_iter().find(|m| m.name.as_ref() == "View")?;
    view.items.into_iter().find_map(|item| match item {
        gpui_kit::OwnedMenuItem::Action { name, checked, .. } if name == "Notifications" => {
            Some(checked)
        }
        _ => None,
    })
}

#[gpui_kit::test]
async fn lifecycle_suppression_coalescing_and_restart_silence(cx: &mut TestAppContext) {
    let router = setup_app(cx);
    let temp = TempHome::new("lifecycle");
    let home = temp.home();
    let (fake, state) = Fake::new("ana");
    seed_account(
        &home,
        "ana",
        vec![
            Pick { owner: "ana".into(), repos: vec!["api".into(), "web".into()] },
            Pick { owner: "shared-org".into(), repos: vec!["common".into()] },
        ],
        None,
    );
    home.save_settings(&Settings { account: "ana".into(), ..Settings::default() }).unwrap();

    let opening = cx.update(|cx| {
        open_window(TitleBar::window_options(), cx, move |window, cx| {
            cx.new(|cx| Dashboard::online(home, Arc::new(fake), Lang::En, window, cx))
        })
    });
    cx.run_until_parked();
    let (handle, view) = opening.await.unwrap();
    cx.update(|cx| router.attach(handle, view.downgrade(), cx));
    let mut vcx = VisualTestContext::from_window(handle, cx);

    // Off by default: first refresh and failure while off emit nothing.
    assert!(!temp.home().settings().notifications);
    #[cfg(target_os = "macos")]
    assert_eq!(view_menu_notifications_checked(cx), Some(false));
    vcx.deactivate_window();
    state.lock().unwrap().main_state = "FAILURE";
    refresh(&mut vcx, cx);
    assert!(cx.shown_system_notifications().is_empty());

    // Toggle ON emits confirmation only (no retroactive failure alert).
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::ToggleNotifications), cx));
    cx.run_until_parked();
    assert!(temp.home().settings().notifications);
    #[cfg(target_os = "macos")]
    assert_eq!(view_menu_notifications_checked(cx), Some(true));
    let tags: Vec<String> =
        cx.shown_system_notifications().into_iter().map(|n| n.tag.to_string()).collect();
    assert_eq!(tags, vec!["enabled"]);

    // While OFF -> failure -> ON: recover to green, then break again while OFF, turn ON -> silent.
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::ToggleNotifications), cx));
    cx.run_until_parked();
    state.lock().unwrap().main_state = "SUCCESS";
    refresh(&mut vcx, cx);
    state.lock().unwrap().main_state = "FAILURE";
    refresh(&mut vcx, cx);
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::ToggleNotifications), cx));
    cx.run_until_parked();
    let tags: Vec<String> =
        cx.shown_system_notifications().into_iter().map(|n| n.tag.to_string()).collect();
    assert_eq!(
        tags,
        vec!["enabled", "enabled"],
        "failure while OFF is never replayed on toggle ON"
    );

    // Active window suppresses notifications and still advances baseline.
    state.lock().unwrap().main_state = "SUCCESS";
    refresh(&mut vcx, cx);
    vcx.update(|window, _| window.activate_window());
    state.lock().unwrap().main_state = "FAILURE";
    refresh(&mut vcx, cx);
    vcx.deactivate_window();
    refresh(&mut vcx, cx);
    assert_eq!(cx.shown_system_notifications().len(), 2, "failure seen while active stays silent");

    // Inactive window: green -> red notifies once, red -> red stays silent.
    state.lock().unwrap().main_state = "SUCCESS";
    refresh(&mut vcx, cx);
    state.lock().unwrap().main_state = "FAILURE";
    refresh(&mut vcx, cx);
    refresh(&mut vcx, cx);
    let last = cx.shown_system_notifications();
    assert_eq!(last.len(), 3);
    assert_eq!(last[2].tag.as_ref(), "repo:ana/api");

    // Two simultaneous failures coalesce into a single summary notification.
    {
        let mut s = state.lock().unwrap();
        s.main_state = "SUCCESS";
        s.extra_repo_main_state = "SUCCESS";
    }
    refresh(&mut vcx, cx);
    {
        let mut s = state.lock().unwrap();
        s.main_state = "FAILURE";
        s.extra_repo_main_state = "FAILURE";
    }
    refresh(&mut vcx, cx);
    let last = cx.shown_system_notifications();
    assert_eq!(last.len(), 4);
    assert!(last[3].tag.starts_with("summary:"));

    // Account switch resets baseline silently, even for a shared org repo that turns red.
    seed_account(
        &temp.home(),
        "bob",
        vec![
            Pick { owner: "bob".into(), repos: vec!["api".into()] },
            Pick { owner: "shared-org".into(), repos: vec!["common".into()] },
        ],
        None,
    );
    {
        let mut s = state.lock().unwrap();
        s.me = "bob";
        s.shared_org_main_state = "FAILURE";
    }
    refresh(&mut vcx, cx);
    assert_eq!(cx.shown_system_notifications().len(), 4, "account switch is silent");
}

#[gpui_kit::test]
async fn restart_from_saved_board_does_not_realert(cx: &mut TestAppContext) {
    let _router = setup_app(cx);
    let temp = TempHome::new("restart");
    let home = temp.home();
    let (fake, state) = Fake::new("ana");
    state.lock().unwrap().main_state = "FAILURE";
    let mut r = repo("api");
    r.main_failing = true;
    let board = Snapshot {
        now: START,
        last_visit: START - 10,
        spaces: vec![Space { name: "Personal".into(), owner: "ana".into(), repos: vec![r] }],
    };
    seed_account(
        &home,
        "ana",
        vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }],
        Some(board),
    );
    home.save_settings(&Settings {
        account: "ana".into(),
        notifications: true,
        ..Settings::default()
    })
    .unwrap();

    let opening = cx.update(|cx| {
        open_window(TitleBar::window_options(), cx, move |window, cx| {
            cx.new(|cx| Dashboard::online(home, Arc::new(fake), Lang::En, window, cx))
        })
    });
    cx.run_until_parked();
    let (handle, _) = opening.await.unwrap();
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.deactivate_window();
    refresh(&mut vcx, cx);
    assert!(cx.shown_system_notifications().is_empty());
}

#[gpui_kit::test]
async fn restart_from_saved_green_board_alerts_on_first_red_poll(cx: &mut TestAppContext) {
    assert_eq!(told_after_restart(false, false, cx).await, ["repo:ana/api"]);
}

#[gpui_kit::test]
async fn a_failure_read_as_the_session_ends_notifies_once(cx: &mut TestAppContext) {
    assert_eq!(told_after_restart(false, true, cx).await, ["repo:ana/api"]);
}

#[gpui_kit::test]
async fn restart_after_a_first_reading_cut_halfway_is_silent(cx: &mut TestAppContext) {
    assert!(told_after_restart(true, false, cx).await.is_empty());
}

/// What is posted when `main` is red in the first two refreshes over a green board.
async fn told_after_restart(
    halfway: bool,
    logged_out: bool,
    cx: &mut TestAppContext,
) -> Vec<String> {
    let _router = setup_app(cx);
    let temp = TempHome::new("restart-green");
    let home = temp.home();
    let (fake, state) = Fake::new("ana");
    {
        let mut s = state.lock().unwrap();
        (s.main_state, s.logged_out) = ("FAILURE", logged_out);
    }
    let board = Snapshot {
        now: START,
        last_visit: START - 10,
        spaces: vec![Space {
            name: "Personal".into(),
            owner: "ana".into(),
            repos: vec![repo("api")],
        }],
    };
    seed_account(
        &home,
        "ana",
        vec![Pick { owner: "ana".into(), repos: vec!["api".into()] }],
        Some(board),
    );
    let store = home.store("ana").unwrap();
    let mut saved = store.saved().unwrap();
    saved.marks.get_mut("ana/api").unwrap().halfway = halfway;
    store.save(&saved).unwrap();
    drop(store);
    home.save_settings(&Settings {
        account: "ana".into(),
        notifications: true,
        ..Settings::default()
    })
    .unwrap();

    let opening = cx.update(|cx| {
        open_window(TitleBar::window_options(), cx, move |window, cx| {
            cx.new(|cx| Dashboard::online(home, Arc::new(fake), Lang::En, window, cx))
        })
    });
    cx.run_until_parked();
    let (handle, _) = opening.await.unwrap();
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.deactivate_window();
    refresh(&mut vcx, cx);
    vcx.update(|window, cx| window.render_frame(cx));
    let connect = vcx.update(|window, _| window.try_find_by_label("Connect GitHub").is_some());
    assert_eq!(connect, logged_out);
    state.lock().unwrap().logged_out = false;
    refresh(&mut vcx, cx);
    if logged_out {
        vcx.update(|window, cx| window.render_frame(cx));
        click(&mut vcx, "Log in with GitHub");
        cx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        assert!(vcx.update(|window, _| window.try_find_by_label("Connect GitHub").is_none()));
    }
    cx.shown_system_notifications().into_iter().map(|n| n.tag.to_string()).collect()
}

struct OfflineDoor;

impl Door for OfflineDoor {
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

#[gpui_kit::test]
async fn click_routing_handles_pending_all_space_overlays_and_missing_pr(cx: &mut TestAppContext) {
    let router = setup_app(cx);
    let temp = TempHome::new("click");
    let home = temp.home();
    let mut ana_app = repo("app");
    ana_app.items.push(pr_item("7", "Ana PR", Some(Ci::Failure)));
    let mut taller_app = repo("app");
    taller_app.items.push(pr_item("9", "Taller PR", Some(Ci::Failure)));
    let board = Snapshot {
        now: START,
        last_visit: START - 10,
        spaces: vec![
            Space { name: "Personal".into(), owner: "ana".into(), repos: vec![ana_app] },
            Space { name: "taller".into(), owner: "taller".into(), repos: vec![taller_app] },
        ],
    };
    seed_account(
        &home,
        "ana",
        vec![
            Pick { owner: "ana".into(), repos: vec!["app".into()] },
            Pick { owner: "taller".into(), repos: vec!["app".into()] },
        ],
        Some(board),
    );
    home.save_settings(&Settings { account: "ana".into(), ..Settings::default() }).unwrap();

    // Simulate click before window opens; Router replays it on attach.
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag: "pr:taller/app#9".into(),
        action_id: None,
    });
    let opening = cx.update(|cx| {
        open_window(TitleBar::window_options(), cx, move |window, cx| {
            cx.new(|cx| Dashboard::online(home, Arc::new(OfflineDoor), Lang::En, window, cx))
        })
    });
    cx.run_until_parked();
    let (handle, view) = opening.await.unwrap();
    cx.update(|cx| router.attach(handle, view.downgrade(), cx));
    cx.run_until_parked();
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.update(|window, cx| window.render_frame(cx));
    assert!(
        vcx.update(|window, _| window.find_by_label("taller/app: 1 PRs").selected() == Some(true))
    );
    assert!(vcx.update(|window, _| window.try_find_by_label("Copy link").is_some()));

    // Open command palette; focus-only/unmatched clicks keep it open.
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::OpenCommands), cx));
    cx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
    assert!(vcx.update(|window, _| window.try_find_by_label("Notifications, Action").is_some()));
    for tag in ["enabled", "summary:1", "repo:nobody/missing"] {
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: tag.into(),
            action_id: None,
        });
        cx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        assert!(
            vcx.update(|window, _| window.try_find_by_label("Search commands").is_some()),
            "overlay stays open for {tag}"
        );
    }

    // The card to connect also gets out of the way.
    vcx.update(|window, cx| window.dispatch_action(Box::new(keys::OpenCommands), cx));
    vcx.update(|window, cx| window.render_frame(cx));
    click(&mut vcx, "Connect GitHub");
    cx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
    assert!(vcx.update(|window, _| window.try_find_by_label("Log in with GitHub").is_some()));

    // Matching navigation click closes overlay and falls back to PRs list when PR is absent.
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag: "pr:ana/app#999".into(),
        action_id: None,
    });
    cx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
    assert!(vcx.update(|window, _| window.try_find_by_label("Search commands").is_none()));
    assert!(vcx.update(|window, _| window.try_find_by_label("Log in with GitHub").is_none()));
    assert!(
        vcx.update(|window, _| window.find_by_label("ana/app: 1 PRs").selected() == Some(true))
    );
}
