//! Selection overlay: a borderless always-on-top window that shows the frozen
//! screenshot, lets the user drag a region, and returns what to do with it.
//! Releasing the mouse after dragging a region opens the preview card; keys
//! act on the whole screen.
//! The window is closed before the action runs so egui/GL memory is released.

use std::path::{Path, PathBuf};

use eframe::egui;
use image::RgbaImage;

use crate::annotate::{self, Annotation};
use crate::capture::{self, MonitorShot, Rect};
use crate::platform;

/// What the user asked for when leaving the overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Copy,
    Save,
    Pin,
    /// Copy, then show the preview card with more actions.
    Preview,
    Cancel,
}

/// The decision plus the region and annotations (image pixels of the cropped
/// region) it applies to. `annotations` is empty unless it came from the editor.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub action: Action,
    pub rect: Rect,
    pub annotations: Vec<Annotation>,
}

impl Outcome {
    fn cancel() -> Self {
        Self {
            action: Action::Cancel,
            rect: Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            annotations: Vec::new(),
        }
    }
}

/// Show the overlay for `shot` and block until the user decides. With
/// `choose`, a bar at the top offers region or full-screen capture (the
/// Print Screen key).
pub fn run(shot: &MonitorShot, choose: bool) -> Result<Outcome, String> {
    let (w, h) = shot.image.dimensions();
    let scale = if shot.scale > 0.0 { shot.scale } else { 1.0 };
    let logical = egui::vec2(w as f32 / scale, h as f32 / scale);
    let viewport = egui::ViewportBuilder::default()
        .with_icon(crate::icons::app_icon())
        .with_app_id(crate::login::BUNDLE_ID)
        .with_title("looma")
        .with_decorations(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_position(egui::pos2(shot.x as f32, shot.y as f32))
        .with_inner_size(logical)
        .with_active(true);
    // Wayland ignores window positions and lets the compositor place (and
    // tile) a normal window under its panels; X11 window managers may too.
    // Fullscreen covers the whole monitor, panels included.
    #[cfg(target_os = "linux")]
    let viewport = viewport.with_fullscreen(true);
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let pixels =
        egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], shot.image.as_raw());
    let result = std::rc::Rc::new(std::cell::RefCell::new(Outcome::cancel()));
    let out = result.clone();
    let focus = std::rc::Rc::new(platform::remember_focus());
    let focus_app = focus.clone();
    eframe::run_native(
        "looma",
        options,
        Box::new(move |cc| {
            platform::enter_overlay_mode();
            let texture = cc
                .egui_ctx
                .load_texture("shot", pixels, egui::TextureOptions::LINEAR);
            Ok(Box::new(Overlay {
                texture,
                image_size: [w, h],
                drag_start: None,
                selection: None,
                choose,
                result: out,
                focus: focus_app,
            }))
        }),
    )
    .map_err(|e| format!("overlay: {e}"))?;
    Ok(result.replace(Outcome::cancel()))
}

/// Smallest drag (points, each side) that counts as a region selection.
const MIN_SELECTION: f32 = 4.0;

struct Overlay {
    texture: egui::TextureHandle,
    image_size: [u32; 2],
    drag_start: Option<egui::Pos2>,
    selection: Option<egui::Rect>,
    /// Show the region / full-screen chooser bar.
    choose: bool,
    result: std::rc::Rc<std::cell::RefCell<Outcome>>,
    focus: std::rc::Rc<platform::FocusGuard>,
}

impl Overlay {
    fn finish(&self, ctx: &egui::Context, outcome: Outcome) {
        *self.result.borrow_mut() = outcome;
        // Hand focus back while we are still the active app (macOS only
        // honors yielding activation from the active app).
        self.focus.restore();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn pixel_rect(&self, view: egui::Rect) -> Rect {
        let sel = self
            .selection
            .filter(|r| r.width() >= 1.0 && r.height() >= 1.0)
            .unwrap_or(view);
        to_pixels(sel, view, self.image_size)
    }

    /// A region big enough to be deliberate (not a stray click).
    fn has_selection(&self) -> bool {
        self.selection
            .is_some_and(|r| r.width() >= MIN_SELECTION && r.height() >= MIN_SELECTION)
    }

    fn plain(action: Action, rect: Rect) -> Outcome {
        Outcome {
            action,
            rect,
            annotations: Vec::new(),
        }
    }
}

impl eframe::App for Overlay {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let view = ui.max_rect();
        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        let response = ui.allocate_rect(view, egui::Sense::drag());
        let painter = ui.painter();

        painter.image(
            self.texture.id(),
            view,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );

        if response.drag_started() {
            self.drag_start = response.interact_pointer_pos();
        }
        if let (Some(start), Some(now)) = (self.drag_start, response.interact_pointer_pos())
            && response.dragged()
        {
            self.selection = Some(egui::Rect::from_two_pos(start, now));
        }
        if response.drag_stopped() {
            if self.has_selection() {
                self.finish(&ctx, Self::plain(Action::Preview, self.pixel_rect(view)));
                return;
            }
            self.selection = None;
        }

        // Dim everything outside the selection.
        let dim = egui::Color32::from_black_alpha(110);
        match self.selection {
            Some(sel) => {
                for r in outside(view, sel) {
                    painter.rect_filled(r, 0.0, dim);
                }
                painter.rect_stroke(
                    sel,
                    0.0,
                    egui::Stroke::new(1.5, egui::Color32::from_rgb(64, 156, 255)),
                    egui::StrokeKind::Outside,
                );
                let px = self.pixel_rect(view);
                painter.text(
                    sel.left_top() - egui::vec2(0.0, 4.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("{} × {}", px.w, px.h),
                    egui::FontId::monospace(12.0),
                    egui::Color32::WHITE,
                );
            }
            None => {
                painter.rect_filled(view, 0.0, dim);
            }
        }
        painter.text(
            view.center_bottom() - egui::vec2(0.0, 24.0),
            egui::Align2::CENTER_BOTTOM,
            if self.choose {
                "Drag to select a region · F full screen · Esc cancel"
            } else {
                "Drag to select a region · Enter/Cmd+C copy screen · Cmd+S save screen · Esc cancel"
            },
            egui::FontId::proportional(14.0),
            egui::Color32::WHITE,
        );

        if self.choose && self.drag_start.is_none() && self.chooser(ui, view) {
            return;
        }

        let (copy, save, cancel) = ctx.input(|i| {
            let cmd = i.modifiers.command;
            (
                i.key_pressed(egui::Key::Enter)
                    || (cmd && i.key_pressed(egui::Key::C))
                    || i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                cmd && i.key_pressed(egui::Key::S),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if cancel {
            self.finish(&ctx, Outcome::cancel());
        } else if save {
            self.finish(&ctx, Self::plain(Action::Save, self.pixel_rect(view)));
        } else if copy {
            self.finish(&ctx, Self::plain(Action::Copy, self.pixel_rect(view)));
        }
    }
}

impl Overlay {
    /// The region / full-screen bar at the top. Returns true when the user
    /// picked full screen (the overlay is finishing).
    fn chooser(&mut self, ui: &mut egui::Ui, view: egui::Rect) -> bool {
        use crate::icons::{self, Icon};
        let ctx = ui.ctx().clone();
        let options = [
            (Icon::Region, "Region", "Drag to select a region"),
            (
                Icon::FullScreen,
                "Full Screen",
                "Capture the whole screen (F)",
            ),
        ];
        let size = egui::vec2(150.0, 40.0);
        let bar = egui::Rect::from_center_size(
            egui::pos2(view.center().x, view.top() + 48.0),
            egui::vec2(size.x * 2.0 + 12.0, size.y + 12.0),
        );
        let painter = ui.painter();
        painter.rect(
            bar,
            12,
            egui::Color32::from_rgba_unmultiplied(36, 36, 39, 245),
            egui::Stroke::new(1.0, egui::Color32::from_gray(72)),
            egui::StrokeKind::Inside,
        );
        let mut full = ctx.input(|i| !i.modifiers.command && i.key_pressed(egui::Key::F));
        for (n, (icon, label, tip)) in options.into_iter().enumerate() {
            let r =
                egui::Rect::from_min_size(bar.min + egui::vec2(6.0 + n as f32 * size.x, 6.0), size);
            let resp = ui
                .interact(r, egui::Id::unique(label), egui::Sense::click())
                .on_hover_text(tip);
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let selected = icon == Icon::Region;
            let bg = if selected {
                icons::SELECTED
            } else if resp.hovered() {
                icons::HOVER
            } else {
                egui::Color32::TRANSPARENT
            };
            painter.rect_filled(r, 8, bg);
            icons::draw(
                painter,
                icon,
                r.left_center() + egui::vec2(22.0, 0.0),
                icons::ICON,
                bg,
            );
            painter.text(
                r.left_center() + egui::vec2(42.0, 0.0),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(14.0),
                icons::ICON,
            );
            if resp.clicked() && icon == Icon::FullScreen {
                full = true;
            }
        }
        if full {
            self.finish(&ctx, Self::plain(Action::Preview, self.pixel_rect(view)));
        }
        full
    }
}

/// The up-to-four rectangles of `view` not covered by `sel`.
fn outside(view: egui::Rect, sel: egui::Rect) -> [egui::Rect; 4] {
    let sel = sel.intersect(view);
    [
        egui::Rect::from_min_max(view.min, egui::pos2(view.max.x, sel.min.y)),
        egui::Rect::from_min_max(egui::pos2(view.min.x, sel.max.y), view.max),
        egui::Rect::from_min_max(
            egui::pos2(view.min.x, sel.min.y),
            egui::pos2(sel.min.x, sel.max.y),
        ),
        egui::Rect::from_min_max(
            egui::pos2(sel.max.x, sel.min.y),
            egui::pos2(view.max.x, sel.max.y),
        ),
    ]
}

/// Map a selection in window points to image pixels (handles HiDPI scaling).
pub fn to_pixels(sel: egui::Rect, view: egui::Rect, image_size: [u32; 2]) -> Rect {
    let sx = image_size[0] as f32 / view.width().max(1.0);
    let sy = image_size[1] as f32 / view.height().max(1.0);
    let px = |v: f32, origin: f32, s: f32| ((v - origin) * s).round() as i64;
    let (x0, x1) = (px(sel.min.x, view.min.x, sx), px(sel.max.x, view.min.x, sx));
    let (y0, y1) = (px(sel.min.y, view.min.y, sy), px(sel.max.y, view.min.y, sy));
    Rect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

/// Crop `rect` out of `image` and burn `annotations` into it.
pub fn render(image: &RgbaImage, rect: Rect, annotations: &[Annotation]) -> Option<RgbaImage> {
    let cropped = capture::crop(image, rect)?;
    Some(if annotations.is_empty() {
        cropped
    } else {
        annotate::flatten(&cropped, annotations)
    })
}

/// Run `outcome` on `image`: crop, annotate, then copy to the clipboard or save as PNG.
/// Returns a human-readable status line.
pub fn apply(outcome: Outcome, image: &RgbaImage) -> Result<String, String> {
    let action = outcome.action;
    if action == Action::Cancel {
        return Ok("cancelled".into());
    }
    let img = render(image, outcome.rect, &outcome.annotations).ok_or("empty selection")?;
    if action == Action::Pin {
        crate::clip::spawn_helper(&["pin", "-"], &crate::pin::encode_png(&img)?, "pin")?;
        return Ok(format!("pinned {}x{}", img.width(), img.height()));
    }
    if action == Action::Preview {
        // macOS: the preview process promises the image on the clipboard
        // itself, so it can tell when it gets pasted.
        if !cfg!(target_os = "macos") {
            crate::clip::copy(&img)?;
        }
        crate::clip::spawn_helper(&["preview", "-"], &crate::pin::encode_png(&img)?, "preview")?;
        return Ok(format!(
            "copied {}x{} to clipboard",
            img.width(),
            img.height()
        ));
    }
    if action == Action::Save {
        let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs();
        let path = save_path(Path::new(&home), secs, local_utc_offset(secs));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
        }
        img.save(&path)
            .map_err(|e| format!("saving {}: {e}", path.display()))?;
        Ok(format!("saved {}", path.display()))
    } else {
        crate::clip::copy(&img)?;
        Ok(format!(
            "copied {}x{} to clipboard",
            img.width(),
            img.height()
        ))
    }
}

/// Seconds east of UTC for the local time zone at `unix_secs` (0 if unknown).
#[cfg(unix)]
fn local_utc_offset(unix_secs: u64) -> i64 {
    // `tm_gmtoff` is i64 on 64-bit targets but c_long (i32) on 32-bit ones.
    #[allow(clippy::useless_conversion)]
    let widen = |v: libc::c_long| i64::from(v);
    let t = unix_secs as libc::time_t;
    // SAFETY: `localtime_r` only writes into the zeroed `tm` we own and reads `t`.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            0
        } else {
            widen(tm.tm_gmtoff)
        }
    }
}

#[cfg(not(unix))]
fn local_utc_offset(_unix_secs: u64) -> i64 {
    0
}

/// `<home>/Pictures/looma/looma-YYYY-MM-DD_HH-MM-SS.png`, with the timestamp
/// shifted by `utc_offset_secs` (seconds east of UTC; 0 = UTC).
pub fn save_path(home: &Path, unix_secs: u64, utc_offset_secs: i64) -> PathBuf {
    let local = unix_secs as i64 + utc_offset_secs;
    let (days, rem) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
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
        assert_eq!(
            got,
            Rect {
                x: 20,
                y: 10,
                w: 40,
                h: 40
            }
        );
    }

    #[test]
    fn to_pixels_full_view_is_full_image() {
        let view = r(0.0, 0.0, 100.0, 50.0);
        assert_eq!(
            to_pixels(view, view, [200, 100]),
            Rect {
                x: 0,
                y: 0,
                w: 200,
                h: 100
            }
        );
    }

    #[test]
    fn to_pixels_respects_view_offset() {
        let view = r(10.0, 10.0, 110.0, 60.0);
        let got = to_pixels(r(20.0, 20.0, 30.0, 30.0), view, [100, 50]);
        assert_eq!(
            got,
            Rect {
                x: 10,
                y: 10,
                w: 10,
                h: 10
            }
        );
    }

    #[test]
    fn save_path_uses_utc_timestamp() {
        let home = Path::new("/home/u");
        assert_eq!(
            save_path(home, 0, 0),
            PathBuf::from("/home/u/Pictures/looma/looma-1970-01-01_00-00-00.png")
        );
        assert_eq!(
            save_path(home, 1_764_684_425, 0),
            PathBuf::from("/home/u/Pictures/looma/looma-2025-12-02_14-07-05.png")
        );
        assert_eq!(
            save_path(home, 951_782_400, 0),
            PathBuf::from("/home/u/Pictures/looma/looma-2000-02-29_00-00-00.png")
        );
    }

    #[test]
    fn save_path_applies_utc_offset_across_midnight() {
        let home = Path::new("/home/u");
        // UTC+5:30 rolls forward within the day.
        assert_eq!(
            save_path(home, 0, 19_800),
            PathBuf::from("/home/u/Pictures/looma/looma-1970-01-01_05-30-00.png")
        );
        // UTC-5 at the epoch is the previous day/year.
        assert_eq!(
            save_path(home, 0, -18_000),
            PathBuf::from("/home/u/Pictures/looma/looma-1969-12-31_19-00-00.png")
        );
        // UTC+10 at 2025-12-02 14:07:05Z crosses into the next day.
        assert_eq!(
            save_path(home, 1_764_684_425, 36_000),
            PathBuf::from("/home/u/Pictures/looma/looma-2025-12-03_00-07-05.png")
        );
    }

    #[test]
    fn render_without_annotations_is_plain_crop() {
        let img = RgbaImage::from_pixel(10, 10, image::Rgba([1, 2, 3, 255]));
        let rect = Rect {
            x: 2,
            y: 2,
            w: 4,
            h: 3,
        };
        assert_eq!(render(&img, rect, &[]), capture::crop(&img, rect));
        assert_eq!(
            render(
                &img,
                Rect {
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0
                },
                &[]
            ),
            None
        );
    }

    #[test]
    fn render_burns_annotations_into_the_crop() {
        let img = RgbaImage::from_pixel(10, 10, image::Rgba([0, 0, 0, 255]));
        let rect = Rect {
            x: 2,
            y: 2,
            w: 4,
            h: 4,
        };
        let hl = Annotation::Highlight {
            min: (0.0, 0.0),
            max: (2.0, 2.0),
            color: [255, 255, 255, 255],
        };
        let out = render(&img, rect, &[hl]).unwrap();
        assert_eq!(out.dimensions(), (4, 4));
        assert_eq!(out.get_pixel(0, 0).0, [255, 255, 255, 255]);
        assert_eq!(out.get_pixel(3, 3).0, [0, 0, 0, 255]);
    }
}
