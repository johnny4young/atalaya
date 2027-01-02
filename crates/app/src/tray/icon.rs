//! Tray icon rasterizer: 32x32 RGBA/PNG/ARGB32 status icons plus macOS template glyph.
use super::TrayFreshness;
use atalaya_core::Level;
use image::{ColorType, ImageEncoder, RgbaImage, codecs::png::PngEncoder, imageops::FilterType};
use std::sync::OnceLock;

pub const TRAY_ICON_SIZE: u32 = 32;

const BASE_PNG: &[u8] = include_bytes!("../../../../assets/icon-256.png");
const MACOS_TEMPLATE_PNG: &[u8] = include_bytes!("../../../../assets/tray-template.png");

fn base_icon() -> &'static RgbaImage {
    static BASE: OnceLock<RgbaImage> = OnceLock::new();
    BASE.get_or_init(|| {
        let decoded = image::load_from_memory_with_format(BASE_PNG, image::ImageFormat::Png)
            .expect("bundled icon-256.png is valid PNG");
        decoded.resize_exact(TRAY_ICON_SIZE, TRAY_ICON_SIZE, FilterType::Lanczos3).to_rgba8()
    })
}

/// 36x36 transparent monochrome watchtower silhouette for macOS menu bar template rendering.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn macos_template_png() -> &'static [u8] {
    MACOS_TEMPLATE_PNG
}

fn dot_color(level: Level, freshness: &TrayFreshness) -> Option<[u8; 3]> {
    match freshness {
        TrayFreshness::Unknown => Some([142, 142, 147]),
        TrayFreshness::Stale { .. } => match level {
            Level::Bad => Some([229, 57, 53]),
            Level::Attention => Some([242, 153, 0]),
            Level::Good => Some([142, 142, 147]),
        },
        TrayFreshness::Fresh => match level {
            Level::Bad => Some([229, 57, 53]),
            Level::Attention => Some([242, 153, 0]),
            Level::Good => None,
        },
    }
}

fn blend_pixel(dst: &mut [u8; 4], src: [u8; 3], alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let da = f32::from(dst[3]) / 255.0;
    let out_a = a + da * (1.0 - a);
    if out_a <= 0.0 {
        return;
    }
    for c in 0..3 {
        let sc = f32::from(src[c]) / 255.0;
        let dc = f32::from(dst[c]) / 255.0;
        let out_c = (sc * a + dc * da * (1.0 - a)) / out_a;
        dst[c] = (out_c * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn draw_dot(img: &mut RgbaImage, cx: f32, cy: f32, radius: f32, ring: f32, color: [u8; 3]) {
    let x0 = (cx - ring - 1.5).floor().max(0.0) as u32;
    let y0 = (cy - ring - 1.5).floor().max(0.0) as u32;
    let x1 = (cx + ring + 1.5).ceil().min(img.width() as f32) as u32;
    let y1 = (cy + ring + 1.5).ceil().min(img.height() as f32) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let d = ((x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy)).max(0.0);
            let ring_cov = (ring + 0.5 - d).clamp(0.0, 1.0);
            if ring_cov > 0.0 {
                let px = &mut img.get_pixel_mut(x, y).0;
                blend_pixel(px, [255, 255, 255], ring_cov * 0.92);
            }
            let dot_cov = (radius + 0.5 - d).clamp(0.0, 1.0);
            if dot_cov > 0.0 {
                let px = &mut img.get_pixel_mut(x, y).0;
                blend_pixel(px, color, dot_cov);
            }
        }
    }
}

/// 32x32 RGBA bytes with status dot (and stale marker when stale with warnings).
pub fn rgba_icon(level: Level, freshness: &TrayFreshness) -> Vec<u8> {
    let mut img = base_icon().clone();
    if let Some(color) = dot_color(level, freshness) {
        draw_dot(&mut img, 25.0, 25.0, 4.8, 6.2, color);
    }
    if matches!(freshness, TrayFreshness::Stale { .. }) && level != Level::Good {
        // Subtle muted corner marker so Stale + Bad/Attention stays visibly distinct while keeping the warning dot.
        draw_dot(&mut img, 26.5, 6.5, 2.8, 4.0, [142, 142, 147]);
    }
    img.into_raw()
}

/// PNG-encoded 32x32 icon for Windows `CreateIconFromResourceEx`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn png_icon(level: Level, freshness: &TrayFreshness) -> Vec<u8> {
    let rgba = rgba_icon(level, freshness);
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&rgba, TRAY_ICON_SIZE, TRAY_ICON_SIZE, ColorType::Rgba8.into())
        .expect("encoding 32x32 tray PNG never fails");
    out
}

/// ARGB32 (network byte order `[a, r, g, b]`) 32x32 icon for Linux `ksni::Icon`.
#[cfg_attr(not(any(all(unix, not(target_os = "macos")), test)), allow(dead_code))]
pub fn argb32_icon(level: Level, freshness: &TrayFreshness) -> Vec<u8> {
    let mut bytes = rgba_icon(level, freshness);
    for px in bytes.as_chunks_mut::<4>().0 {
        px.rotate_right(1);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * TRAY_ICON_SIZE + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    #[test]
    fn tray_icons_have_expected_dimensions_and_distinct_status_pixels() {
        let expected_len = (TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4) as usize;
        let fresh = TrayFreshness::Fresh;
        let stale = TrayFreshness::Stale { at: 100, fault: Some("No connection".into()) };
        let unknown = TrayFreshness::Unknown;

        let good = rgba_icon(Level::Good, &fresh);
        let attention = rgba_icon(Level::Attention, &fresh);
        let bad = rgba_icon(Level::Bad, &fresh);
        let stale_bad = rgba_icon(Level::Bad, &stale);
        let stale_good = rgba_icon(Level::Good, &stale);
        let unk = rgba_icon(Level::Good, &unknown);

        for buf in [&good, &attention, &bad, &stale_bad, &stale_good, &unk] {
            assert_eq!(buf.len(), expected_len);
            assert!(buf.iter().any(|&b| b != 0));
        }

        assert_ne!(good, attention);
        assert_ne!(attention, bad);
        assert_ne!(good, unk);
        assert_ne!(bad, stale_bad, "stale + bad adds stale marker distinct from fresh + bad");

        // Center of bottom-right dot at (25, 25) preserves red for Stale + Bad.
        let bad_dot = pixel(&bad, 25, 25);
        let stale_bad_dot = pixel(&stale_bad, 25, 25);
        assert!(bad_dot[0] > 200 && bad_dot[1] < 80, "bad dot is red: {bad_dot:?}");
        assert!(
            stale_bad_dot[0] > 200 && stale_bad_dot[1] < 80,
            "stale + bad preserves red dot: {stale_bad_dot:?}"
        );

        let att_dot = pixel(&attention, 25, 25);
        assert!(att_dot[0] > 200 && att_dot[1] > 120 && att_dot[2] < 40, "amber dot: {att_dot:?}");

        let unk_dot = pixel(&unk, 25, 25);
        assert!((unk_dot[0] as i16 - unk_dot[2] as i16).abs() < 15, "grey dot: {unk_dot:?}");

        let png = png_icon(Level::Bad, &fresh);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory(&png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (TRAY_ICON_SIZE, TRAY_ICON_SIZE));

        let argb = argb32_icon(Level::Bad, &fresh);
        assert_eq!(argb.len(), expected_len);
        // Verify RGBA -> ARGB conversion at (25, 25).
        let i = ((25 * TRAY_ICON_SIZE + 25) * 4) as usize;
        assert_eq!(
            [argb[i], argb[i + 1], argb[i + 2], argb[i + 3]],
            [bad_dot[3], bad_dot[0], bad_dot[1], bad_dot[2]]
        );
    }

    #[test]
    fn macos_template_png_is_36x36_with_transparent_corners() {
        let img =
            image::load_from_memory_with_format(macos_template_png(), image::ImageFormat::Png)
                .expect("valid template PNG")
                .to_rgba8();
        assert_eq!((img.width(), img.height()), (36, 36));
        for (x, y) in [(0, 0), (35, 0), (0, 35), (35, 35)] {
            assert_eq!(img.get_pixel(x, y).0[3], 0, "corner ({x},{y}) must be transparent");
        }
        assert!(img.pixels().any(|p| p.0[3] > 200), "template glyph must contain opaque pixels");
    }
}
