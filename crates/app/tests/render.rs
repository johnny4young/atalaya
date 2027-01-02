//! Drives the real window off screen: real clicks, real pixels, nothing shown.
//! Set `CAPTURES` to a folder to keep a PNG of each state.
mod screen;

use atalaya::{Dashboard, Library, keys};
use atalaya_core::{Lang, Repo, Snapshot, StackRef};
use gpui_kit::{
    test::{TestQueryExt, TestWindowExt},
    *,
};
use screen::Screen;

/// Where every column fits: the letters of other systems are wider.
const WIDE: f32 = if cfg!(target_os = "macos") { 1440. } else { 1800. };

fn main() {
    let mut s = Screen::open(WIDE, 900.);
    s.capture("1-start");
    // Off screen, Windows has no fonts at all.
    let packed = s.with(|_, cx| cx.text_system().all_font_names().iter().any(|n| n == "Inter"));
    assert!(packed || cfg!(target_os = "windows"), "the board is drawn with the font it carries");
    assert!(s.top("almacen: Histórico") < s.top("brujula: Histórico"));
    assert!(s.is_on("Ordenar por Estado"));
    assert!(s.shows("taller-api: Histórico"), "it opens with the repos of every owner");

    s.point("#322 Document search, src/stock.rs, con #320");
    s.capture("50-overlap-tip");
    assert!(
        s.explains("src/stock.rs"),
        "hovering an overlapping PR lists its shared files in a tooltip"
    );

    s.point("almacen: 3 PRs");
    assert!(
        s.explains_with("3 PRs abiertos", "CI falló: #320, #321"),
        "PR tooltip exposes its body notes to accessibility"
    );
    s.capture("31-explained");
    s.point("almacen: 2 CI falló");
    s.capture("32-state-explained");
    s.point("almacen: 2 PRs fallando, 1 alerta alta, 2 PRs se cruzan, 1 issue de +30 días");
    assert!(
        s.explains_with("almacen", "2 PRs fallando: #320, #321"),
        "status tooltip exposes its body notes to accessibility"
    );
    s.capture("33-status-explained");
    s.point("huerto: Sin avisos");
    s.capture("34-no-warnings-explained");
    for (n, title) in
        ["Estado", "PRs", "Issues", "Sin publicar", "Último commit"].iter().enumerate()
    {
        s.point(&format!("Ordenar por {title}"));
        assert!(s.explains(title), "{title} explains itself");
        s.capture(&format!("{}-title-explained", 35 + n));
    }

    s.point("islote: 5 Issues");
    assert!(s.shows("5 issues abiertos"));
    s.simulate(2);
    s.settle();
    assert!(s.shows("4 issues abiertos"), "an explanation follows its cell");
    s.simulate(7);
    s.settle();

    s.click("Todos: brujula #63 Measure search: Conflicto con main");
    s.load();
    assert!(s.shows("Copiar enlace"), "also from the totals");
    s.press("escape");
    s.press("escape");
    s.settle();

    s.click("almacen: 2 CI falló");
    s.settle();
    assert!(s.is_on("almacen: 3 PRs"), "several PRs open their list");
    s.click("almacen: #322 Document search: CI cancelado");
    s.load();
    assert!(s.shows("Copiar enlace"), "a single one opens at once");
    s.press("escape");
    s.press("escape");
    s.settle();

    s.click("almacen: 20 Issues");
    s.after(60);
    s.capture("2-selection-midway");
    s.settle();
    assert!(s.is_on("almacen: 20 Issues"));
    s.capture("3-issues");
    s.click("almacen: 20 Issues");
    s.settle();
    assert!(!s.is_on("almacen: 20 Issues"), "a second click closes it");

    let before = s.top("cometa: Histórico");
    s.click("Ordenar por Sin publicar");
    s.after(60);
    let middle = s.top("cometa: Histórico");
    s.capture("4-sort-midway");
    s.settle();
    let after = s.top("cometa: Histórico");
    assert!(after < middle && middle < before, "the row travels: {before} {middle} {after}");
    s.click("Ordenar por Estado");
    s.settle();

    assert!(s.shows("almacen: 1 Mergeados"));
    s.click("Semana pasada");
    s.after(60);
    s.capture("41-period-midway");
    s.settle();
    s.capture("14-last-week");
    assert!(s.shows("almacen: 7 Mergeados"), "the period changes the number");
    s.click("Este mes");
    s.settle();
    s.click("Colaboraciones");
    s.settle();
    s.capture("15-shared");
    let tab = s.drawn(Some("Colaboraciones"));
    s.click("#77 Keep the last row when the page is short");
    s.load();
    s.press("l");
    assert_eq!(s.copied(), "https://github.com/vecina/telar/pull/77");
    s.press("escape");
    assert!(s.drawn(Some("Colaboraciones")) == tab, "a list that comes back has its box at rest");
    s.click("almacen: 10 Mergeados");
    s.settle();
    s.capture("16-merged");
    s.press("escape");
    s.click("Hoy");
    s.settle();

    let split = "Cambiar el alto del tablero";
    let start = s.top(split);
    s.drag(split, -160.);
    s.capture("17-shorter-board");
    let short = s.top(split);
    assert!((start - short - 160.).abs() < 1., "{start} {short}");
    s.drag(split, -900.);
    assert!(s.top(split) > 130., "the board keeps its first rows");
    s.drag(split, 900.);
    s.capture("18-taller-board");
    assert!(s.top(split) < 900. - 170., "the panel keeps its first lines");
    s.double_click(split);
    assert_eq!(s.top(split), start, "a double click gives the height back");

    // The PR in islote breaks: its row climbs above the ones without failures.
    let left = |s: &mut Screen| s.with(|w, _| w.find_by_label("almacen: 10 Bugs").bounds().left());
    let before = left(&mut s);
    s.simulate(3);
    s.settle();
    assert_eq!(left(&mut s), before, "a new CI state must not move the columns");
    s.capture("13-ci-running");
    let calm = s.top("islote: Histórico");
    s.simulate(4);
    s.after(80);
    s.capture("5-event-midway");
    s.settle();
    assert!(s.top("islote: Histórico") < calm, "a failure climbs");
    s.capture("6-event");
    s.simulate(6);
    s.settle();

    s.with(|window, cx| window.press("down", cx));
    s.settle();
    let first = "almacen: 2 PRs fallando, 1 alerta alta, 2 PRs se cruzan, 1 issue de +30 días";
    assert!(s.is_on(first), "arrows move the selection");
    s.capture("7-one-repo");
    s.with(|window, cx| window.press("escape", cx));
    s.point("Cambiar tema");
    s.capture("40-button-explained");
    // A list draws its rows after the rest of the window, and they cross over with it.
    let row = "PRs que se cruzan";
    let before = s.drawn(Some(row));
    s.click("Cambiar tema");
    if let (Some(before), Some(after)) = (before, s.drawn(Some(row))) {
        let close = before.iter().zip(&after).all(|(a, b)| a.abs_diff(*b) <= 8);
        assert!(close, "a row of the list starts from the colours it had");
    }
    s.after(60);
    s.capture("42-theme-midway");
    // A tooltip asked for during the change is built after it.
    s.point("Cambiar tema");
    let early = s.drawn(None);
    s.point("huerto: Sin avisos");
    s.point("Cambiar tema");
    assert!(s.drawn(None) == early, "it takes the colours of the theme it shows over");
    s.settle();
    s.capture("8-other-theme");

    s.click("Espacio: Todos");
    s.after(30);
    s.capture("43-menu-midway");
    s.settle();
    s.capture("9-spaces");
    s.click("Personal");
    s.settle();
    assert!(s.shows("almacen: Histórico") && !s.shows("taller-api: Histórico"));
    s.click("Espacio: Personal");
    s.settle();
    s.click("taller");
    s.settle();
    assert!(s.shows("taller-api: Histórico") && !s.shows("almacen: Histórico"));
    s.capture("10-other-space");

    reading();
    overlap_caps();
    truncated_alerts();
    no_spaces();
    keyboard();
    twins();
    stacked();
    reorder();
    if cfg!(target_os = "macos") {
        menu();
    }
    deep_markdown();

    // Every number still fits at the smallest size the window allows.
    let mut small = Screen::open(1200., 620.);
    let right = small.with(|w, _| w.find_by_label("almacen: 12 Sin publicar").bounds().right());
    assert!(right <= px(1200. - 24.), "{right}");
    small.click("Histórico");
    small.settle();
    small.capture("11-smallest-window");
    let visit = |day: &str, m: i32| format!("Periodo: Desde {day} {:02}:{:02}", m / 60, m % 60);
    let hour = ["hoy", "ayer"].into_iter().flat_map(|d| (0..24 * 60).map(move |m| visit(d, m)));
    let button = hour.into_iter().find(|label| small.shows(label)).expect("the period button");
    small.click(&button);
    small.settle();
    small.capture("19-period-menu");
    small.click(&button);
    small.settle();
    assert!(!small.shows("Mes anterior"), "the same button closes the list");
    small.click(&button);
    small.settle();
    small.click("Mes anterior");
    small.settle();
    assert!(small.shows("Periodo: Mes anterior") && !small.shows("Hoy"));
    // The arrows start at the period in use and go round.
    small.click("Periodo: Mes anterior");
    small.settle();
    for _ in 0..3 {
        small.press("down");
    }
    small.capture("47-period-reached");
    small.press("enter");
    small.settle();
    assert!(small.shows("Periodo: Hoy") && !small.shows("Mes anterior"));
    // With room for every period there is no menu left to take the keys.
    small.click("Periodo: Hoy");
    small.resize(WIDE, 900.);
    assert!(small.is_on("Hoy") && !small.shows("Periodo: Hoy"));
    small.press("f");
    assert!(small.shows("Reducir"), "the board answers the keyboard again");
    println!("render: ok");
}

/// Everything is within reach of the keyboard: a list of commands, shortcuts, arrows in a menu.
/// Two owners with a repo of the same name: a line of the lists still says which one it is of.
fn twins() {
    let line = |name: &str| {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/board.json");
        let mut board: Snapshot = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let pr = board.spaces[0].repos[0].open_prs().next().unwrap().clone();
        let label = format!("{} {}", pr.reference(), pr.title);
        for (space, owner) in board.spaces.iter_mut().zip(["johnny4young", "acme"]) {
            (space.owner, space.repos) = (owner.into(), vec![Repo::empty(name)]);
        }
        board.spaces[0].repos[0].items.push(pr);
        let mut s = Screen::draw(WIDE, 900., move |window, cx| {
            Dashboard::new(board, Library::beside(&path), Lang::Es, false, window, cx)
        });
        s.click("Todos: 1 PRs");
        s.settle();
        s.capture(&format!("44-twins-{name}"));
        s.drawn(Some(&label))
    };
    let (one, other) = (line("website"), line("gateway"));
    assert!(cfg!(target_os = "windows") || one != other, "a line says which repo it is of");
}

fn stacked() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/board.json");
    let mut board: Snapshot = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for item in &mut board.spaces[0].repos[0].items {
        let position = match item.id.as_str() {
            "320" => 1,
            "322" => 2,
            _ => continue,
        };
        item.stack = Some(StackRef { number: 1, position, size: 3, on_base: position == 1 });
    }
    let mut s = Screen::draw(WIDE, 900., move |window, cx| {
        Dashboard::new(board, Library::beside(&path), Lang::Es, false, window, cx)
    });
    s.click("almacen: 3 PRs");
    s.settle();
    let row = "#320 Simplify the summary, Stack 1 de 3";
    let badge = "Stack 1 de 3";
    assert!(s.shows(row), "stacked PR row includes its stack position");
    assert!(s.shows(badge), "stacked PR row shows its badge label");
    assert!(s.shows("Stack 2 de 3"));
    s.point(row);
    let bare = s.drawn(None);
    s.point(badge);
    if let Some(bare) = bare {
        assert_ne!(Some(bare), s.drawn(None), "hovering the badge renders its tooltip");
    }
    s.capture("48-stacked-tooltip");
    s.click(badge);
    s.load();
    assert!(s.shows("Copiar enlace"), "clicking the badge opens the PR reader");
}

fn keyboard() {
    let mut s = Screen::open(WIDE, 900.);
    s.press(keys::COMMANDS);
    s.after(30);
    s.capture("44-commands-midway");
    s.settle();
    s.capture("45-commands");
    assert!(s.shows("Cambiar tema, Acción") && s.shows("Hoy, Periodo"));
    s.write("accion");
    s.settle();
    assert!(s.shows("Cambiar tema, Acción"), "accents are not needed to find a word");
    assert!(!s.shows("Hoy, Periodo"));
    s.press("escape");
    s.settle();
    assert!(!s.shows("Cambiar tema, Acción"), "Escape closes the list");

    s.press(keys::COMMANDS);
    s.write("sem");
    s.press("down");
    s.settle();
    assert!(s.is_on("Semana pasada, Periodo") && !s.is_on("Esta semana, Periodo"));
    s.capture("46-command-reached");
    s.press("enter");
    s.settle();
    assert!(s.is_on("Semana pasada") && !s.shows("Semana pasada, Periodo"));

    s.press(keys::COMMANDS);
    s.write("ultima");
    s.press("enter");
    s.settle();
    assert!(!s.is_on("Semana pasada"), "the last visit is found by its name, not only its moment");

    s.press(keys::COMMANDS);
    s.write("taller");
    s.settle();
    s.click("taller, Espacio");
    s.settle();
    assert!(s.shows("taller-api: Histórico") && !s.shows("almacen: Histórico"));

    s.press(keys::COMMANDS);
    s.press(keys::PERIODS[1]);
    s.settle();
    assert!(s.is_on("Hoy"), "each period has its shortcut");
    assert!(!s.shows("Hoy, Periodo"), "a shortcut also closes the list of commands");
    s.point("Hoy");
    s.capture("48-shortcut-explained");

    s.click("Espacio: taller");
    s.settle();
    s.press("down");
    s.press("down");
    s.capture("49-space-reached");
    s.press("enter");
    s.settle();
    assert!(s.shows("almacen: Histórico"), "Enter takes the space the arrows reached");
    s.press(keys::COMMANDS);
    s.write("todos");
    s.settle();
    assert!(s.shows("Todos, Espacio"), "the space of every repo has a name in the list too");
    s.press("escape");
    s.settle();
    s.click("Espacio: Todos");
    s.settle();
    s.press("escape");
    s.settle();
    assert!(!s.shows("taller"), "Escape closes a menu");
}

/// The menu speaks the language of the app, names its shortcuts, and ⌘W closes the window.
fn menu() {
    let mut s = Screen::open(1440., 900.);
    let named = |menus: &[(&str, &[&str])]| {
        let own = |items: &[&str]| items.iter().map(|i| i.to_string()).collect::<Vec<_>>();
        menus.iter().map(|(title, items)| (title.to_string(), own(items))).collect::<Vec<_>>()
    };
    let app: &[&str] = &[
        "Ocultar Atalaya cmd-h",
        "Ocultar otros alt-cmd-h",
        "Mostrar todo",
        "Salir de Atalaya cmd-q",
    ];
    let edit: &[&str] = &[
        "Deshacer cmd-z",
        "Rehacer cmd-shift-z",
        "Cortar cmd-x",
        "Copiar cmd-c",
        "Pegar cmd-v",
        "Seleccionar todo cmd-a",
        "Copiar lista cmd-shift-c",
    ];
    let view: &[&str] = &[
        "Actualizar cmd-r",
        "Última visita cmd-1",
        "Hoy cmd-2",
        "24 h cmd-3",
        "Esta semana cmd-4",
        "Semana pasada cmd-5",
        "Este mes cmd-6",
        "Mes anterior cmd-7",
        "Ampliar cmd-e",
        "Cambiar tema cmd-shift-t",
        "Idioma: English cmd-shift-l",
    ];
    let go: &[&str] = &["Comandos… cmd-k", "Elegir repos… cmd-o"];
    let window: &[&str] = &["Minimizar cmd-m", "Zoom", "Cerrar cmd-w"];
    let spanish = [
        ("Atalaya", app),
        ("Edición", edit),
        ("Visualización", view),
        ("Ir", go),
        ("Ventana", window),
    ];
    assert_eq!(s.menus(), named(&spanish));
    // The shortcut of the menu, which also writes it again in the other language.
    s.press(keys::LANGUAGE);
    s.settle();
    let titles: Vec<_> = s.menus().into_iter().map(|(title, _)| title).collect();
    assert_eq!(titles, ["Atalaya", "Edit", "View", "Go", "Window"]);
    let (_, window) = s.menus().pop().unwrap();
    assert_eq!(window, ["Minimize cmd-m", "Zoom", "Close cmd-w"]);
    assert!(s.closes_with("cmd-w"));
}

/// Overlapping PRs with more than 4 and 10 shared files cap chips and tooltips cleanly.
fn overlap_caps() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/board.json");
    let mut board: Snapshot = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let files: Vec<String> = (1..=12).map(|n| format!("f{n:02}.rs")).collect();
    let mut small = board.spaces[0].repos[0].open_prs().next().unwrap().clone();
    small.id = "901".into();
    small.title = "Small overlap".into();
    small.ci = Some(atalaya_core::Ci::Success);
    small.size = 10;
    small.files = files.clone();
    let mut big = small.clone();
    big.id = "902".into();
    big.title = "Big overlap".into();
    big.size = 80;
    board.spaces.truncate(1);
    board.spaces[0].repos = vec![Repo { items: vec![small, big], ..Repo::empty("caprepo") }];
    let mut s = Screen::draw(WIDE, 900., move |window, cx| {
        Dashboard::new(board, Library::beside(&path), Lang::Es, false, window, cx)
    });
    let expected_tip =
        "f01.rs, f02.rs, f03.rs, f04.rs, f05.rs, f06.rs, f07.rs, f08.rs, f09.rs, f10.rs, y 2 más";
    let first_row = format!("#901 Small overlap, {}, con #902", files.join(", "));
    s.point(&first_row);
    assert!(s.explains(expected_tip), "status tooltip caps at 10 files with tail");

    s.click(&first_row);
    s.load();
    let clash_row = format!("#902 Big overlap, 12 archivos, mergear después, {}", files.join(", "));
    assert!(s.shows(&clash_row), "reader clash card reports count, order, and shared files");
    assert!(s.shows("y 8 más"), "reader clash card caps chips at 4 with tail");
    s.point(&clash_row);
    assert!(s.explains(expected_tip), "reader clash tooltip caps at 10 files with tail");
}

/// Truncated Dependabot alerts stay visible in the status row, tooltip, and folded Security panel.
fn truncated_alerts() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/board.json");
    let mut board: Snapshot = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut alerts: Vec<_> = (1..=199)
        .map(|n| atalaya_core::Alert {
            number: Some(n),
            package: format!("pkg-{n}"),
            severity: atalaya_core::Severity::Low,
            fixed_in: Some("2.0.0".into()),
            title: format!("Advisory {n}"),
        })
        .collect();
    alerts.push(atalaya_core::Alert {
        number: Some(200),
        package: "openssl".into(),
        severity: atalaya_core::Severity::High,
        fixed_in: Some("3.0.14".into()),
        title: "Buffer issue".into(),
    });
    board.spaces.truncate(1);
    board.spaces[0].repos = vec![Repo {
        alerts,
        alerts_total: Some(240),
        alerts_hidden: false,
        unread: false,
        ..Repo::empty("alertrepo")
    }];
    let mut s = Screen::draw(WIDE, 900., move |window, cx| {
        Dashboard::new(board, Library::beside(&path), Lang::En, false, window, cx)
    });
    let row = "alertrepo: 1 high alert (200 of 240)";
    assert!(s.shows(row), "status cell shows partial alert count");
    s.point(row);
    s.capture("51-truncated-alerts-tip");
    assert!(s.explains("alertrepo"), "status tooltip opens for alertrepo");

    s.click(row);
    s.settle();
    s.capture("52-truncated-alerts-panel");
    assert!(
        s.shows("Showing 200 of 240 open alerts"),
        "folded security section still shows truncation note"
    );
}

/// A board from a file may bring no space at all.
fn no_spaces() {
    let board = Snapshot { now: 0, last_visit: 0, spaces: vec![] };
    Screen::draw(WIDE, 900., move |window, cx| {
        Dashboard::new(board, Library::beside("board.json".as_ref()), Lang::Es, false, window, cx)
    });
}

/// Opens items in place, looks at their pictures and copies them.
fn reading() {
    let mut s = Screen::open(WIDE, 900.);
    s.click("almacen: 3 PRs");
    s.settle();
    let pr = "#320 Simplify the summary";
    s.click(pr);
    s.after(60);
    s.capture("20-reading-midway");
    s.load();
    s.capture("21-reading");
    assert!(s.shows("How it was measured") && s.shows("src/stock.rs"));
    assert!(
        s.shows("#322 Document search, mergear antes, src/stock.rs"),
        "reader clash card names the shared file"
    );
    assert!(s.shows("almacen: Histórico"), "the board stays in view");

    // The link to #210 opens it here: where it falls in its line depends on the letters.
    let mut x = 60.;
    while s.shows("How it was measured") {
        x += 12.;
        assert!(x < 900., "no link in the line");
        s.click_at(x, 670.);
        s.settle();
    }
    s.load();
    s.capture("30-link");
    s.press("l");
    s.press("l");
    assert_eq!(s.copied(), "https://github.com/ejemplo/almacen/issues/210");
    s.press("escape");
    s.load();
    assert!(s.shows("How it was measured"), "goes back to the PR that had the link");

    s.click("Copiar enlace");
    assert_eq!(s.copied(), "https://github.com/ejemplo/almacen/pull/320");
    s.click("Copiar contenido");
    let text = s.copied();
    assert!(text.starts_with("# Simplify the summary\n") && text.contains("| Search | 420 ms |"));
    assert!(text.contains("**revisora**") && s.shows("Contenido copiado"));
    s.after(2000);
    assert!(!s.shows("Contenido copiado"), "the notice leaves by itself");

    s.click("Ampliar");
    s.settle();
    s.capture("22-expanded");
    s.click("src/stock.rs");
    s.settle();
    s.capture("23-diff");
    s.press("space");
    s.settle();
    s.capture("29-further");
    s.press("home");
    s.click("Reducir");
    s.settle();

    s.click("Imagen 1");
    s.load();
    s.capture("24-picture");
    let copied = s.copied();
    for key in [keys::COPY_LIST, keys::EXPAND, keys::PERIODS[4]] {
        s.press(key);
    }
    s.settle();
    assert!(s.copied() == copied && s.shows("Ampliar") && !s.is_on("Semana pasada"));
    let fit = "Ajustar: ";
    let scale =
        |s: &mut Screen| (1..=400).find(|n| s.shows(&format!("{fit}{n} %"))).expect("a scale");
    let whole = scale(&mut s);
    s.press("+");
    s.settle();
    assert!(scale(&mut s) > whole);
    s.capture("25-zoomed");
    s.press("0");
    s.settle();
    assert_eq!(scale(&mut s), whole);
    s.press("right");
    s.load();
    s.press("escape");
    assert!(!s.shows(&format!("{fit}{whole} %")) && s.shows("Copiar enlace"), "back to the text");

    s.press("j");
    s.load();
    s.capture("26-audit");
    assert!(s.shows("brujula #50: Bump yaml-lite to 2.1.4"), "says who already fixed it");
    s.press("k");
    s.load();
    assert!(s.shows("How it was measured"));
    s.point("Copiar enlace");
    s.press("escape");
    s.settle();
    assert!(s.shows(pr) && !s.shows("Copiar enlace"), "back to the list");

    s.click("Idioma: Español");
    s.settle();
    assert!(s.shows("Language: English") && s.shows("almacen: History"));
    s.press("enter");
    s.load();
    s.click("Change theme");
    s.settle();
    s.capture("27-english-dark");
    s.press("escape");
    s.press("escape");
    s.click("This week");
    s.settle();
    s.capture("28-this-week");
    s.click("Copy list");
    assert!(s.copied().contains("## This week"), "{}", s.copied());
}

/// Deeply nested Markdown renders as plain text instead of overflowing the stack.
fn deep_markdown() {
    struct TempBoard(std::path::PathBuf);
    impl Drop for TempBoard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let root = std::env::temp_dir().join(format!("atalaya-deep-md-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _guard = TempBoard(root.clone());
    let details = root.join("details/ejemplo/almacen");
    std::fs::create_dir_all(&details).unwrap();

    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/board.json");
    let board_path = root.join("board.json");
    std::fs::copy(&source, &board_path).unwrap();
    let board: Snapshot = serde_json::from_slice(&std::fs::read(&board_path).unwrap()).unwrap();

    let sentinel =
        |tag: &str| format!("\n\n<details>\n<summary>after-deep-{tag}</summary>\n\nx\n</details>");
    let body = format!(
        "> shallow-quote\n\n*shallow-em*\n\n{}deep-quote{}",
        "> ".repeat(1900),
        sentinel("quote")
    );
    let comment = |text: String, tag: &str| {
        serde_json::json!({
            "author": "revisora",
            "at": 1797975978,
            "body": format!("{text}{}", sentinel(tag)),
        })
    };
    let comments = vec![
        comment(format!("{}deep-list", "- ".repeat(1900)), "list"),
        comment(format!("{}deep-em{}", "*a ".repeat(550), " a*".repeat(550)), "em"),
        comment(format!("a {}deep-html{}", "<b>".repeat(550), "</b>".repeat(550)), "html"),
        comment(format!("a {}deep-q{}", "<q>".repeat(550), "</q>".repeat(550)), "q"),
        comment(format!("{}deep-bg", "> ".repeat(2200)), "bg"),
        comment(format!("{}ok-quote", "> ".repeat(30)), "ok-quote"),
        comment(format!("{}ok-em{}", "*a ".repeat(30), " a*".repeat(30)), "ok-em"),
    ];
    let detail = serde_json::json!({
        "author": "ejemplo",
        "body": body,
        "comments": comments,
    });
    std::fs::write(details.join("pr-320.json"), serde_json::to_vec(&detail).unwrap()).unwrap();

    let library = Library::beside(&board_path);
    let mut s = Screen::draw(WIDE, 900., move |window, cx| {
        Dashboard::new(board, library, Lang::Es, false, window, cx)
    });
    s.click("almacen: 3 PRs");
    s.settle();
    s.click("#320 Simplify the summary");
    s.load();
    s.capture("48-deep-markdown");

    for tag in ["quote", "list", "em", "html", "q", "bg", "ok-quote", "ok-em"] {
        assert!(s.shows(&format!("after-deep-{tag}")), "missing sentinel after-deep-{tag}");
    }

    if !cfg!(target_os = "windows") {
        let (all, copy) =
            if cfg!(target_os = "macos") { ("cmd-a", "cmd-c") } else { ("ctrl-a", "ctrl-c") };
        s.click_at(100., 670.);
        s.press(all);
        s.press(copy);
        let copied = s.copied();
        assert!(copied.contains("shallow-quote"), "missing shallow quote: {copied:.200}");
        assert!(copied.contains("shallow-em"), "missing shallow emphasis: {copied:.200}");
        assert!(!copied.contains("> shallow-quote"), "shallow quote left raw: {copied:.200}");
        assert!(!copied.contains("*shallow-em*"), "shallow emphasis left raw: {copied:.200}");
        assert!(
            copied.contains("> > > ") && copied.contains("deep-quote"),
            "deep quote should fall back to plain text: {copied:.200}"
        );
    }
}

/// Drags column headers horizontally, checks preview, cancel, pinned Project, and navigation.
fn reorder() {
    let mut s = Screen::open(WIDE, 900.);
    s.click("almacen: 3 PRs");
    s.settle();

    let prs = "Ordenar por PRs";
    let issues = "Ordenar por Issues";
    let bugs = "Ordenar por Bugs";
    let commits = "Ordenar por Commits";
    let project = "Ordenar por Proyecto";
    let status = "Ordenar por Estado";
    let last_commit = "Ordenar por Último commit";
    assert!(s.left(prs) < s.left(issues) && s.left(issues) < s.left(bugs));

    // Drag PRs past Issues and capture live preview + header highlight.
    let dx = s.left(bugs) - s.center_x(prs);
    let ptr = s.drag_hold_x(prs, dx);
    s.settle();
    s.capture("50-column-dragging");
    s.press("left");
    s.settle();
    assert!(s.is_on("almacen: 20 Issues"), "the arrows follow the order on screen");
    // Released right after a key, without moving the pointer.
    s.press("right");
    s.settle();
    s.release_at(ptr);
    s.settle();
    assert!(s.left(issues) < s.left(prs) && s.left(prs) < s.left(bugs));
    assert!(s.left("almacen: 2 CI falló") > s.left(prs), "PR CI chips move with PRs");
    s.capture("51-prs-reordered");

    // Arrow keys follow the reordered columns.
    s.press("left");
    s.settle();
    assert!(s.is_on("almacen: 20 Issues"));
    s.press("right");
    s.settle();
    assert!(s.is_on("almacen: 3 PRs"));
    s.press("right");
    s.settle();
    assert!(s.is_on("almacen: 10 Bugs"));

    // A small tremor below the 4 px threshold keeps click-to-sort working.
    s.drag_x(bugs, 2.);
    s.settle();
    assert!(s.is_on(bugs));
    assert!(s.left(prs) < s.left(bugs));

    // Releasing outside the window cancels the reorder.
    let out_dx = s.left(commits) - s.center_x(bugs);
    s.drag_out_x(bugs, out_dx);
    s.settle();
    assert!(s.left(bugs) < s.left(commits));

    // Escape cancels a drag even while an item is open in the reading panel,
    // and releasing over the original header must not change the sort.
    s.click("almacen: 3 PRs");
    s.settle();
    s.click("#320 Simplify the summary");
    s.load();
    assert!(s.shows("Copiar enlace"));
    let orig_commits = s.with(|w, _| w.find_by_label(commits).bounds().center());
    let esc_dx = s.left(issues) - s.center_x(commits);
    s.drag_hold_x(commits, esc_dx);
    s.press("escape");
    s.hold_at(orig_commits);
    s.release_at(orig_commits);
    s.settle();
    assert!(s.shows("Copiar enlace"), "Escape cancels the drag, not the reading panel");
    assert!(s.left(bugs) < s.left(commits), "Escape restores the column order");
    assert!(s.is_on(bugs) && !s.is_on(commits), "mouse-up after Escape does not sort");
    s.press("escape");
    s.press("escape");
    s.settle();

    // Project stays pinned at the front.
    let proj_dx = s.left(bugs) - s.center_x(project);
    s.drag_x(project, proj_dx);
    s.settle();
    assert!(s.left(project) < s.left(status));
    let left_dx = s.left(project) - s.center_x(issues) - 20.;
    s.drag_x(issues, left_dx);
    s.settle();
    assert!(s.left(project) < s.left(issues));

    // Moving Last commit into the interior switches its header, subtitle, and values to left.
    let mut interior = Screen::open(WIDE, 900.);
    let last_dx = interior.left(bugs) - interior.center_x(last_commit);
    interior.drag_x(last_commit, last_dx);
    interior.settle();
    assert!(interior.left(issues) < interior.left(last_commit));
    assert!(interior.left(last_commit) < interior.left(bugs));
    interior.capture("52-last-commit-interior");

    // Expanding, opening commands, losing focus, or clicking the drag overlay
    // clears an active drag without reordering columns.
    let mut cancel = Screen::open(WIDE, 900.);
    let cancel_dx = cancel.left(bugs) - cancel.center_x(prs);

    let ptr = cancel.drag_hold_x(prs, cancel_dx);
    cancel.press("f");
    cancel.release_at(ptr);
    cancel.settle();
    cancel.press("f");
    cancel.settle();
    assert!(cancel.left(prs) < cancel.left(issues), "expand cancels an active drag");

    let ptr = cancel.drag_hold_x(prs, cancel_dx);
    cancel.press(keys::COMMANDS);
    cancel.settle();
    assert!(cancel.shows("Cambiar tema, Acción"));
    cancel.release_at(ptr);
    cancel.press("escape");
    cancel.settle();
    assert!(cancel.left(prs) < cancel.left(issues), "commands cancels an active drag");

    cancel.front(true);
    let ptr = cancel.drag_hold_x(prs, cancel_dx);
    cancel.front(false);
    cancel.front(true);
    cancel.release_at(ptr);
    cancel.settle();
    assert!(cancel.left(prs) < cancel.left(issues), "window deactivation cancels an active drag");

    // The button is still down after those, so releasing over the same title sorts nothing.
    let title = cancel.with(|w, _| w.find_by_label(prs).bounds().center());
    cancel.drag_hold_x(prs, cancel_dx);
    cancel.front(false);
    cancel.front(true);
    cancel.hold_at(title);
    cancel.release_at(title);
    cancel.settle();
    assert!(!cancel.is_on(prs), "a drag cancelled by another window does not sort");
    cancel.drag_hold_x(prs, cancel_dx);
    cancel.press(keys::COMMANDS);
    cancel.press("escape");
    cancel.settle();
    assert!(!cancel.shows("Cambiar tema, Acción"), "Escape closes the commands");
    cancel.hold_at(title);
    cancel.release_at(title);
    cancel.settle();
    assert!(!cancel.is_on(prs), "a drag cancelled by the commands does not sort");

    let ptr = cancel.drag_hold_x(prs, cancel_dx);
    cancel.with(|window, cx| {
        let down = MouseDownEvent {
            position: ptr,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        };
        window.dispatch_event(down.to_platform_input(), cx);
    });
    cancel.release_at(ptr);
    cancel.settle();
    assert!(cancel.left(prs) < cancel.left(issues), "mouse-down on overlay cancels an active drag");
}
