//! What is kept on disk, always in a folder made for the test.
use atalaya_core::{Detail, Group, Item, Repo, Snapshot, Space};
use atalaya_github::{Home, Own, Pick, Saved, Settings, arrange, picture_file};
use std::{
    fs,
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("atalaya-{name}-{}", std::process::id()));
        fs::remove_dir_all(&folder).ok();
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn home(&self) -> Home {
        Home { folder: self.0.clone() }
    }

    fn put(&self, file: &str, text: &str) {
        let file = self.0.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn has(&self, file: &str) -> bool {
        self.0.join(file).exists()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

fn picks(owner: &str, repos: &[&str]) -> Vec<Pick> {
    vec![Pick { owner: owner.into(), repos: repos.iter().map(|r| r.to_string()).collect() }]
}

/// A board of `me`, with a collaboration in `team/web`.
fn board(repos: &[&str]) -> Snapshot {
    let mut repos: Vec<Repo> = repos.iter().map(|name| Repo::empty(name)).collect();
    repos.push(Repo { owner: Some("team".into()), ..Repo::empty("web") });
    let space = Space { name: "Personal".into(), owner: "me".into(), repos, group: false };
    Snapshot { now: 100, last_visit: 50, spaces: vec![space] }
}

fn saved(me: &str, repos: &[&str]) -> Saved {
    let mut board = board(repos);
    board.spaces[0].owner = me.into();
    Saved { me: me.into(), board, ..Saved::new(100) }
}

fn item() -> Item {
    serde_json::from_str(r#"{"kind":"pr","id":"7","title":"t","opened":1,"updated":1,"touched":1}"#)
        .unwrap()
}

fn text(pictures: &[&str]) -> Detail {
    let images = pictures.iter().map(|url| (url.to_string(), picture_file(url))).collect();
    Detail { images, ..Detail::default() }
}

#[test]
fn a_repo_that_leaves_takes_only_what_was_its_own() {
    let folder = Folder::new("leaves");
    let store = folder.home().store("me").unwrap();
    let texts = [
        ("me", "app", vec!["a", "shared", "with-other"]),
        ("me", "lib", vec!["l", "shared"]),
        ("team", "web", vec!["w", "with-other"]),
    ];
    for (owner, repo, pictures) in &texts {
        for url in pictures {
            store.save_picture(owner, repo, url, b"png").unwrap();
        }
        store.save_detail(owner, repo, &item(), &text(pictures), Instant::now()).unwrap();
    }
    folder.put("accounts/me/details/me/old.json", "{}");
    folder.put("accounts/me/details/me/broken.json", "{");
    folder.put("outside/keep.json", "{}");
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        folder.0.join("outside"),
        folder.0.join("accounts/me/details/me/linked"),
    )
    .unwrap();

    store.clean(&board(&["lib", "broken"])).unwrap();
    let picture = |url: &str| folder.has(&format!("accounts/me/images/{}", picture_file(url)));
    assert!(!folder.has("accounts/me/details/me/app") && !picture("a"));
    assert!(!folder.has("accounts/me/details/me/old.json"));
    assert!(folder.has("accounts/me/details/me/lib") && folder.has("accounts/me/details/team/web"));
    assert!(["l", "shared", "w", "with-other"].into_iter().all(picture));
    assert!(folder.has("outside/keep.json"), "a link is not followed");
}

#[test]
fn a_text_still_being_read_does_not_bring_back_what_left() {
    let folder = Folder::new("late");
    let store = folder.home().store("me").unwrap();
    let late = store.clone();
    late.save_picture("me", "app", "early", b"png").unwrap();
    late.save_picture("me", "lib", "pending", b"png").unwrap();
    late.save_detail("me", "app", &item(), &text(&["early"]), Instant::now()).unwrap();
    store.clean(&board(&["lib"])).unwrap();
    assert!(late.save_picture("me", "app", "a", b"png").is_err());
    late.save_detail("me", "app", &item(), &text(&[]), Instant::now()).unwrap();
    assert!(!folder.has("accounts/me/details/me/app"));
    let picture = |url: &str| folder.has(&format!("accounts/me/images/{}", picture_file(url)));
    assert!(!picture("early") && !picture("a"));
    assert!(picture("pending"), "its text is about to be saved");
    // Chosen again, it is kept again.
    store.allow(&board(&["app"]));
    late.save_detail("me", "app", &item(), &text(&[]), Instant::now()).unwrap();
    assert!(folder.has("accounts/me/details/me/app"));
}

#[test]
fn a_text_asked_for_earlier_does_not_replace_a_later_one() {
    let folder = Folder::new("order");
    let store = folder.home().store("me").unwrap();
    let first = Instant::now();
    let [second, third] = [1, 2].map(|ms| first + Duration::from_millis(ms));
    let kept = || {
        let file = folder.0.join("accounts/me/details/me/app/pr-7.json");
        serde_json::from_slice::<Detail>(&fs::read(file).unwrap()).unwrap().body
    };
    let save = |body: &str, asked| {
        let text = Detail { body: body.into(), ..Detail::default() };
        store.save_detail("me", "app", &item(), &text, asked).unwrap();
    };
    save("second", second);
    save("first", first);
    assert_eq!(kept(), "second");
    save("third", third);
    assert_eq!(kept(), "third");
}

#[test]
fn a_name_never_leads_out_of_the_folder() {
    let folder = Folder::new("names");
    let home = folder.home();
    assert!(["", "..", "a/b", "a\\b", "."].into_iter().all(|name| home.store(name).is_none()));
    let store = home.store("me").unwrap();
    assert!(store.save_detail("..", "app", &item(), &text(&[]), Instant::now()).is_err());
    assert!(store.save_detail("me", "../../x", &item(), &text(&[]), Instant::now()).is_err());
    folder.put("accounts/me/board.json", "{}");
    assert!(!store.has_picture("../board.json"));
    assert!(!store.has_picture("/etc/passwd"));
    assert!(!store.has_picture("a/b"));
}

#[test]
fn a_write_that_fails_leaves_no_half() {
    let folder = Folder::new("half");
    let home = folder.home();
    // A folder where the file goes makes the last step fail.
    fs::create_dir_all(folder.0.join("settings.json")).unwrap();
    assert!(home.save_settings(&Settings::default()).is_err());
    assert!(!folder.has("settings.part"));
}

#[test]
fn adopting_ignores_the_gathered_space() {
    let folder = Folder::new("gathered");
    let home = folder.home();
    let mut snap = Snapshot {
        now: 100,
        last_visit: 50,
        spaces: vec![
            Space {
                name: "Personal".into(),
                owner: "me".into(),
                repos: vec![Repo::empty("app")],
                group: false,
            },
            Space {
                name: "team".into(),
                owner: "team".into(),
                repos: vec![Repo::empty("app")],
                group: false,
            },
        ],
    };
    snap.gather();
    assert!(snap.spaces[0].is_all());
    let source = folder.0.join("incoming/board.json");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, serde_json::to_vec(&snap).unwrap()).unwrap();

    home.adopt(&source).unwrap();
    assert_eq!(home.settings().account, "me");
    let store = home.store("me").unwrap();
    assert_eq!(
        store.own().picks,
        vec![
            Pick { owner: "me".into(), repos: vec!["app".into()] },
            Pick { owner: "team".into(), repos: vec!["app".into()] },
        ]
    );
}

#[test]
fn the_board_of_before_goes_to_its_account() {
    let folder = Folder::new("before");
    let home = folder.home();
    let old = serde_json::to_string(&saved("Me", &["app"])).unwrap();
    folder.put("board.json", &old);
    folder.put(
        "settings.json",
        r#"{"picks":[{"owner":"Me","repos":["app"]}],"last_visit":42,"dark":true,"split":0.4}"#,
    );
    folder.put("details/Me/app/pr-7.json", "{}");
    folder.put("images/abc", "png");
    home.update().unwrap();
    let settings = home.settings();
    assert_eq!((settings.account.as_str(), settings.dark), ("Me", Some(true)));
    let store = home.store("me").unwrap();
    assert_eq!(store.saved().unwrap(), saved("Me", &["app"]));
    assert_eq!((store.own().picks, store.own().last_visit), (picks("Me", &["app"]), 42));
    assert!(folder.has("accounts/me/details/Me/app/pr-7.json"));
    assert!(folder.has("accounts/me/images/abc") && !folder.has("board.json"));
    // Another account starts with nothing, and this one stays as it was.
    let other = home.store("somebody").unwrap();
    assert!(other.saved().is_none() && other.own() == Own::default());
    home.update().unwrap();
    assert_eq!(home.store("ME").unwrap().own().picks, picks("Me", &["app"]));
}

#[test]
fn a_board_another_account_refreshed_stays_with_its_owner() {
    let folder = Folder::new("refreshed");
    let home = folder.home();
    let board = Saved { me: "other".into(), ..saved("me", &["app"]) };
    folder.put("board.json", &serde_json::to_string(&board).unwrap());
    folder.put("settings.json", r#"{"picks":[{"owner":"me","repos":["app"]}]}"#);
    home.update().unwrap();
    assert_eq!(home.settings().account, "me");
    assert_eq!(home.store("me").unwrap().own().picks, picks("me", &["app"]));
    assert!(folder.has("accounts/me/board.json") && !folder.has("accounts/other"));
}

#[test]
fn what_is_in_both_places_stays_in_both() {
    let folder = Folder::new("both");
    let home = folder.home();
    folder.put("board.json", &serde_json::to_string(&saved("me", &["app"])).unwrap());
    folder.put("accounts/me/settings.json", r#"{"last_visit":5}"#);
    folder.put("settings.json", r#"{"picks":[{"owner":"me","repos":["app"]}]}"#);
    folder.put("details/me/app/pr-7.json", "old");
    folder.put("details/me/app/pr-8.json", "only old");
    folder.put("accounts/me/details/me/app/pr-7.json", "new");
    folder.put("images/abc", "png");
    home.update().unwrap();
    let text = |file: &str| fs::read_to_string(folder.0.join(file)).unwrap();
    assert_eq!(text("details/me/app/pr-7.json"), "old");
    assert_eq!(text("accounts/me/details/me/app/pr-7.json"), "new");
    assert_eq!(text("accounts/me/details/me/app/pr-8.json"), "only old");
    assert!(folder.has("accounts/me/images/abc") && !folder.has("images"));
    assert_eq!(home.store("me").unwrap().saved().unwrap(), saved("me", &["app"]));
    assert_eq!(home.store("me").unwrap().own().picks, picks("me", &["app"]));
}

#[test]
fn repos_chosen_before_the_first_board_are_not_lost() {
    let folder = Folder::new("chosen");
    folder.put("settings.json", r#"{"picks":[{"owner":"me","repos":["app"]}]}"#);
    let home = folder.home();
    home.update().unwrap();
    assert_eq!(home.settings().account, "me");
    assert_eq!(home.store("me").unwrap().own().picks, picks("me", &["app"]));
}

#[test]
fn settings_that_cannot_be_read_are_kept_and_the_repos_stay() {
    let folder = Folder::new("settings");
    let home = folder.home();
    assert_eq!(home.settings(), Settings::default());
    let store = home.store("me").unwrap();
    store.save(&saved("me", &["app"])).unwrap();
    folder.put("accounts/me/settings.json", r#"{"picks": 3}"#);
    folder.put("settings.json", r#"{"dark": "yes"}"#);
    assert_eq!(home.settings().account, "me");
    assert_eq!(store.own().picks, picks("me", &["app"]));
    assert!(folder.has("settings.broken.json"));
    assert!(folder.has("accounts/me/settings.broken.json"));
}

#[test]
fn column_order_round_trips_and_accepts_missing_or_null() {
    let folder = Folder::new("column-order");
    let home = folder.home();
    for raw in [r#"{}"#, r#"{"column_order": null}"#, r#"{"column_order": []}"#] {
        folder.put("settings.json", raw);
        let settings = home.settings();
        assert!(!folder.has("settings.broken.json"), "should not quarantine {raw}");
        if raw.contains("[]") {
            assert_eq!(settings.column_order, Some(vec![]));
        } else {
            assert_eq!(settings.column_order, None);
        }
    }
    let order = vec!["project".into(), "issues".into(), "prs".into()];
    let saved = Settings { column_order: Some(order.clone()), ..Settings::default() };
    home.save_settings(&saved).unwrap();
    assert_eq!(home.settings().column_order, Some(order));
}

#[cfg(unix)]
#[test]
fn only_the_user_can_read_it() {
    use std::{os::unix::fs::PermissionsExt, path::Path};
    fn open_to_others(path: &Path) -> Vec<PathBuf> {
        let mode = fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let right = if path.is_dir() { 0o700 } else { 0o600 };
        let mut wrong = if mode == right { vec![] } else { vec![path.to_path_buf()] };
        if path.is_dir() {
            let inside = fs::read_dir(path).unwrap().map(|e| open_to_others(&e.unwrap().path()));
            wrong.extend(inside.flatten());
        }
        wrong
    }
    let folder = Folder::new("private");
    let home = folder.home();
    folder.put("board.json", &serde_json::to_string(&saved("me", &["app"])).unwrap());
    folder.put("details/me/app/pr-7.json", "{}");
    folder.put("images/abc", "png");
    folder.put("atalaya.log", "");
    for (path, mode) in [("", 0o755), ("details/me", 0o755), ("images/abc", 0o644)] {
        fs::set_permissions(folder.0.join(path), fs::Permissions::from_mode(mode)).unwrap();
    }
    let _lock = home.lock().unwrap().unwrap();
    home.update().unwrap();
    assert_eq!(open_to_others(&folder.0), Vec::<PathBuf>::new());

    let new = Home { folder: folder.0.join("new") };
    let _lock = new.lock().unwrap().unwrap();
    let store = new.store("me").unwrap();
    store.save(&saved("me", &[])).unwrap();
    store.save_own(&Own::default()).unwrap();
    store.save_picture("me", "app", "a", b"png").unwrap();
    store.save_detail("me", "app", &item(), &text(&["a"]), Instant::now()).unwrap();
    new.save_settings(&Settings::default()).unwrap();
    new.log("a line");
    assert_eq!(open_to_others(&new.folder), Vec::<PathBuf>::new());
}

/// Not a test of its own: the other copy of the one below, which ends without letting go.
#[test]
fn another_copy() {
    let Some(folder) = std::env::var_os("ATALAYA_TEST_LOCK") else { return };
    let _lock = Home { folder: folder.into() }.lock().unwrap().unwrap();
    println!("\nlocked");
    std::thread::sleep(std::time::Duration::from_secs(60));
}

#[test]
fn one_copy_at_a_time_until_its_process_ends() {
    let folder = Folder::new("lock");
    let home = folder.home();
    let mut other = Command::new(std::env::current_exe().unwrap())
        .args(["another_copy", "--exact", "--nocapture"])
        .env("ATALAYA_TEST_LOCK", &folder.0)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let said = BufReader::new(other.stdout.take().unwrap());
    let locked = said.lines().map_while(Result::ok).any(|line| line == "locked");
    let busy = home.lock().unwrap().is_none();
    other.kill().unwrap();
    other.wait().unwrap();
    assert!(locked && busy);
    let lock = home.lock().unwrap();
    assert!(lock.is_some() && home.lock().unwrap().is_none());
    drop(lock);
    assert!(home.lock().unwrap().is_some());
}

#[test]
fn older_settings_default_notifications_to_false() {
    let old: Settings =
        serde_json::from_str(r#"{"dark":true,"lang":"en","account":"ana"}"#).unwrap();
    assert!(!old.notifications);
    let saved = Settings { notifications: true, ..old };
    let round: Settings = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
    assert!(round.notifications);
}

#[test]
fn own_defaults_and_partial_groups_deserialize_cleanly() {
    let legacy: Own =
        serde_json::from_str(r#"{"picks":[{"owner":"me","repos":["app"]}]}"#).unwrap();
    assert!(legacy.groups.is_empty());
    assert!(legacy.pinned.is_empty());

    let encoded = serde_json::to_value(&legacy).unwrap();
    assert!(encoded.get("groups").is_none());
    assert!(encoded.get("pinned").is_none());

    let folder = Folder::new("partial-groups");
    let store = folder.home().store("me").unwrap();
    folder.put(
        "accounts/me/settings.json",
        r#"{"picks":[{"owner":"me","repos":["app"]}],"groups":[{"name":"x"}]}"#,
    );
    let own = store.own();
    assert_eq!(own.picks, picks("me", &["app"]));
    assert_eq!(own.groups, vec![Group { name: "x".into(), repos: vec![] }]);
    assert!(!folder.has("accounts/me/settings.broken.json"));

    let full = Own {
        picks: picks("me", &["app", "lib"]),
        groups: vec![Group { name: "Core".into(), repos: vec!["me/app".into()] }],
        pinned: vec!["me/lib".into()],
        ..Own::default()
    };
    store.save_own(&full).unwrap();
    assert_eq!(store.own(), full);
}

#[test]
fn prune_unpicked_drops_removed_and_malformed_refs_but_keeps_empty_groups() {
    let mut own = Own {
        picks: vec![
            Pick { owner: "me".into(), repos: vec!["app".into()] },
            Pick { owner: "org".into(), repos: vec!["web".into()] },
        ],
        groups: vec![
            Group {
                name: "Keep".into(),
                repos: vec!["ME/app".into(), "me/web".into(), "org/web".into(), "malformed".into()],
            },
            Group { name: "BecomesEmpty".into(), repos: vec!["me/gone".into()] },
        ],
        pinned: vec!["ORG/web".into(), "me/web".into(), "bad".into()],
        ..Own::default()
    };
    own.prune_unpicked();
    assert_eq!(own.pinned, vec!["ORG/web"]);
    assert_eq!(
        own.groups,
        vec![
            Group { name: "Keep".into(), repos: vec!["ME/app".into(), "org/web".into()] },
            Group { name: "BecomesEmpty".into(), repos: vec![] },
        ]
    );
}

#[test]
fn arrange_ignores_all_and_group_spaces() {
    let mut snap = board(&["app"]);
    snap.spaces.push(Space {
        name: "org".into(),
        owner: "org".into(),
        repos: vec![Repo::empty("web")],
        group: false,
    });
    snap.gather();
    snap.gather_groups(&[Group { name: "Focus".into(), repos: vec!["me/app".into()] }]);
    snap.spaces.push(Space {
        name: "Manual".into(),
        owner: String::new(),
        repos: vec![
            Repo { from: Some("me".into()), ..Repo::empty("app") },
            Repo { owner: Some("team".into()), ..Repo::empty("web") },
        ],
        group: true,
    });

    let chosen = vec![
        Pick { owner: "me".into(), repos: vec!["app".into()] },
        Pick { owner: "org".into(), repos: vec!["web".into()] },
    ];
    let changed = arrange(&mut snap, "me", &chosen);
    assert!(!changed);
    assert_eq!(snap.spaces.len(), 2);
    assert!(snap.spaces.iter().all(|s| !s.is_virtual() && !s.owner.is_empty()));
    assert_eq!(snap.spaces[0].own().len(), 1);
    let elsewhere: Vec<_> = snap.spaces[0].repos.iter().filter(|r| r.owner.is_some()).collect();
    assert_eq!(elsewhere.len(), 1);
}

#[test]
fn save_omits_virtual_all_and_group_spaces() {
    let folder = Folder::new("save-virtual");
    let store = folder.home().store("me").unwrap();
    let mut s = saved("me", &["app"]);
    s.mine_at = 77;
    s.board.spaces.push(Space {
        name: "org".into(),
        owner: "org".into(),
        repos: vec![Repo::empty("web")],
        group: false,
    });
    let expected = s.clone();
    s.board.gather();
    s.board.gather_groups(&[Group { name: "Focus".into(), repos: vec!["me/app".into()] }]);
    assert!(s.board.spaces.iter().any(Space::is_virtual));

    store.save(&s).unwrap();
    let reloaded = store.saved().unwrap();
    assert_eq!(reloaded, expected);
    assert!(reloaded.board.spaces.iter().all(|sp| !sp.is_virtual()));
}

#[test]
fn a_board_dated_out_of_range_is_not_adopted() {
    let folder = Folder::new("dated");
    // Milliseconds where seconds go.
    let dated = Snapshot { now: 1_800_000_000_000, ..board(&["app"]) };
    folder.put("bundle/board.json", &serde_json::to_string(&dated).unwrap());
    let home = Home { folder: folder.0.join("home") };
    assert!(home.adopt(&folder.0.join("bundle/board.json")).is_err());
    assert!(!folder.has("home"));
}

#[test]
fn settings_tray_defaults_to_false_and_round_trips() {
    let folder = Folder::new("settings-tray");
    folder.put("settings.json", r#"{"account":"ana","notifications":true}"#);
    let home = folder.home();
    let legacy = home.settings();
    assert!(legacy.notifications);
    assert!(!legacy.tray, "legacy settings without tray default to false");

    let updated = Settings { tray: true, ..legacy };
    home.save_settings(&updated).unwrap();
    let reloaded = home.settings();
    assert!(reloaded.tray);
    assert!(reloaded.notifications);
    assert_eq!(reloaded.account, "ana");
}
