//! Line icons drawn with egui shapes (no icon font or image assets), shared by
//! the preview card and the editor toolbar.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, vec2};

pub const ICON: Color32 = Color32::from_gray(225);
pub const MUTED: Color32 = Color32::from_gray(140);
pub const HOVER: Color32 = Color32::from_gray(62);
pub const SELECTED: Color32 = Color32::from_rgb(48, 98, 170);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Close,
    Edit,
    Copy,
    Save,
    Ocr,
    Pin,
    Arrow,
    Rect,
    Text,
    Pixelate,
    Highlight,
    Undo,
    Back,
    /// Dashed selection rectangle (region capture).
    Region,
    /// Corner brackets around a filled screen (full-screen capture).
    FullScreen,
    /// Stroke width preset 0 (thin) to 2 (thick).
    Width(usize),
}

const STROKE_W: f32 = 1.7;

fn line(p: &egui::Painter, a: Pos2, b: Pos2, color: Color32) {
    p.line_segment([a, b], Stroke::new(STROKE_W, color));
}

/// A filled arrowhead with its tip at `tip`, pointing along `dir`.
fn head(p: &egui::Painter, tip: Pos2, dir: egui::Vec2, size: f32, color: Color32) {
    let d = dir.normalized();
    let n = vec2(-d.y, d.x);
    let base = tip - d * size;
    p.add(egui::Shape::convex_polygon(
        vec![tip, base + n * size * 0.6, base - n * size * 0.6],
        color,
        Stroke::NONE,
    ));
}

/// Draw `icon` centred on `c`. `fill` is the colour behind it (used to mask
/// overlapping outlines).
pub fn draw(p: &egui::Painter, icon: Icon, c: Pos2, color: Color32, fill: Color32) {
    let stroke = Stroke::new(STROKE_W, color);
    let closed = |pts: Vec<Pos2>| egui::Shape::closed_line(pts, stroke);
    match icon {
        Icon::Close => {
            let d = 5.0;
            line(p, c + vec2(-d, -d), c + vec2(d, d), color);
            line(p, c + vec2(-d, d), c + vec2(d, -d), color);
        }
        Icon::Edit => {
            // Pencil: a slanted body with a pointed tip at the bottom-left.
            let d = vec2(1.0, -1.0).normalized();
            let n = vec2(1.0, 1.0).normalized() * 2.6;
            let (a, b) = (c + vec2(-4.0, 4.0), c + vec2(6.0, -6.0));
            p.add(closed(vec![a + n, b + n, b - n, a - n, a - d * 4.5]));
            line(p, b - d * 3.0 + n, b - d * 3.0 - n, color);
        }
        Icon::Copy => {
            let back = Rect::from_min_size(c + vec2(-7.0, -8.0), vec2(10.0, 12.0));
            let front = back.translate(vec2(4.0, 4.0));
            p.rect_stroke(back, 2, stroke, egui::StrokeKind::Middle);
            p.rect(front, 2, fill, stroke, egui::StrokeKind::Middle);
        }
        Icon::Save => {
            // Floppy disk.
            let body = Rect::from_center_size(c, vec2(15.0, 15.0));
            p.rect_stroke(body, 3, stroke, egui::StrokeKind::Middle);
            let shutter = Rect::from_min_size(body.min + vec2(4.0, 0.0), vec2(7.0, 4.5));
            p.rect_stroke(shutter, 1, stroke, egui::StrokeKind::Middle);
            let label = Rect::from_min_max(body.min + vec2(3.5, 8.5), body.max - vec2(3.5, 0.0));
            p.rect_stroke(label, 1, stroke, egui::StrokeKind::Middle);
        }
        Icon::Ocr => {
            // Corner brackets around an "a".
            let r = Rect::from_center_size(c, vec2(17.0, 17.0));
            let arm = 4.5;
            for (corner, dx, dy) in [
                (r.left_top(), 1.0, 1.0),
                (r.right_top(), -1.0, 1.0),
                (r.left_bottom(), 1.0, -1.0),
                (r.right_bottom(), -1.0, -1.0),
            ] {
                line(p, corner, corner + vec2(arm * dx, 0.0), color);
                line(p, corner, corner + vec2(0.0, arm * dy), color);
            }
            p.text(
                c + vec2(0.0, -0.5),
                egui::Align2::CENTER_CENTER,
                "a",
                egui::FontId::proportional(13.0),
                color,
            );
        }
        Icon::Pin => {
            // Push pin, tilted: head, collar and needle.
            let d = vec2(-1.0, 1.0).normalized();
            let n = vec2(1.0, 1.0).normalized();
            let top = c + vec2(4.0, -4.0);
            p.add(closed(vec![
                top + n * 3.0,
                top + n * 3.0 + d * 5.0,
                top - n * 3.0 + d * 5.0,
                top - n * 3.0,
            ]));
            let collar = top + d * 5.0;
            line(p, collar + n * 5.5, collar - n * 5.5, color);
            line(p, collar, collar + d * 7.0, color);
        }
        Icon::Arrow => {
            let (from, tip) = (c + vec2(-6.5, 6.5), c + vec2(6.5, -6.5));
            let dir = tip - from;
            line(p, from, tip - dir.normalized() * 4.0, color);
            head(p, tip, dir, 6.5, color);
        }
        Icon::Rect => {
            p.rect_stroke(
                Rect::from_center_size(c, vec2(16.0, 12.0)),
                1,
                stroke,
                egui::StrokeKind::Middle,
            );
        }
        Icon::Text => {
            line(p, c + vec2(-6.5, -7.0), c + vec2(6.5, -7.0), color);
            line(p, c + vec2(0.0, -7.0), c + vec2(0.0, 7.5), color);
            line(p, c + vec2(-2.5, 7.5), c + vec2(2.5, 7.5), color);
        }
        Icon::Pixelate => {
            // A 3x3 checkerboard of blocks.
            let cell = 5.0;
            let origin = c - vec2(cell * 1.5, cell * 1.5);
            for row in 0..3 {
                for col in 0..3 {
                    let r = Rect::from_min_size(
                        origin + vec2(col as f32 * cell, row as f32 * cell),
                        vec2(cell, cell),
                    );
                    if (row + col) % 2 == 0 {
                        p.rect_filled(r.shrink(0.3), 0, color);
                    } else {
                        p.rect_stroke(
                            r.shrink(0.8),
                            0,
                            Stroke::new(1.0, color),
                            egui::StrokeKind::Middle,
                        );
                    }
                }
            }
        }
        Icon::Highlight => {
            // Highlighter: slanted chisel-tip marker over a translucent stroke.
            p.line_segment(
                [c + vec2(-7.5, 6.5), c + vec2(7.5, 6.5)],
                Stroke::new(4.0, color.gamma_multiply(0.45)),
            );
            let d = vec2(1.0, -1.0).normalized();
            let n = vec2(1.0, 1.0).normalized() * 3.0;
            let (a, b) = (c + vec2(-3.0, 2.0), c + vec2(5.5, -6.5));
            p.add(closed(vec![a + n, b + n, b - n, a - n]));
            p.add(closed(vec![a + n, a - n, a - d * 3.0 - n * 0.2]));
        }
        Icon::Undo => {
            // Counter-clockwise arc with an arrowhead at its left end.
            let (centre, r) = (c + vec2(1.0, 2.0), 6.0);
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0 * 1.25);
                    centre + vec2(a.cos(), a.sin()) * r
                })
                .collect();
            let start = pts[0];
            p.add(egui::Shape::line(pts, stroke));
            head(p, start + vec2(-0.5, 4.0), vec2(0.0, 1.0), 5.0, color);
        }
        Icon::Back => {
            line(p, c + vec2(7.0, 0.0), c + vec2(-5.0, 0.0), color);
            head(p, c + vec2(-7.5, 0.0), vec2(-1.0, 0.0), 6.0, color);
        }
        Icon::Region => {
            let r = Rect::from_center_size(c, vec2(18.0, 13.0));
            let dash = 3.0;
            for (a, b) in [
                (r.left_top(), r.right_top()),
                (r.right_top(), r.right_bottom()),
                (r.right_bottom(), r.left_bottom()),
                (r.left_bottom(), r.left_top()),
            ] {
                let len = (b - a).length();
                let dir = (b - a) / len;
                let mut t = 0.0;
                while t < len {
                    let end = (t + dash).min(len);
                    line(p, a + dir * t, a + dir * end, color);
                    t += dash * 2.0;
                }
            }
        }
        Icon::FullScreen => {
            let r = Rect::from_center_size(c, vec2(19.0, 15.0));
            let arm = 5.0;
            for (corner, dx, dy) in [
                (r.left_top(), 1.0, 1.0),
                (r.right_top(), -1.0, 1.0),
                (r.left_bottom(), 1.0, -1.0),
                (r.right_bottom(), -1.0, -1.0),
            ] {
                line(p, corner, corner + vec2(arm * dx, 0.0), color);
                line(p, corner, corner + vec2(0.0, arm * dy), color);
            }
            p.rect_filled(r.shrink2(vec2(5.0, 4.5)), 1, color.gamma_multiply(0.7));
        }
        Icon::Width(i) => {
            let w = [1.5, 3.0, 5.0][i.min(2)];
            p.line_segment(
                [c + vec2(-7.0, 0.0), c + vec2(7.0, 0.0)],
                Stroke::new(w, color),
            );
        }
    }
}

/// Six-dot grip that hints the window can be dragged from here.
pub fn grip(p: &egui::Painter, c: Pos2) {
    for row in [-2.5, 2.5] {
        for col in [-7.0, 0.0, 7.0] {
            p.circle_filled(c + vec2(col, row), 1.6, MUTED);
        }
    }
}

/// looma's app icon (`assets/icon.png`), shown in the Dock / taskbar for its
/// windows.
pub fn app_icon() -> std::sync::Arc<egui::IconData> {
    let icon = image::load_from_memory_with_format(
        include_bytes!("../assets/icon.png"),
        image::ImageFormat::Png,
    )
    .map(|img| {
        let img = img.to_rgba8();
        egui::IconData {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
        }
    })
    .unwrap_or_default();
    std::sync::Arc::new(icon)
}

/// A square toolbar button showing `icon`; `selected` highlights it.
pub fn button(ui: &mut egui::Ui, icon: Icon, selected: bool, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), egui::Sense::click());
    let resp = resp.on_hover_text(tip);
    let bg = if selected {
        SELECTED
    } else if resp.hovered() {
        HOVER
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 7, bg);
    let fill = if bg == Color32::TRANSPARENT {
        ui.visuals().panel_fill
    } else {
        bg
    };
    draw(painter, icon, rect.center(), ICON, fill);
    resp
}

#[cfg(test)]
mod tests {
    #[test]
    fn app_icon_is_embedded() {
        let icon = super::app_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}
