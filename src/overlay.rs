//! Selection overlay: a borderless always-on-top window that shows the frozen
//! screenshot, lets the user drag a region, and returns what to do with it.
//! The window is closed before the action runs so egui/GL memory is released.

use std::path::{Path, PathBuf};

use eframe::egui;
use image::RgbaImage;

use crate::capture::{self, MonitorShot, Rect};
use crate::platform;

/// What the user asked for when leaving the overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Copy(Rect),
    Save(Rect),
    Cancel,
}

/// Show the overlay for `shot` and block until the user decides.
pub fn run(shot: &MonitorShot) -> Result<Action, String> {
    let (w, h) = shot.image.dimensions();
    let scale = if shot.scale > 0.0 { shot.scale } else { 1.0 };
    let logical = egui::vec2(w as f32 / scale, h as f32 / scale);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("looma")
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_position(egui::pos2(shot.x as f32, shot.y as f32))
            .with_inner_size(logical)
            .with_active(true),
        ..Default::default()
    };
    let pixels = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], shot.image.as_raw());
    let result = std::rc::Rc::new(std::cell::Cell::new(Action::Cancel));
    let out = result.clone();
    let focus = std::rc::Rc::new(platform::remember_focus());
    let focus_app = focus.clone();
    eframe::run_native(
        "looma",
        options,
        Box::new(move |cc| {
            platform::enter_overlay_mode();
            let texture = cc.egui_ctx.load_texture("shot", pixels, egui::TextureOptions::LINEAR);
            Ok(Box::new(Overlay {
                texture,
                image_size: [w, h],
                drag_start: None,
                selection: None,
                result: out,
                focus: focus_app,
            }))
        }),
    )
    .map_err(|e| format!("overlay: {e}"))?;
    Ok(result.get())
}

struct Overlay {
    texture: egui::TextureHandle,
    image_size: [u32; 2],
    drag_start: Option<egui::Pos2>,
    selection: Option<egui::Rect>,
    result: std::rc::Rc<std::cell::Cell<Action>>,
    focus: std::rc::Rc<platform::FocusGuard>,
}

impl Overlay {
    fn finish(&self, ctx: &egui::Context, action: Action) {
        self.result.set(action);
        // Hand focus back while we are still the active app (macOS only
        // honors yielding activation from the active app).
        self.focus.restore();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn pixel_rect(&self, view: egui::Rect) -> Rect {
        let sel = self.selection.filter(|r| r.width() >= 1.0 && r.height() >= 1.0).unwrap_or(view);
        to_pixels(sel, view, self.image_size)
    }
}

impl eframe::App for Overlay {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let view = ui.max_rect();
        let response = ui.allocate_rect(view, egui::Sense::drag());
        let painter = ui.painter();

        painter.image(self.texture.id(), view, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);

        if response.drag_started() {
            self.drag_start = response.interact_pointer_pos();
        }
        if let (Some(start), Some(now)) = (self.drag_start, response.interact_pointer_pos())
            && response.dragged()
        {
            self.selection = Some(egui::Rect::from_two_pos(start, now));
        }

        // Dim everything outside the selection.
        let dim = egui::Color32::from_black_alpha(110);
        match self.selection {
            Some(sel) => {
                for r in outside(view, sel) {
                    painter.rect_filled(r, 0.0, dim);
                }
                painter.rect_stroke(sel, 0.0, egui::Stroke::new(1.5, egui::Color32::from_rgb(64, 156, 255)), egui::StrokeKind::Outside);
                let px = self.pixel_rect(view);
                painter.text(sel.left_top() - egui::vec2(0.0, 4.0), egui::Align2::LEFT_BOTTOM, format!("{} × {}", px.w, px.h), egui::FontId::monospace(12.0), egui::Color32::WHITE);
            }
            None => {
                painter.rect_filled(view, 0.0, dim);
            }
        }
        painter.text(view.center_bottom() - egui::vec2(0.0, 24.0), egui::Align2::CENTER_BOTTOM, "Drag to select · Enter/Cmd+C copy · Cmd+S save · Esc cancel", egui::FontId::proportional(14.0), egui::Color32::WHITE);

        let (copy, save, cancel) = ctx.input(|i| {
            let cmd = i.modifiers.command;
            (
                i.key_pressed(egui::Key::Enter) || (cmd && i.key_pressed(egui::Key::C)) || i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                cmd && i.key_pressed(egui::Key::S),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if cancel {
            self.finish(&ctx, Action::Cancel);
        } else if save {
            self.finish(&ctx, Action::Save(self.pixel_rect(view)));
        } else if copy {
            self.finish(&ctx, Action::Copy(self.pixel_rect(view)));
        }
    }
}

/// The up-to-four rectangles of `view` not covered by `sel`.
fn outside(view: egui::Rect, sel: egui::Rect) -> [egui::Rect; 4] {
    let sel = sel.intersect(view);
    [
        egui::Rect::from_min_max(view.min, egui::pos2(view.max.x, sel.min.y)),
        egui::Rect::from_min_max(egui::pos2(view.min.x, sel.max.y), view.max),
        egui::Rect::from_min_max(egui::pos2(view.min.x, sel.min.y), egui::pos2(sel.min.x, sel.max.y)),
        egui::Rect::from_min_max(egui::pos2(sel.max.x, sel.min.y), egui::pos2(view.max.x, sel.max.y)),
    ]
}

/// Map a selection in window points to image pixels (handles HiDPI scaling).
pub fn to_pixels(sel: egui::Rect, view: egui::Rect, image_size: [u32; 2]) -> Rect {
    let sx = image_size[0] as f32 / view.width().max(1.0);
    let sy = image_size[1] as f32 / view.height().max(1.0);
    let px = |v: f32, origin: f32, s: f32| ((v - origin) * s).round() as i64;
    let (x0, x1) = (px(sel.min.x, view.min.x, sx), px(sel.max.x, view.min.x, sx));
    let (y0, y1) = (px(sel.min.y, view.min.y, sy), px(sel.max.y, view.min.y, sy));
    Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

/// Run `action` on `image`: copy to the clipboard or save as PNG.
/// Returns a human-readable status line.
pub fn apply(action: Action, image: &RgbaImage) -> Result<String, String> {
    let (rect, save) = match action {
        Action::Cancel => return Ok("cancelled".into()),
        Action::Copy(r) => (r, false),
        Action::Save(r) => (r, true),
    };
    let img = capture::crop(image, rect).ok_or("empty selection")?;
    if save {
        let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs();
        let path = save_path(Path::new(&home), secs);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
        }
        img.save(&path).map_err(|e| format!("saving {}: {e}", path.display()))?;
        Ok(format!("saved {}", path.display()))
    } else {
        copy_to_clipboard(&img)?;
        Ok(format!("copied {}x{} to clipboard", img.width(), img.height()))
    }
}

fn copy_to_clipboard(img: &RgbaImage) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("clipboard: {e}"))?;
    let data = arboard::ImageData {
        width: img.width() as usize,
        height: img.height() as usize,
        bytes: std::borrow::Cow::Borrowed(img.as_raw()),
    };
    cb.set_image(data).map_err(|e| format!("clipboard: {e}"))
}

/// `<home>/Pictures/looma/looma-YYYY-MM-DD_HH-MM-SS.png` (UTC).
pub fn save_path(home: &Path, unix_secs: u64) -> PathBuf {
    let (days, rem) = (unix_secs / 86_400, unix_secs % 86_400);
    let (y, m, d) = civil_from_days(days as i64);
    let name = format!(
        "looma-{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}.png",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    );
    home.join("Pictures").join("looma").join(name)
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x0: f32, y0: f32, x1: f32, y1: f32) -> egui::Rect {
        egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1))
    }

    #[test]
    fn to_pixels_scales_hidpi() {
        let view = r(0.0, 0.0, 100.0, 50.0);
        let got = to_pixels(r(10.0, 5.0, 30.0, 25.0), view, [200, 100]);
        assert_eq!(got, Rect { x: 20, y: 10, w: 40, h: 40 });
    }

    #[test]
    fn to_pixels_full_view_is_full_image() {
        let view = r(0.0, 0.0, 100.0, 50.0);
        assert_eq!(to_pixels(view, view, [200, 100]), Rect { x: 0, y: 0, w: 200, h: 100 });
    }

    #[test]
    fn to_pixels_respects_view_offset() {
        let view = r(10.0, 10.0, 110.0, 60.0);
        let got = to_pixels(r(20.0, 20.0, 30.0, 30.0), view, [100, 50]);
        assert_eq!(got, Rect { x: 10, y: 10, w: 10, h: 10 });
    }

    #[test]
    fn save_path_uses_utc_timestamp() {
        let home = Path::new("/home/u");
        assert_eq!(save_path(home, 0), PathBuf::from("/home/u/Pictures/looma/looma-1970-01-01_00-00-00.png"));
        assert_eq!(save_path(home, 1_764_684_425), PathBuf::from("/home/u/Pictures/looma/looma-2025-12-02_14-07-05.png"));
        assert_eq!(save_path(home, 951_782_400), PathBuf::from("/home/u/Pictures/looma/looma-2000-02-29_00-00-00.png"));
    }
}

