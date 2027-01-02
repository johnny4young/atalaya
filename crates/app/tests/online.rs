//! The window over a made-up GitHub: logging in, choosing repos, refreshing and reading.
mod screen;

use atalaya::{Dashboard, keys, updates::Way};
use atalaya_core::{Lang, iso};
use atalaya_github::{Door, Fault, Home, Own, Pick, Source};
use screen::Screen;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const PICTURE: &str =
    "https://github.com/user-attachments/assets/0b1c2d3e-0000-4000-8000-123456789abc";

#[derive(Default)]
struct World {
    fault: Option<Fault>,
    /// The account of the session.
    me: &'static str,
    /// What the next refreshes find, before `me` and `down`.
    pulses: Vec<Result<&'static str, Fault>>,
    /// Fails every question from now on.
    down: Option<Fault>,
    /// The issues of faro do not come, so its read breaks halfway.
    half: bool,
    /// Fails the search for work elsewhere.
    search: Option<Fault>,
    /// Seconds after the start of the last change of the PR.
    changed: i64,
    ci: &'static str,
    title: &'static str,
    created: bool,
    /// PRs of faro still open.
    open: Vec<i64>,
    /// What the login ends with.
    login: Option<Fault>,
    asked: Vec<String>,
    /// The last version of Atalaya. While it is empty, GitHub does not say.
    version: &'static str,
}

#[derive(Clone)]
struct Fake {
    world: Arc<Mutex<World>>,
    start: i64,
}

impl Door for Fake {
    fn open(&self) -> Result<Arc<dyn Source>, Fault> {
        match &self.world.lock().unwrap().fault {
            Some(fault) => Err(fault.clone()),
            None => Ok(Arc::new(self.clone())),
        }
    }

    fn log_in(&self, say: &dyn Fn(String)) -> Result<(), Fault> {
        say("1A2B-C3D4".into());
        // The user is still in GitHub: nothing changes until the test says so.
        self.world.lock().unwrap().login.clone().map_or(Ok(()), Err)
    }

    fn updated(&self) -> Result<(), Fault> {
        match &self.world.lock().unwrap().login {
            Some(fault @ Fault::Outdated(_)) => Err(fault.clone()),
            _ => Ok(()),
        }
    }
}

impl Fake {
    fn repo(&self, name: &str, days: i64, private: bool) -> Value {
        json!({"name": name, "isPrivate": private, "isArchived": false, "isFork": false,
            "pushedAt": iso(self.start - days * 86_400), "createdAt": iso(self.start - 90 * 86_400)})
    }

    fn pulse(&self, query: &str, world: &World) -> Value {
        let mut answer = json!({
            "rateLimit": {"remaining": 4990, "resetAt": iso(self.start)},
            "viewer": {"login": world.me, "repositories": {"nodes": []}},
        });
        if world.created {
            answer["viewer"]["repositories"]["nodes"] =
                json!([{"nameWithOwner": "ana/recien", "createdAt": iso(self.start + 100)}]);
        }
        for n in 0..20 {
            let Some((_, rest)) = query.split_once(&format!("r{n}:repository(")) else { break };
            let asked = rest.split(')').next().unwrap();
            if asked.contains("\"perdido\"") {
                continue;
            }
            let with_pr = asked.contains("\"faro\"");
            let open = |number: &i64| {
                json!({"number": number, "isDraft": false, "mergeable": "MERGEABLE", "statusCheckRollup": {
                "state": world.ci, "contexts": {"checkRunCountsByState": [{"state": world.ci, "count": 1}], "statusContextCountsByState": []}}})
            };
            answer[format!("r{n}")] = json!({
                "defaultBranchRef": null, "latestRelease": null, "viewerPermission": "ADMIN", "hasVulnerabilityAlertsEnabled": true, "vulnerabilityAlerts": {"nodes": []},
                "lastIssue": {"nodes": []}, "issues": {"totalCount": 0},
                "lastPull": {"nodes": if with_pr { vec![json!({"updatedAt": iso(self.start + world.changed)})] } else { vec![] }},
                "pullRequests": {"totalCount": if with_pr { world.open.len() } else { 0 }, "nodes": if with_pr { world.open.iter().map(open).collect() } else { vec![] }},
            });
        }
        answer
    }
}

impl Source for Fake {
    fn graphql(&self, query: &str) -> Result<Value, Fault> {
        let mut world = self.world.lock().unwrap();
        world.asked.push(query.into());
        if query.contains("rateLimit") && !world.pulses.is_empty() {
            let login = world.pulses.remove(0)?;
            let mut answer = self.pulse(query, &world);
            answer["viewer"]["login"] = json!(login);
            return Ok(answer);
        }
        if let Some(down) = &world.down {
            return Err(down.clone());
        }
        if world.half
            && !query.contains("rateLimit")
            && query.contains("issues(")
            && query.contains("\"faro\"")
        {
            return Err(Fault::Other("boom".into()));
        }
        let page = |nodes: Vec<Value>| json!({"pageInfo": {"hasNextPage": false}, "nodes": nodes});
        let body = format!("Texto {}\n\n![foto]({PICTURE})", world.title);
        Ok(if query.starts_with("{viewer{") {
            json!({"viewer": {"login": world.me, "organizations": {"nodes": [{"login": "taller"}, {"login": "vecina"}]}}})
        } else if query.contains("repositoryOwner") {
            let repos = if query.contains("\"taller\"") {
                vec![self.repo("taller-api", 2, true)]
            } else if query.contains("\"vecina\"") {
                vec![self.repo("telar", 2, false)]
            } else {
                let mut own = vec![
                    self.repo("faro", 1, false),
                    self.repo("brisa", 3, true),
                    self.repo("viejo", 80, false),
                ];
                if world.created {
                    let mut new = self.repo("recien", 0, false);
                    new["createdAt"] = json!(iso(self.start + 100));
                    own.insert(0, new);
                }
                own.extend((0..15).map(|n| self.repo(&format!("cajon-{n}"), 100 + n, false)));
                own
            };
            json!({"repositoryOwner": {"repositories": page(repos)}})
        } else if query.contains("rateLimit") {
            self.pulse(query, &world)
        } else if query.contains("search(") {
            if let Some(fault) = world.search.clone() {
                return Err(fault);
            }
            json!({"recent": {"nodes": []}, "open": {"nodes": []}})
        } else if query.contains("it:") {
            let html = format!(
                "<img src=\"https://private-user-images.githubusercontent.com/1/2-{}.png?jwt=a\">",
                &PICTURE[PICTURE.len() - 36..]
            );
            json!({"repository": {"it": {"author": {"login": "ana"}, "body": body, "bodyHTML": html,
                "updatedAt": iso(self.start + world.changed), "additions": 4, "deletions": 1,
                "comments": page(vec![]), "reviews": page(vec![]), "reviewThreads": page(vec![])}}})
        } else if query.contains("pullRequests(") && query.contains("\"faro\"") {
            let ended = |n: &i64| (!world.open.contains(n)).then(|| iso(self.start));
            let known =
                [7, 8].iter().filter(|n| **n == 7 || world.open.contains(n) || world.changed > 60);
            let known = known.filter(|n| world.open.contains(n) || !query.contains("states:OPEN"));
            json!({"repository": {"pullRequests": page(known.map(|n| json!({
                "number": n, "closedAt": ended(n), "mergedAt": ended(n), "title": world.title, "body": body, "createdAt": iso(self.start - 7200),
                "updatedAt": iso(self.start + world.changed), "additions": 4, "deletions": 1,
                "author": {"login": "ana", "__typename": "User"}, "files": {"nodes": []}, "labels": {"nodes": []},
            })).collect())}})
        } else {
            json!({"repository": {"pullRequests": page(vec![]), "issues": page(vec![]), "releases": page(vec![])}})
        })
    }

    fn rest(&self, path: &str) -> Result<String, Fault> {
        if path.ends_with("atalaya/releases/latest") {
            return match self.world.lock().unwrap().version {
                "" => Err(Fault::Offline),
                version => Ok(json!({ "tag_name": version }).to_string()),
            };
        }
        Ok("[]".into())
    }

    fn picture(&self, at: &str) -> Result<Vec<u8>, Fault> {
        assert!(at.contains("jwt="), "{at}");
        let mut bytes = std::io::Cursor::new(vec![]);
        let picture = image::RgbImage::from_pixel(640, 360, image::Rgb([90, 140, 200]));
        picture.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        Ok(bytes.into_inner())
    }
}

/// The name of what refreshes, which starts with what it shows.
fn chip(s: &mut Screen) -> String {
    use gpui_kit::{Role, test::TestQueryExt};
    s.with(|window, _| {
        let buttons = window.find_all_by_role(Role::Button);
        let names = buttons.iter().filter_map(|b| b.label());
        names.filter(|name| name.ends_with(", Actualizar")).collect::<Vec<_>>().join(" | ")
    })
}

fn refresh(s: &mut Screen) {
    let chip = chip(s);
    s.click(&chip);
}

fn main() {
    let start = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    let world = World {
        me: "ana",
        fault: Some(Fault::NoGh),
        ci: "SUCCESS",
        title: "Luz nueva",
        open: vec![7],
        ..World::default()
    };
    let world = Arc::new(Mutex::new(world));
    let fake = Fake { world: world.clone(), start };
    let folder = std::env::temp_dir().join(format!("atalaya-online-{}", std::process::id()));
    let home = Home { folder: folder.clone() };
    let open = |fake: &Fake| {
        let (home, door) = (Home { folder: folder.clone() }, Arc::new(fake.clone()));
        Screen::draw(1440., 900., move |window, cx| {
            Dashboard::online(home, door, Lang::Es, window, cx)
        })
    };

    // Without `gh`: the way to install it, and the next step comes by itself.
    let mut s = open(&fake);
    s.load();
    assert_eq!(&*gpui_kit::component::locale(), "es", "also what the components say");
    assert!(s.shows("Copiar comando") || s.shows("Abrir cli.github.com"));
    s.capture("20-no-gh");
    let old = Fault::Outdated("/usr/bin/gh".into());
    let too_old = "/usr/bin/gh es muy viejo: necesitas la 2.48 o posterior.";
    world.lock().unwrap().fault = Some(old.clone());
    s.after(3100);
    s.load();
    assert!(s.shows(too_old));
    assert!(s.shows("Copiar comando") || s.shows("Abrir cli.github.com"));
    s.capture("20-old-gh");
    world.lock().unwrap().fault = Some(Fault::LoggedOut);
    s.after(3100);
    s.load();
    assert!(s.shows("Entrar con GitHub"));
    s.capture("21-logged-out");
    s.click("Entrar con GitHub");
    s.load();
    s.capture("22-code");
    assert!(s.shows("Copiar código y abrir GitHub"));

    // A session GitHub turns down from the start asks to log in again.
    (world.lock().unwrap().fault, world.lock().unwrap().down) = (None, Some(Fault::LoggedOut));
    s.after(3100);
    s.load();
    assert!(s.shows("Entrar con GitHub"), "a turned down session has a way in");

    // The old `gh` that had it cannot renew it: how to update it stays until there is a newer one.
    world.lock().unwrap().login = Some(old.clone());
    s.click("Entrar con GitHub");
    s.load();
    world.lock().unwrap().asked.clear();
    s.after(3100);
    s.load();
    assert!(s.shows(too_old));
    assert!(world.lock().unwrap().asked.is_empty(), "GitHub already said no to that session");
    world.lock().unwrap().login = None;
    s.after(3100);
    s.load();
    assert!(s.shows("Entrar con GitHub"), "with a newer one, it goes on by itself");
    world.lock().unwrap().login = Some(old.clone());
    s.click("Entrar con GitHub");
    s.load();
    world.lock().unwrap().asked.clear();
    s.front(false);
    s.front(true);
    s.load();
    assert!(!world.lock().unwrap().asked.is_empty(), "they may have logged in from a terminal");
    assert!(s.shows(too_old));
    world.lock().unwrap().login = None;
    s.after(3100);
    s.load();
    assert!(s.shows("Entrar con GitHub"));

    // Inside: the repos in use are on the board and the list is open to change them.
    world.lock().unwrap().down = Some(Fault::Limited);
    s.click("Entrar con GitHub");
    s.load();
    world.lock().unwrap().down = None;
    for front in [true, false, true, false] {
        s.after(4 * 60 * 1000);
        s.front(front);
    }
    s.load();
    s.capture("23-welcome");
    assert!(s.is_on("ana/faro") && s.is_on("ana/brisa") && !s.is_on("ana/viejo"));
    assert!(!s.shows("taller/taller-api"), "an organization not in use stays folded");
    assert!(s.shows("ana/cajon-6") && !s.shows("ana/cajon-7"));
    s.click("ana: 8 más");
    s.settle();
    assert!(s.shows("ana/cajon-7"));
    s.write("taller");
    s.load();
    s.settle();
    s.click("taller/taller-api");
    s.settle();
    assert!(s.is_on("taller/taller-api"));
    s.press("secondary-a");
    s.write("vie");
    s.load();
    assert!(s.shows("ana/viejo") && !s.shows("ana/faro"));
    s.capture("24-search");
    world.lock().unwrap().asked.clear();
    // The arrows walk the list from its search: the owner first, then its repo.
    s.press("down");
    s.press("down");
    s.capture("36-repo-reached");
    s.press("enter");
    s.settle();
    assert!(s.is_on("ana/viejo"), "Enter takes the repo the arrows reached");
    s.press("escape");
    s.settle();
    s.capture("34-repo-awaited");
    s.after(1000);
    s.load();
    let asked = |name: &str| world.lock().unwrap().asked.iter().any(|q| q.contains(name));
    assert!(asked("\"viejo\""), "closing the list does not forget what was chosen");
    assert!(s.shows("viejo: Histórico") && s.shows("faro: 1 PRs"));
    s.capture("25-board");
    assert_eq!(home.store("ana").unwrap().own().picks.len(), 2);
    assert!(s.shows("Espacio: Todos") && s.shows("taller-api: Histórico"), "nothing goes unseen");
    s.click("Espacio: Todos");
    s.settle();
    s.click("Personal");
    s.settle();
    refresh(&mut s);
    s.load();
    assert!(s.shows("Espacio: Personal") && !s.shows("taller-api: Histórico"), "it stays there");
    s.click("Espacio: Personal");
    s.settle();
    s.click("Todos");
    s.settle();

    // Open a PR: its text and picture are read and kept.
    s.click("faro: 1 PRs");
    s.settle();
    s.press_at_once("enter");
    assert!(s.shows("Cargando…"), "lines stand for the text until it is read");
    s.load();
    assert!(!s.shows("Cargando…"));
    s.capture("26-reading");
    assert!(folder.join("accounts/ana/details/ana/faro/pr-7.json").exists());
    assert_eq!(std::fs::read_dir(folder.join("accounts/ana/images")).unwrap().count(), 1);
    s.click("Imagen 1");
    s.press(keys::REPOS);
    s.settle();
    assert!(!s.shows("ana/faro"), "the list of repos does not open behind a picture");
    s.press("escape");
    s.settle();

    // A refresh changes the PR under the reader without closing it.
    {
        let mut world = world.lock().unwrap();
        (world.changed, world.ci, world.title, world.created) =
            (50, "FAILURE", "Luz más clara", true);
        world.asked.clear();
    }
    refresh(&mut s);
    s.load();
    s.capture("27-reading-after-refresh");
    let kept =
        std::fs::read_to_string(folder.join("accounts/ana/details/ana/faro/pr-7.json")).unwrap();
    assert!(kept.contains("Texto Luz más clara"));
    assert_eq!(std::fs::read_dir(folder.join("accounts/ana/images")).unwrap().count(), 1);
    s.press("escape");
    s.press("escape");
    s.settle();
    assert!(s.shows("faro: 1 PR fallando"));

    // The repo created meanwhile is announced and found. The arrows stay where they were.
    for key in [keys::REPOS, "down", "down"] {
        s.press_at_once(key);
    }
    s.load();
    s.press("enter");
    s.settle();
    assert!(!s.is_on("ana/recien") && !s.is_on("ana/faro"), "Enter takes the line it was on");
    s.press("enter");
    s.settle();
    assert!(s.is_on("ana/faro"));
    s.press(keys::EXPAND);
    s.write("faro");
    s.load();
    assert!(!s.shows("ana/recien"), "expanding the panel leaves the search as it was");
    s.press(keys::EXPAND);
    for _ in 0..4 {
        s.press("backspace");
    }
    // A repo past the first ones leaves the list when it is taken off, and Enter has no line left.
    s.write("cajon-9");
    s.load();
    s.click("ana/cajon-9");
    for _ in 0..7 {
        s.press("backspace");
    }
    s.load();
    let walk = |s: &mut Screen| (0..12).for_each(|_| s.press("down"));
    walk(&mut s);
    assert!(s.is_on("ana/cajon-9"));
    s.press("enter");
    s.settle();
    s.press("enter");
    s.settle();
    assert!(!s.shows("ana/cajon-9") && !s.shows("ana/cajon-6"));
    // On the line that shows the rest, it goes on to the first of them.
    walk(&mut s);
    for on in [false, true, false] {
        s.press("enter");
        s.settle();
        assert_eq!(s.is_on("ana/cajon-6"), on);
    }
    for _ in 0..11 {
        s.press("up");
    }
    s.settle();
    s.capture("28-new-repo");
    assert!(s.shows("ana/recien") && !s.is_on("ana/recien"));
    s.click("Elegir repos");
    s.load();
    assert!(!s.shows("ana/recien"), "the same button closes the list");
    s.click("Elegir repos");
    s.load();
    s.click("ana/viejo");
    s.press("escape");
    s.after(1000);
    s.load();
    assert!(!s.shows("viejo: Histórico"));

    let prs_dx = s.left("Ordenar por Bugs") - s.center_x("Ordenar por PRs");
    let held = s.drag_hold_x("Ordenar por PRs", prs_dx);
    s.press(keys::REPOS);
    s.settle();
    assert!(s.shows("Buscar repos"), "the list of repos opens");
    s.hold_at(held);
    s.release_at(held);
    s.settle();
    assert_eq!(home.settings().column_order, None, "choosing repos cancels the drag");
    assert!(s.left("Ordenar por PRs") < s.left("Ordenar por Issues"));
    s.press("escape");
    s.settle();

    // It refreshes by itself, and says when it cannot.
    world.lock().unwrap().asked.clear();
    s.after(5 * 60 * 1000 + 100);
    s.load();
    assert_eq!(world.lock().unwrap().asked.len(), 1, "nothing changed: one question");
    world.lock().unwrap().down = Some(Fault::Limited);
    refresh(&mut s);
    s.load();
    world.lock().unwrap().down = None;
    world.lock().unwrap().asked.clear();
    for front in [true, false, true, false] {
        s.after(4 * 60 * 1000);
        s.front(front);
    }
    s.load();
    assert!(asked("rateLimit"), "going from window to window does not put it off");
    world.lock().unwrap().down = Some(Fault::Offline);
    refresh(&mut s);
    s.load();
    s.capture("29-offline");
    assert_eq!(chip(&mut s), "Sin conexión, Actualizar");
    s.click("Idioma: Español");
    s.settle();
    assert!(s.shows("No connection, Refresh"));
    s.click("Language: English");
    s.settle();
    assert!(s.shows("faro: 1 PR fallando"));

    // SAML SSO shows localized remediation without closing the session or blocking refreshes.
    world.lock().unwrap().down = Some(Fault::Sso);
    refresh(&mut s);
    s.load();
    assert_eq!(chip(&mut s), "Requiere SSO, Actualizar");
    assert!(!s.shows("Conectar GitHub"));
    s.point("Hoy");
    let sso = chip(&mut s);
    s.point(&sso);
    s.capture("37-sso");
    world.lock().unwrap().down = None;
    world.lock().unwrap().asked.clear();
    refresh(&mut s);
    s.load();
    assert!(asked("rateLimit"));
    assert!(!chip(&mut s).contains("SSO"));

    // A session GitHub turns down is asked for again over the board, without insisting.
    world.lock().unwrap().down = Some(Fault::LoggedOut);
    refresh(&mut s);
    s.load();
    world.lock().unwrap().asked.clear();
    s.after(10 * 60 * 1000);
    s.load();
    assert!(world.lock().unwrap().asked.is_empty());
    s.click("Conectar GitHub");
    s.load();
    s.capture("31-refused");
    assert!(s.shows("Entrar con GitHub") && s.shows("faro: 1 PR fallando"));
    s.press("escape");
    s.settle();
    assert!(!s.shows("Entrar con GitHub"));
    // A login that fails says why, and stays when the user comes back from the browser.
    world.lock().unwrap().login = Some(Fault::Other("the code expired".into()));
    s.click("Conectar GitHub");
    s.load();
    world.lock().unwrap().asked.clear();
    s.click("Entrar con GitHub");
    s.load();
    s.capture("32-login-failed");
    assert!(s.shows("Entrar con GitHub") && !asked("rateLimit"));
    s.front(false);
    s.front(true);
    s.load();
    assert!(s.shows("Entrar con GitHub"));
    // An old `gh` says so over the board too, until there is a newer one.
    world.lock().unwrap().login = Some(old);
    s.click("Entrar con GitHub");
    s.load();
    s.front(false);
    s.front(true);
    s.load();
    assert!(s.shows(too_old) && s.shows("faro: 1 PR fallando"));
    world.lock().unwrap().login = None;
    s.after(3100);
    s.load();
    assert!(s.shows("Entrar con GitHub"));
    assert!(
        std::fs::read_to_string(folder.join("atalaya.log")).unwrap().contains("the code expired")
    );
    s.press("escape");
    world.lock().unwrap().down = Some(Fault::Offline);

    // What was chosen is there the next time, even without a network.
    s.click("Cambiar tema");
    s.drag_out("Cambiar el alto del tablero", 40.);
    assert!(home.settings().split.is_some(), "a border released outside stays there");
    let prs_dx = s.left("Ordenar por Bugs") - s.center_x("Ordenar por PRs");
    s.drag_x("Ordenar por PRs", prs_dx);
    s.settle();
    assert!(s.left("Ordenar por Issues") < s.left("Ordenar por PRs"));
    let expected_order = vec![
        "project",
        "status",
        "issues",
        "prs",
        "bugs",
        "commits",
        "merged",
        "unreleased",
        "last_commit",
    ]
    .into_iter()
    .map(String::from)
    .collect::<Vec<_>>();
    assert_eq!(home.settings().column_order, Some(expected_order));
    drop(s);
    let mut s = open(&fake);
    s.load();
    assert!(s.shows("faro: 1 PR fallando"));
    assert!(s.left("Ordenar por Issues") < s.left("Ordenar por PRs"));
    assert!(s.left("Ordenar por PRs") < s.left("Ordenar por Bugs"));
    s.capture("30-next-time");

    // The PR being read is merged: the next one is still a key away.
    let news = |changed: i64, open: &[i64]| {
        let mut world = world.lock().unwrap();
        (world.down, world.changed, world.open) = (None, changed, open.to_vec());
    };
    news(60, &[7, 8]);
    refresh(&mut s);
    s.load();
    s.click("faro: 2 PRs");
    s.settle();
    s.press("enter");
    s.load();
    s.press("l");
    let (read, other) = if s.copied().ends_with("/7") { (7, 8) } else { (8, 7) };
    news(70, &[other]);
    refresh(&mut s);
    s.load();
    s.press("l");
    assert!(s.copied().ends_with(&format!("/{read}")), "it stays open");
    s.press("j");
    s.load();
    s.press("l");
    assert!(s.copied().ends_with(&format!("/{other}")));
    // It goes away under the list of commands, which keeps the keyboard.
    world.lock().unwrap().open.clear();
    for key in [keys::REFRESH, keys::COMMANDS] {
        s.press_at_once(key);
    }
    s.load();
    assert!(!s.shows("Copiar enlace") && s.shows("Copiar lista, Acción"));
    s.write("tema");
    s.settle();
    assert!(s.shows("Cambiar tema, Acción") && !s.shows("Copiar lista, Acción"));
    world.lock().unwrap().open.push(other);
    drop(s);

    // A closed PR kept before threads said whether they were resolved is read again.
    for number in [7, 8] {
        let file = folder.join(format!("accounts/ana/details/ana/faro/pr-{number}.json"));
        let mut kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        kept["as_of"] = json!(i64::MAX);
        kept["comments"] = json!([{"author": "ana", "at": start, "body": "Hilo", "path": "a.rs"}]);
        std::fs::write(&file, kept.to_string()).unwrap();
    }
    world.lock().unwrap().open.clear();
    let mut s = open(&fake);
    s.load();
    world.lock().unwrap().asked.clear();
    s.click("faro: Histórico");
    s.settle();
    s.press("enter");
    s.load();
    assert!(world.lock().unwrap().asked.iter().any(|q| q.contains("it:pullRequest")), "read again");
    drop(s);
    world.lock().unwrap().open.push(other);

    // Repos of an organization only, one of them gone: it is said once and both can be taken off.
    std::fs::remove_dir_all(&folder).unwrap();
    let picks =
        vec![Pick { owner: "taller".into(), repos: vec!["taller-api".into(), "perdido".into()] }];
    let ana = home.store("ana").unwrap();
    ana.save_own(&Own { picks, ..Own::default() }).unwrap();
    let mut s = open(&fake);
    s.load();
    refresh(&mut s);
    s.load();
    let log = std::fs::read_to_string(folder.join("atalaya.log")).unwrap();
    assert_eq!(log.matches("taller/perdido: not found").count(), 1);
    assert!(s.shows("perdido: Aún sin leer"), "what was never read is not said to be fine");
    s.after(2000);
    let still = s.drawn(None);
    s.after(700);
    assert!(still == s.drawn(None), "a repo GitHub does not have is not waited for");
    s.click("Elegir repos");
    s.load();
    s.write("taller");
    s.load();
    s.click("taller/perdido");
    s.settle();
    s.click("taller/taller-api");
    s.after(1000);
    s.load();
    assert!(!s.is_on("taller/taller-api") && !s.is_on("taller/perdido"));
    drop(s);

    // Nor among the repos of every owner.
    let picks = [("ana", "brisa"), ("taller", "perdido")];
    let picks = picks.map(|(owner, repo)| Pick { owner: owner.into(), repos: vec![repo.into()] });
    ana.save_own(&Own { picks: picks.into(), ..Own::default() }).unwrap();
    let mut s = open(&fake);
    s.load();
    refresh(&mut s);
    s.load();
    assert!(s.shows("Espacio: Todos") && s.shows("perdido: Aún sin leer"));
    s.after(2000);
    let still = s.drawn(None);
    s.after(700);
    assert!(still == s.drawn(None), "a lost repo is not waited for next to the others either");
    drop(s);

    // A repo taken off the board takes its text and its picture.
    let picks = vec![Pick { owner: "ana".into(), repos: vec!["faro".into(), "brisa".into()] }];
    ana.save_own(&Own { picks, ..Own::default() }).unwrap();
    let mut s = open(&fake);
    s.load();
    s.click("faro: 1 PRs");
    s.settle();
    s.press("enter");
    s.load();
    let kept = |part: &str| {
        let part = folder.join("accounts/ana").join(part);
        std::fs::read_dir(part).map_or(0, |inside| inside.count())
    };
    assert_eq!((kept("details/ana/faro"), kept("images")), (1, 1));
    s.press("escape");
    s.click("Elegir repos");
    s.load();
    s.click("ana/faro");
    s.press("escape");
    s.after(1000);
    s.load();
    assert_eq!((kept("details/ana/faro"), kept("images")), (0, 0));

    // Another account in `gh`: its own board, and the first one stays as it was.
    let before = (ana.own().picks, ana.saved().unwrap());
    world.lock().unwrap().me = "bea";
    for key in [keys::REFRESH, keys::COMMANDS, "b", "r", "i"] {
        s.press_at_once(key);
    }
    assert!(s.shows("brisa, Proyecto"));
    s.load();
    assert!(!s.shows("brisa, Proyecto"), "the commands were for the board of the other account");
    s.capture("33-another-account");
    assert!(s.is_on("bea/faro") && !s.shows("ana/brisa"), "it starts like the first time");
    s.press("escape");
    let bea = home.store("bea").unwrap();
    assert_eq!(
        (bea.own().picks[0].owner.as_str(), bea.saved().unwrap().me.as_str()),
        ("bea", "bea")
    );
    assert!(before == (ana.own().picks, ana.saved().unwrap()));
    drop(s);

    // Without a session, the last one used; back in the first, hers.
    ana.save(&before.1).unwrap();
    world.lock().unwrap().fault = Some(Fault::LoggedOut);
    let mut s = open(&fake);
    s.load();
    assert!(s.shows("faro: 1 PRs"));
    (world.lock().unwrap().fault, world.lock().unwrap().me) = (None, "ana");
    s.after(3100);
    s.load();
    assert!(!s.shows("faro: 1 PRs"));
    s.click("Elegir repos");
    s.load();
    assert!(s.is_on("ana/brisa") && !s.is_on("ana/faro"));

    // Changed while the list is open: it never mixes both.
    s.press("escape");
    world.lock().unwrap().me = "bea";
    s.click("Elegir repos");
    s.load();
    assert!(s.shows("faro: 1 PRs") && !s.shows("ana/brisa"));
    assert_eq!(ana.own().picks, before.0);

    // A refresh of the first that ends after the change says nothing about the second. Several
    // times, because which of both ends first changes.
    for _ in 0..8 {
        world.lock().unwrap().me = "ana";
        refresh(&mut s);
        s.load();
        assert!(!s.shows("faro: 1 PRs"), "back in the first, her board");
        world.lock().unwrap().me = "bea";
        world.lock().unwrap().pulses = vec![Ok("ana"), Err(Fault::Offline)];
        let chip = chip(&mut s);
        s.click_both(&chip, "Elegir repos");
        s.load();
        assert!(s.shows("faro: 1 PRs"));
        world.lock().unwrap().pulses.clear();
    }
    drop(s);

    // Changed with an organization of both on screen.
    for (store, own) in [(&ana, "ana"), (&bea, "bea")] {
        let pick = |owner: &str, repos: &[&str]| Pick {
            owner: owner.into(),
            repos: repos.iter().map(|r| r.to_string()).collect(),
        };
        let picks = vec![pick(own, &[]), pick("taller", &["faro"])];
        store
            .save_own(&Own { picks, last_visit: 5, last_seen: 9, repos_seen: 0, ..Own::default() })
            .unwrap();
    }
    let mut s = open(&fake);
    // Each one reads it once before the changes that count.
    for me in ["bea", "ana", "bea", "ana"] {
        world.lock().unwrap().me = me;
        refresh(&mut s);
        s.load();
        s.click("Espacio: Todos");
        s.settle();
        s.click("taller");
        s.settle();
        assert!(s.shows("faro: 1 PRs"));
    }
    world.lock().unwrap().me = "bea";
    world.lock().unwrap().pulses = vec![Ok("bea"), Err(Fault::Offline)];
    refresh(&mut s);
    s.load();
    assert!(s.shows("Espacio: Todos"), "another account opens in it too, even unread");
    world.lock().unwrap().pulses.clear();
    assert!([ana.own(), bea.own()].iter().all(|own| own.last_visit == 9 && own.last_seen > 9));
    drop(s);

    // Without an updater, a new version shows how to get it. It is looked for once a day.
    let (home, door) = (Home { folder: folder.clone() }, Arc::new(fake.clone()));
    let mut s = Screen::draw(1440., 900., move |window, cx| {
        let mut live = Dashboard::online(home, door, Lang::Es, window, cx);
        live.announce(
            Way { says: Lang::download_version, command: |version| format!("descarga {version}") },
            cx,
        );
        live
    });
    let first = "Atalaya 99.0.0: Copiar el comando que la descarga";
    let news = "Atalaya 99.1.0: Copiar el comando que la descarga";
    s.load();
    assert!(!s.shows(first));
    world.lock().unwrap().version = "v99.0.0";
    refresh(&mut s);
    s.load();
    assert!(s.shows(first), "without an answer it asks again");
    world.lock().unwrap().version = "v99.1.0";
    refresh(&mut s);
    s.load();
    assert!(!s.shows(news), "it was just looked for");
    s.after(24 * 60 * 60 * 1000);
    s.load();
    refresh(&mut s);
    s.load();
    s.capture("30-version");
    s.click(news);
    assert_eq!(s.copied(), "descarga 99.1.0");
    drop(s);

    // A repo whose read breaks halfway keeps what it got while it is read again.
    std::fs::remove_dir_all(&folder).unwrap();
    let picks = vec![Pick { owner: "ana".into(), repos: vec!["faro".into()] }];
    let ana = Home { folder: folder.clone() }.store("ana").unwrap();
    ana.save_own(&Own { picks, ..Own::default() }).unwrap();
    {
        let mut world = world.lock().unwrap();
        (world.me, world.down, world.half) = ("ana", None, true);
    }
    let mut s = open(&fake);
    s.load();
    let read = s.drawn(Some("faro: 1 PRs"));
    let chip = chip(&mut s);
    s.click_at_once(&chip);
    assert!(s.shows("faro: Cargando…"), "what is not read yet is said to be on its way");
    assert!(s.drawn(Some("faro: 1 PRs")) == read, "and what was read stays");
    s.load();

    // A repo just chosen is on its way, whatever another one answered.
    s.click("Elegir repos");
    s.load();
    s.click("ana/viejo");
    s.press("escape");
    assert!(s.shows("viejo: Cargando…"), "its zeros say nothing yet");
    s.after(1000);
    s.load();
    assert!(!s.shows("viejo: Cargando…"));
    drop(s);

    // With nothing chosen, the list of repos that opens by itself takes the place of the commands.
    ana.save_own(&Own::default()).unwrap();
    world.lock().unwrap().down = Some(Fault::Offline);
    let mut s = open(&fake);
    s.load();
    world.lock().unwrap().down = None;
    for key in [keys::REFRESH, keys::COMMANDS] {
        s.press_at_once(key);
    }
    assert!(s.shows("Copiar lista, Acción"));
    s.load();
    assert!(s.shows("ana/faro") && !s.shows("Copiar lista, Acción"));
    drop(s);

    // A same name or another owner comes and goes: what is selected and open stays.
    let pick = |owner: &str, repos: &[&str]| Pick {
        owner: owner.into(),
        repos: repos.iter().map(|r| r.to_string()).collect(),
    };
    let picks = vec![pick("ana", &["faro"]), pick("taller", &["faro", "taller-api"])];
    ana.save_own(&Own { picks, ..Own::default() }).unwrap();
    world.lock().unwrap().half = false;
    let mut s = open(&fake);
    s.load();
    s.click("ana/faro: 1 PRs");
    s.settle();
    s.press("enter");
    s.load();
    s.press(keys::REPOS);
    s.load();
    s.write("taller");
    s.settle();
    s.click("taller/faro");
    s.load();
    assert!(s.is_on("faro: 1 PRs"), "the same row under its shorter name");
    s.click("taller/faro");
    s.load();
    assert!(s.is_on("ana/faro: 1 PRs"), "and under its longer one");
    s.click("taller/faro");
    s.load();
    s.click("taller/taller-api");
    s.load();
    assert!(s.shows("Espacio: Personal") && s.is_on("faro: 1 PRs"), "it outlives the space of all");
    assert!(s.shows("Imagen 1"), "and so does what was open");
    drop(s);

    // A per-repo error must not hide a session or backoff fault in the same refresh.
    let fresh_faro = |world: &Arc<Mutex<World>>, search: Fault| {
        std::fs::remove_dir_all(&folder).unwrap();
        let picks = vec![Pick { owner: "ana".into(), repos: vec!["faro".into()] }];
        let ana = Home { folder: folder.clone() }.store("ana").unwrap();
        ana.save_own(&Own { picks, ..Own::default() }).unwrap();
        let mut w = world.lock().unwrap();
        w.me = "ana";
        w.down = None;
        w.half = true;
        w.search = Some(search);
        w.login = None;
        w.asked.clear();
    };
    fresh_faro(&world, Fault::LoggedOut);
    let mut s = open(&fake);
    s.load();
    s.capture("39-other-logged-out");
    assert!(s.shows("Conectar GitHub"));
    world.lock().unwrap().asked.clear();
    s.after(10 * 60 * 1000);
    s.load();
    assert!(world.lock().unwrap().asked.is_empty(), "must stop polling after LoggedOut");
    s.click("Conectar GitHub");
    s.load();
    assert!(s.shows("Entrar con GitHub"));
    drop(s);

    fresh_faro(&world, Fault::Limited);
    let mut s = open(&fake);
    s.load();
    s.capture("39-other-limited");
    world.lock().unwrap().asked.clear();
    s.after(6 * 60 * 1000);
    s.load();
    assert!(world.lock().unwrap().asked.is_empty(), "must wait 10 min after Limited");
    drop(s);

    std::fs::remove_dir_all(folder).unwrap();
}
