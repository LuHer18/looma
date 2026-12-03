//! Pin window: a borderless, always-on-top window showing one image at 1:1
//! physical pixels (scaled down to fit when it is nearly as big as the screen). Drag anywhere to move it; Esc or double-click closes it.

use std::io::{Cursor, Read};
use std::path::PathBuf;

use eframe::egui;
use image::RgbaImage;

/// Where `looma pin` reads its PNG from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    File(PathBuf),
    Stdin,
}

/// Read and decode the PNG named by `source`.
pub fn load(source: &Source) -> Result<RgbaImage, String> {
    let bytes = match source {
        Source::File(path) => {
            std::fs::read(path).map_err(|e| format!("reading {}: {e}", path.display()))?
        }
        Source::Stdin => {
            let mut buf = Vec::new();
            std::io::stdin()
                .lock()
                .read_to_end(&mut buf)
                .map_err(|e| format!("reading stdin: {e}"))?;
            buf
        }
    };
    decode_png(&bytes)
}

pub fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map(|img| img.into_rgba8())
        .map_err(|e| format!("decoding PNG: {e}"))
}

pub fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("encoding PNG: {e}"))?;
    Ok(out.into_inner())
}

/// Largest share of the monitor a pin window may cover. A window as big as
/// the screen gets clamped by the OS and egui then repaints it nonstop.
const MAX_SCREEN_SHARE: f32 = 0.9;

/// Window inner size in points that shows `px` image pixels 1:1 at
/// `pixels_per_point`, scaled down (keeping the aspect ratio) to fit in
/// `MAX_SCREEN_SHARE` of `monitor` (points) when that is known.
pub fn inner_size(px: [u32; 2], pixels_per_point: f32, monitor: Option<egui::Vec2>) -> egui::Vec2 {
    let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point
    } else {
        1.0
    };
    let size = egui::vec2(px[0] as f32 / ppp, px[1] as f32 / ppp);
    let Some(limit) = monitor.map(|m| m * MAX_SCREEN_SHARE) else {
        return size;
    };
    if limit.x <= 0.0 || limit.y <= 0.0 {
        return size;
    }
    let fit = (limit.x / size.x).min(limit.y / size.y);
    if fit < 1.0 { size * fit } else { size }
}

/// Show `img` pinned on screen; blocks until the window is closed.
pub fn run(img: RgbaImage) -> Result<(), String> {
    let px = [img.width(), img.height()];
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(crate::icons::app_icon())
            .with_app_id(crate::login::BUNDLE_ID)
            .with_title("looma pin")
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_inner_size(inner_size(px, 1.0, None)),
        ..Default::default()
    };
    let pixels =
        egui::ColorImage::from_rgba_unmultiplied([px[0] as usize, px[1] as usize], img.as_raw());
    drop(img);
    eframe::run_native(
        "looma pin",
        options,
        Box::new(move |cc| {
            let texture = cc
                .egui_ctx
                .load_texture("pin", pixels, egui::TextureOptions::NEAREST);
            Ok(Box::new(Pin {
                texture,
                px,
                sized_for: None,
            }))
        }),
    )
    .map_err(|e| format!("pin: {e}"))
}

struct Pin {
    texture: egui::TextureHandle,
    px: [u32; 2],
    /// The `pixels_per_point` and monitor size the window was last sized for.
    sized_for: Option<(f32, Option<egui::Vec2>)>,
}

impl eframe::App for Pin {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // The scale is only known once a frame runs (and can change between monitors).
        let fit = (
            ctx.pixels_per_point(),
            ctx.input(|i| i.viewport().monitor_size),
        );
        if self.sized_for != Some(fit) {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(inner_size(
                self.px, fit.0, fit.1,
            )));
            self.sized_for = Some(fit);
        }
        let view = ui.max_rect();
        let response = ui.allocate_rect(view, egui::Sense::click_and_drag());
        ui.painter().image(
            self.texture.id(),
            view,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        if response.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if response.double_clicked() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inner_size_is_one_to_one_physical_pixels() {
        assert_eq!(
            inner_size([200, 100], 1.0, None),
            eframe::egui::vec2(200.0, 100.0)
        );
        assert_eq!(
            inner_size([200, 100], 2.0, None),
            eframe::egui::vec2(100.0, 50.0)
        );
        assert_eq!(
            inner_size([300, 150], 1.5, None),
            eframe::egui::vec2(200.0, 100.0)
        );
    }

    #[test]
    fn inner_size_fits_large_images_on_the_monitor() {
        let screen = Some(eframe::egui::vec2(1470.0, 956.0));
        // A full Retina screenshot shrinks to 90% of the screen height.
        let s = inner_size([2940, 1912], 2.0, screen);
        assert!((s.y - 956.0 * 0.9).abs() < 0.01, "{s:?}");
        assert!(
            (s.x / s.y - 2940.0 / 1912.0).abs() < 0.001,
            "keeps aspect ratio"
        );
        // Small images stay 1:1; an unknown or empty monitor changes nothing.
        assert_eq!(
            inner_size([600, 400], 2.0, screen),
            eframe::egui::vec2(300.0, 200.0)
        );
        let zero = Some(eframe::egui::Vec2::ZERO);
        assert_eq!(
            inner_size([600, 400], 1.0, zero),
            eframe::egui::vec2(600.0, 400.0)
        );
    }

    #[test]
    fn inner_size_ignores_invalid_scale() {
        assert_eq!(inner_size([8, 4], 0.0, None), eframe::egui::vec2(8.0, 4.0));
        assert_eq!(
            inner_size([8, 4], f32::NAN, None),
            eframe::egui::vec2(8.0, 4.0)
        );
        assert_eq!(inner_size([8, 4], -2.0, None), eframe::egui::vec2(8.0, 4.0));
    }

    #[test]
    fn png_roundtrips_through_encode_and_decode() {
        let mut img = image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 255]));
        img.put_pixel(1, 1, image::Rgba([200, 100, 50, 128]));
        let bytes = encode_png(&img).unwrap();
        assert_eq!(decode_png(&bytes).unwrap(), img);
    }

    #[test]
    fn decode_rejects_non_png_bytes() {
        let err = decode_png(b"definitely not a png").unwrap_err();
        assert!(err.starts_with("decoding PNG: "), "{err}");
    }

    #[test]
    fn load_reports_missing_file() {
        let err = load(&Source::File("/nonexistent/looma-test.png".into())).unwrap_err();
        assert!(
            err.starts_with("reading /nonexistent/looma-test.png: "),
            "{err}"
        );
    }
}
