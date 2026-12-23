//! Draws the icon files of every system from the SVGs in `assets`. The .icns needs a Mac.
//! `cargo run --example icons`
use anyhow::{Context as _, Result, ensure};
use image::{
    ExtendedColorType,
    codecs::ico::{IcoEncoder, IcoFrame},
};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Options, Tree},
};
use std::{fs, path::Path, process::Command};

fn draw(assets: &Path, name: &str, side: u32) -> Result<Pixmap> {
    let svg = fs::read(assets.join(name)).with_context(|| format!("no {name}"))?;
    let tree = Tree::from_data(&svg, &Options::default())?;
    let mut picture = Pixmap::new(side, side).context("no size")?;
    let scale = side as f32 / tree.size().width();
    resvg::render(&tree, Transform::from_scale(scale, scale), &mut picture.as_mut());
    Ok(picture)
}

fn main() -> Result<()> {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    draw(&assets, "icon.svg", 256)?.save_png(assets.join("icon-256.png"))?;

    let mut frames = vec![];
    for side in [16, 24, 32, 48, 64, 128, 256] {
        let name = if side > 32 { "icon.svg" } else { "icon-small.svg" };
        let picture = draw(&assets, name, side)?;
        let pixels: Vec<u8> = picture
            .pixels()
            .iter()
            .map(|p| p.demultiply())
            .flat_map(|p| [p.red(), p.green(), p.blue(), p.alpha()])
            .collect();
        frames.push(IcoFrame::as_png(&pixels, side, side, ExtendedColorType::Rgba8)?);
    }
    IcoEncoder::new(fs::File::create(assets.join("atalaya.ico"))?).encode_images(&frames)?;

    let set = std::env::temp_dir().join("atalaya.iconset");
    fs::create_dir_all(&set)?;
    for side in [16, 32, 128, 256, 512] {
        let save = |name: String, side| -> Result<()> {
            Ok(draw(&assets, "icon-macos.svg", side)?.save_png(set.join(name))?)
        };
        save(format!("icon_{side}x{side}.png"), side)?;
        save(format!("icon_{side}x{side}@2x.png"), side * 2)?;
    }
    let done = Command::new("iconutil")
        .args(["-c", "icns", "-o"])
        .args([assets.join("atalaya.icns"), set.clone()])
        .status()?;
    ensure!(done.success(), "iconutil failed");
    Ok(fs::remove_dir_all(set)?)
}
