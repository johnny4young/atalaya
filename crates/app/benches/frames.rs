//! How long the app takes to build one frame, in milliseconds. The budget at 120 Hz is 8.3.
#[path = "../tests/screen/mod.rs"]
mod screen;

use gpui_kit::{test::TestWindowExt, *};
use screen::Screen;
use std::time::{Duration, Instant};

fn report(name: &str, mut times: Vec<f64>) {
    assert!(!times.is_empty());
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
    println!(
        "{name:<28} median {:.2}  p99 {:.2}  worst {:.2}  ({} frames)",
        at(0.5),
        at(0.99),
        at(1.),
        times.len()
    );
}

fn frame(s: &mut Screen) -> f64 {
    s.cx.advance_clock(Duration::from_micros(8333));
    let start = Instant::now();
    s.with(|window, cx| window.render_frame(cx));
    start.elapsed().as_secs_f64() * 1000.
}

fn main() {
    let mut s = Screen::open(1360., 900.);
    report("idle", (0..500).map(|_| frame(&mut s)).collect());

    let mut times = vec![];
    for column in ["Issues", "Estado", "Sin publicar", "Estado"].repeat(5) {
        s.click(&format!("Ordenar por {column}"));
        times.extend((0..27).map(|_| frame(&mut s)));
    }
    report("rows moving", times);

    let mut times = vec![];
    for step in (0..8).cycle().take(40) {
        s.simulate(step);
        times.extend((0..27).map(|_| frame(&mut s)));
    }
    report("events", times);

    s.click("Histórico");
    s.settle();
    let mut times = vec![];
    for _ in 0..600 {
        let wheel = ScrollEvent {
            position: point(px(600.), px(750.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-90.))),
            ..Default::default()
        };
        s.with(|window, cx| window.dispatch_event(wheel.to_platform_input(), cx));
        times.push(frame(&mut s));
    }
    report("history scroll", times);
    s.capture("12-scroll");

    s.click("almacen: 3 PRs");
    s.settle();
    s.click("#320 Simplify the summary");
    s.load();
    let mut times = vec![];
    for n in 0..600 {
        let wheel = ScrollEvent {
            position: point(px(400.), px(750.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(if n % 60 < 30 { -60. } else { 60. }))),
            ..Default::default()
        };
        s.with(|window, cx| window.dispatch_event(wheel.to_platform_input(), cx));
        times.push(frame(&mut s));
    }
    report("reading scroll", times);
}
