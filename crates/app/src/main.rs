use anyhow::{Context as _, Result};
use atalaya::{Assets, Dashboard, Library};
use atalaya_core::Lang;
use gpui_kit::{component::TitleBar, *};

/// Data packed inside the macOS app, so it also opens with a double click.
fn bundled() -> Option<String> {
    let data = std::env::current_exe().ok()?.parent()?.join("../Resources/board.json");
    data.exists().then(|| data.to_string_lossy().into_owned())
}

fn main() -> Result<()> {
    let mut path = None;
    let mut demo = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--demo" => demo = true,
            _ => path = Some(arg),
        }
    }
    let path = path.or_else(bundled).context("usage: atalaya [--demo] board.json")?;
    let library = Library::beside(std::path::Path::new(&path));
    let bytes = std::fs::read(&path).with_context(|| format!("cannot read {path}"))?;
    let lang = Lang::preferred(sys_locale::get_locales());
    let snapshot =
        serde_json::from_slice(&bytes).with_context(|| format!("{path} is not a valid board"))?;

    gpui_kit::application().with_assets(Assets).run(move |cx| {
        gpui_kit::init(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1440.), px(900.)),
                cx,
            ))),
            window_min_size: Some(size(px(1200.), px(620.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Atalaya".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(20.), px(21.))),
            }),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| Dashboard::new(snapshot, library, lang, demo, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
}
