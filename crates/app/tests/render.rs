//! Drives the real window off screen: real clicks, real pixels, nothing shown.
//! Set `CAPTURES` to a folder to keep a PNG of each state.
mod screen;

use gpui_kit::{
    test::{TestQueryExt, TestWindowExt},
    *,
};
use screen::Screen;

fn main() {
    let mut s = Screen::open(1440., 900.);
    s.capture("1-start");
    assert!(s.top("almacen: histórico") < s.top("brujula: histórico"));
    assert!(s.is_on("Ordenar por Estado"));

    s.click("almacen: 20 Issues");
    s.after(60);
    s.capture("2-selection-midway");
    s.settle();
    assert!(s.is_on("almacen: 20 Issues"));
    s.capture("3-issues");
    s.click("almacen: 20 Issues");
    s.settle();
    assert!(!s.is_on("almacen: 20 Issues"), "a second click closes it");

    let before = s.top("cometa: histórico");
    s.click("Ordenar por Sin publicar");
    s.after(60);
    let middle = s.top("cometa: histórico");
    s.capture("4-sort-midway");
    s.settle();
    let after = s.top("cometa: histórico");
    assert!(after < middle && middle < before, "the row travels: {before} {middle} {after}");
    s.click("Ordenar por Estado");
    s.settle();

    assert!(s.shows("almacen: 1 Terminado"));
    s.click("Última semana");
    s.settle();
    assert!(s.shows("almacen: 7 Terminado"), "the period changes the number");
    s.click("Hoy");
    s.settle();

    // The PR in islote breaks: its row climbs above the ones without failures.
    let left = |s: &mut Screen| s.with(|w, _| w.find_by_label("almacen: 10 Bugs").bounds().left());
    let before = left(&mut s);
    s.simulate(3);
    s.settle();
    assert_eq!(left(&mut s), before, "a new CI state must not move the columns");
    s.capture("13-ci-running");
    let calm = s.top("islote: histórico");
    s.simulate(4);
    s.after(80);
    s.capture("5-event-midway");
    s.settle();
    assert!(s.top("islote: histórico") < calm, "a failure climbs");
    s.capture("6-event");
    s.simulate(6);
    s.settle();

    s.with(|window, cx| window.press("down", cx));
    s.settle();
    let first = "almacen: 2 PRs fallando, 1 alerta alta, 2 PRs se cruzan, 1 issue de hace +30 días";
    assert!(s.is_on(first), "arrows move the selection");
    s.capture("7-one-repo");
    s.with(|window, cx| window.press("escape", cx));
    s.click("Cambiar tema");
    s.settle();
    s.capture("8-other-theme");

    s.click("Espacio: Personal");
    s.settle();
    s.capture("9-spaces");
    s.click("taller");
    s.settle();
    assert!(s.shows("taller-api: histórico") && !s.shows("almacen: histórico"));
    s.capture("10-other-space");

    // Every number still fits at the smallest size the window allows.
    let mut small = Screen::open(1200., 620.);
    let right = small.with(|w, _| w.find_by_label("almacen: 12 Sin publicar").bounds().right());
    assert!(right <= px(1200. - 24.), "{right}");
    small.click("Histórico");
    small.settle();
    small.capture("11-smallest-window");
    println!("render: ok");
}
