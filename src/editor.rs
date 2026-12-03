//! Annotation editor shown inside the capture overlay window.
//! Pure geometry/annotation logic lives at the top (unit tested); the egui
//! glue is below.

use eframe::egui;

use crate::annotate::{Annotation, Color, Point};
use crate::icons::{self, Icon};

pub const PALETTE: [Color; 6] = [
    [235, 64, 52, 255],
    [250, 204, 21, 255],
    [52, 199, 89, 255],
    [10, 132, 255, 255],
    [255, 255, 255, 255],
    [0, 0, 0, 255],
];
/// Stroke widths in image pixels: small / medium / large.
pub const WIDTHS: [f32; 3] = [3.0, 6.0, 10.0];
pub const HIGHLIGHT_ALPHA: u8 = 90;
pub const PIXELATE_BLOCK: u32 = 12;
/// Drags smaller than this (image pixels) are ignored.
const MIN_DRAG: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Arrow,
    Rect,
    Text,
    Pixelate,
    Highlight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub color: usize,
    pub width: usize,
}

impl Style {
    pub fn rgba(&self) -> Color {
        PALETTE[self.color.min(PALETTE.len() - 1)]
    }
    pub fn stroke(&self) -> f32 {
        WIDTHS[self.width.min(WIDTHS.len() - 1)]
    }
    /// Font size in image pixels for text annotations.
    pub fn text_size(&self) -> f32 {
        self.stroke() * 4.0 + 4.0
    }
}

/// Affine map between image pixels and screen points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageMap {
    pub origin: egui::Pos2,
    /// Screen points per image pixel.
    pub scale: f32,
}

impl ImageMap {
    pub fn to_screen(self, p: Point) -> egui::Pos2 {
        egui::pos2(
            self.origin.x + p.0 * self.scale,
            self.origin.y + p.1 * self.scale,
        )
    }
    pub fn to_image(self, s: egui::Pos2) -> Point {
        (
            (s.x - self.origin.x) / self.scale,
            (s.y - self.origin.y) / self.scale,
        )
    }
    pub fn screen_rect(&self, img: [u32; 2]) -> egui::Rect {
        egui::Rect::from_min_max(self.origin, self.to_screen((img[0] as f32, img[1] as f32)))
    }
}

/// Center an `img`-sized image in `avail`, scaled down to fit but never above
/// `max_scale` screen points per image pixel.
pub fn fit(avail: egui::Rect, img: [u32; 2], max_scale: f32) -> ImageMap {
    let (w, h) = (img[0].max(1) as f32, img[1].max(1) as f32);
    let scale = (avail.width() / w).min(avail.height() / h).min(max_scale);
    let size = egui::vec2(w * scale, h * scale);
    ImageMap {
        origin: avail.center() - size / 2.0,
        scale,
    }
}

pub fn clamp_point(p: Point, img: [u32; 2]) -> Point {
    (p.0.clamp(0.0, img[0] as f32), p.1.clamp(0.0, img[1] as f32))
}

/// Annotation produced by dragging `start`..`end` (image pixels) with `tool`.
/// `None` for text (click-driven) and for drags too small to be intentional.
pub fn drag_annotation(
    tool: Tool,
    start: Point,
    end: Point,
    style: Style,
    img: [u32; 2],
) -> Option<Annotation> {
    let (start, end) = (clamp_point(start, img), clamp_point(end, img));
    let (min, max) = (
        (start.0.min(end.0), start.1.min(end.1)),
        (start.0.max(end.0), start.1.max(end.1)),
    );
    let (dx, dy) = (max.0 - min.0, max.1 - min.1);
    let boxed = dx >= MIN_DRAG && dy >= MIN_DRAG;
    let [r, g, b, _] = style.rgba();
    match tool {
        Tool::Arrow if dx.hypot(dy) >= MIN_DRAG => Some(Annotation::Arrow {
            from: start,
            to: end,
            color: style.rgba(),
            width: style.stroke(),
        }),
        Tool::Rect if boxed => Some(Annotation::Rect {
            min,
            max,
            color: style.rgba(),
            width: style.stroke(),
        }),
        Tool::Highlight if boxed => Some(Annotation::Highlight {
            min,
            max,
            color: [r, g, b, HIGHLIGHT_ALPHA],
        }),
        Tool::Pixelate if boxed => Some(Annotation::Pixelate {
            min,
            max,
            block: PIXELATE_BLOCK,
        }),
        _ => None,
    }
}

/// Text annotation at `pos`; `None` when the text is blank.
pub fn text_annotation(pos: Point, text: &str, style: Style, img: [u32; 2]) -> Option<Annotation> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(Annotation::Text {
        pos: clamp_point(pos, img),
        text: text.to_string(),
        color: style.rgba(),
        size: style.text_size(),
    })
}

/// Number of leading annotations that must be pre-rendered because the last
/// `Pixelate` among them samples everything drawn before it.
pub fn pixelate_prefix(annotations: &[Annotation]) -> usize {
    annotations
        .iter()
        .rposition(|a| matches!(a, Annotation::Pixelate { .. }))
        .map_or(0, |i| i + 1)
}

/// Arrow shaft end and head triangle, matching `annotate::flatten`'s arrow.
pub fn arrow_geometry(from: Point, to: Point, width: f32) -> Option<(Point, [Point; 3])> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = dx.hypot(dy);
    if len < 1.0 {
        return None;
    }
    let (ux, uy) = (dx / len, dy / len);
    let head_len = (width * 5.0).max(14.0).min(len);
    let half = head_len * 0.6;
    let base = (to.0 - ux * head_len, to.1 - uy * head_len);
    let b1 = (base.0 - uy * half, base.1 + ux * half);
    let b2 = (base.0 + uy * half, base.1 - ux * half);
    Some((base, [to, b1, b2]))
}

/// What the user asked for from the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Copy,
    Save,
    Pin,
    Cancel,
}

const TOOLS: [(Tool, Icon, &str, egui::Key); 5] = [
    (Tool::Arrow, Icon::Arrow, "Arrow (A)", egui::Key::A),
    (Tool::Rect, Icon::Rect, "Rectangle (R)", egui::Key::R),
    (Tool::Text, Icon::Text, "Text (T)", egui::Key::T),
    (Tool::Pixelate, Icon::Pixelate, "Pixelate (P)", egui::Key::P),
    (
        Tool::Highlight,
        Icon::Highlight,
        "Highlighter (H)",
        egui::Key::H,
    ),
];

/// Width in points of the handle that moves the text being typed.
const GRIP_W: f32 = 12.0;

/// Move the text anchor `pos` by `delta` (image pixels), kept inside the image.
fn move_text(pos: Point, delta: egui::Vec2, img: [u32; 2]) -> Point {
    (
        (pos.0 + delta.x).clamp(0.0, img[0] as f32),
        (pos.1 + delta.y).clamp(0.0, img[1] as f32),
    )
}

/// Draw the text grip: a rounded pill with two columns of dots.
fn paint_grip(painter: &egui::Painter, rect: egui::Rect, active: bool) {
    let bg = egui::Color32::from_black_alpha(if active { 200 } else { 140 });
    painter.rect_filled(rect, 3.0, bg);
    let dot = egui::Color32::from_gray(if active { 255 } else { 200 });
    let c = rect.center();
    for dx in [-2.5, 2.5] {
        for dy in [-5.0, 0.0, 5.0] {
            painter.circle_filled(c + egui::vec2(dx, dy), 1.2, dot);
        }
    }
}

/// A text annotation being typed; `pos` is in image pixels.
struct PendingText {
    pos: Point,
    value: String,
    style: Style,
    fresh: bool,
}

/// Interactive annotation editor over a cropped screenshot.
pub struct Editor {
    crop: image::RgbaImage,
    size: [u32; 2],
    texture: egui::TextureHandle,
    /// Annotations currently burned into `texture` (the pixelate prefix).
    baked: Vec<Annotation>,
    annotations: Vec<Annotation>,
    tool: Tool,
    style: Style,
    drag_start: Option<Point>,
    text: Option<PendingText>,
}

fn color32(c: Color) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

fn color_image(img: &image::RgbaImage) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    )
}

impl Editor {
    pub fn new(ctx: &egui::Context, crop: image::RgbaImage) -> Self {
        let size = [crop.width(), crop.height()];
        let texture = ctx.load_texture("editor", color_image(&crop), egui::TextureOptions::LINEAR);
        Self {
            crop,
            size,
            texture,
            baked: Vec::new(),
            annotations: Vec::new(),
            tool: Tool::Arrow,
            style: Style { color: 0, width: 1 },
            drag_start: None,
            text: None,
        }
    }

    pub fn annotations(&self) -> &[Annotation] {
        &self.annotations
    }

    /// Re-render the base texture only when the pixelate prefix changed.
    fn sync_texture(&mut self) {
        let n = pixelate_prefix(&self.annotations);
        if self.annotations[..n] != self.baked[..] {
            let img = crate::annotate::flatten(&self.crop, &self.annotations[..n]);
            self.texture
                .set(color_image(&img), egui::TextureOptions::LINEAR);
            self.baked = self.annotations[..n].to_vec();
        }
    }

    fn commit_text(&mut self) {
        if let Some(t) = self.text.take()
            && let Some(a) = text_annotation(t.pos, &t.value, t.style, self.size)
        {
            self.annotations.push(a);
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) -> Option<Event> {
        let mut event = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (tool, icon, tip, _) in TOOLS {
                if icons::button(ui, icon, self.tool == tool, tip).clicked() {
                    self.tool = tool;
                }
            }
            ui.separator();
            for (i, c) in PALETTE.iter().enumerate() {
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                ui.painter().rect_filled(rect.shrink(2.0), 4.0, color32(*c));
                let (w, shade) = if self.style.color == i {
                    (2.0, 255)
                } else {
                    (1.0, 110)
                };
                ui.painter().rect_stroke(
                    rect.shrink(1.0),
                    4.0,
                    egui::Stroke::new(w, egui::Color32::from_gray(shade)),
                    egui::StrokeKind::Inside,
                );
                if resp.clicked() {
                    self.style.color = i;
                }
            }
            ui.separator();
            for (i, tip) in ["Thin", "Medium", "Thick"].into_iter().enumerate() {
                if icons::button(ui, Icon::Width(i), self.style.width == i, tip).clicked() {
                    self.style.width = i;
                }
            }
            ui.separator();
            if icons::button(ui, Icon::Undo, false, "Undo (Cmd+Z)").clicked() {
                self.annotations.pop();
            }
            ui.separator();
            for (icon, tip, ev) in [
                (Icon::Copy, "Copy (Enter / Cmd+C)", Event::Copy),
                (Icon::Save, "Save (Cmd+S)", Event::Save),
                (Icon::Pin, "Pin (Cmd+P)", Event::Pin),
                (Icon::Back, "Back (Esc)", Event::Cancel),
            ] {
                if icons::button(ui, icon, false, tip).clicked() {
                    event = Some(ev);
                }
            }
            // The rest of the toolbar row moves the (borderless) window.
            let mut rest = ui.available_rect_before_wrap();
            rest.max.y = rest.min.y + 30.0;
            if rest.width() >= 24.0 {
                let handle = ui.allocate_rect(rest, egui::Sense::click_and_drag());
                icons::grip(ui.painter(), rest.center());
                if handle.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                }
                if handle.drag_started() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
        });
        event
    }

    /// Draw one annotation through `map`.
    fn paint(painter: &egui::Painter, map: ImageMap, a: &Annotation, preview: bool) {
        let s = |p: Point| map.to_screen(p);
        let rect = |min: Point, max: Point| egui::Rect::from_two_pos(s(min), s(max));
        match a {
            Annotation::Arrow {
                from,
                to,
                color,
                width,
            } => {
                if let Some((base, tri)) = arrow_geometry(*from, *to, *width) {
                    let c = color32(*color);
                    painter
                        .line_segment([s(*from), s(base)], egui::Stroke::new(width * map.scale, c));
                    painter.add(egui::Shape::convex_polygon(
                        tri.iter().map(|p| s(*p)).collect(),
                        c,
                        egui::Stroke::NONE,
                    ));
                }
            }
            Annotation::Rect {
                min,
                max,
                color,
                width,
            } => {
                painter.rect_stroke(
                    rect(*min, *max),
                    0.0,
                    egui::Stroke::new(width * map.scale, color32(*color)),
                    egui::StrokeKind::Middle,
                );
            }
            Annotation::Highlight { min, max, color } => {
                painter.rect_filled(rect(*min, *max), 0.0, color32(*color));
            }
            Annotation::Pixelate { min, max, .. } => {
                // Baked into the texture once committed; only the drag outline is drawn live.
                if preview {
                    painter.rect_stroke(
                        rect(*min, *max),
                        0.0,
                        egui::Stroke::new(1.5, egui::Color32::WHITE),
                        egui::StrokeKind::Middle,
                    );
                }
            }
            Annotation::Text {
                pos,
                text,
                color,
                size,
            } => {
                painter.text(
                    s(*pos),
                    egui::Align2::LEFT_TOP,
                    text,
                    egui::FontId::proportional(size * map.scale),
                    color32(*color),
                );
            }
        }
    }

    /// Draw the editor into `ui` and handle input. Returns the user's final
    /// decision once they make one.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<Event> {
        let ctx = ui.ctx().clone();
        let editing = self.text.is_some();
        let mut event = egui::Panel::top("looma-toolbar")
            .show(ui, |ui| self.toolbar(ui))
            .inner;

        let avail = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(avail, egui::Sense::click_and_drag());
        let painter = ui.painter().clone();
        painter.rect_filled(avail, 0.0, egui::Color32::from_gray(24));

        let map = fit(avail.shrink(12.0), self.size, 1.0 / ctx.pixels_per_point());
        let img_rect = map.screen_rect(self.size);
        self.sync_texture();
        painter.image(
            self.texture.id(),
            img_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );

        let clipped = painter.with_clip_rect(img_rect);
        for a in &self.annotations[pixelate_prefix(&self.annotations)..] {
            Self::paint(&clipped, map, a, false);
        }

        // Pointer interaction.
        let pointer = response
            .interact_pointer_pos()
            .or_else(|| ctx.input(|i| i.pointer.latest_pos()));
        if self.tool != Tool::Text {
            if response.drag_started() {
                self.drag_start = pointer.map(|p| map.to_image(p));
            }
            if let (Some(start), Some(now)) = (self.drag_start, pointer.map(|p| map.to_image(p))) {
                if response.dragged()
                    && let Some(a) = drag_annotation(self.tool, start, now, self.style, self.size)
                {
                    Self::paint(&clipped, map, &a, true);
                }
                if response.drag_stopped() {
                    if let Some(a) = drag_annotation(self.tool, start, now, self.style, self.size) {
                        self.annotations.push(a);
                    }
                    self.drag_start = None;
                }
            }
        } else if response.clicked()
            && let Some(p) = pointer
            && img_rect.contains(p)
        {
            self.commit_text();
            self.text = Some(PendingText {
                pos: map.to_image(p),
                value: String::new(),
                style: self.style,
                fresh: true,
            });
        }

        // Single-line text entry.
        let mut discard = false;
        let mut commit = false;
        if let Some(t) = &mut self.text {
            let font = egui::FontId::proportional((t.style.text_size() * map.scale).max(10.0));
            let height = font.size * 1.6;

            // Grip left of the box: drag it to move the text while typing.
            let grip_at = |at: egui::Pos2| {
                egui::Rect::from_min_size(
                    at - egui::vec2(GRIP_W + 4.0, 0.0),
                    egui::vec2(GRIP_W, height),
                )
            };
            let grip = ui
                .interact(
                    grip_at(map.to_screen(t.pos)),
                    egui::Id::unique("looma-text-grip"),
                    egui::Sense::drag(),
                )
                .on_hover_cursor(egui::CursorIcon::Grab);
            if grip.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                t.pos = move_text(t.pos, grip.drag_delta() / map.scale, self.size);
            }
            let held = grip.is_pointer_button_down_on() || grip.dragged() || grip.drag_stopped();

            let at = map.to_screen(t.pos);
            paint_grip(ui.painter(), grip_at(at), held || grip.hovered());

            let area = egui::Rect::from_min_size(at, egui::vec2(260.0, height));
            let edit = egui::TextEdit::singleline(&mut t.value)
                .id(egui::Id::unique("looma-text"))
                .font(font)
                .text_color(color32(t.style.rgba()));
            let resp = ui.put(area, edit);
            if t.fresh || held {
                // Pressing the grip takes focus from the box; hand it back.
                resp.request_focus();
                t.fresh = false;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                discard = true;
            } else if resp.lost_focus() && !held {
                commit = true;
            }
        }
        if discard {
            self.text = None;
        } else if commit {
            self.commit_text();
        }

        // Keyboard shortcuts never fire while a text box was active this frame.
        if !editing {
            let (copy, save, pin, cancel, undo, tool) = ctx.input(|i| {
                let cmd = i.modifiers.command;
                (
                    i.key_pressed(egui::Key::Enter)
                        || (cmd && i.key_pressed(egui::Key::C))
                        || i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                    cmd && i.key_pressed(egui::Key::S),
                    cmd && i.key_pressed(egui::Key::P),
                    i.key_pressed(egui::Key::Escape),
                    cmd && i.key_pressed(egui::Key::Z),
                    if cmd || i.modifiers.alt {
                        None
                    } else {
                        TOOLS
                            .iter()
                            .find(|(_, _, _, k)| i.key_pressed(*k))
                            .map(|(t, _, _, _)| *t)
                    },
                )
            });
            if let Some(t) = tool {
                self.tool = t;
            }
            if undo {
                self.annotations.pop();
            }
            event = event.or(if cancel {
                Some(Event::Cancel)
            } else if save {
                Some(Event::Save)
            } else if pin {
                Some(Event::Pin)
            } else if copy {
                Some(Event::Copy)
            } else {
                None
            });
        }
        painter.text(
            avail.center_bottom() - egui::vec2(0.0, 8.0),
            egui::Align2::CENTER_BOTTOM,
            "A R T P H tools · Cmd+Z undo · Enter/Cmd+C copy · Cmd+S save · Cmd+P pin · Esc back",
            egui::FontId::proportional(13.0),
            egui::Color32::from_gray(200),
        );

        if event.is_some() {
            self.commit_text();
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Style = Style { color: 0, width: 1 };
    const IMG: [u32; 2] = [200, 100];

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> egui::Rect {
        egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1))
    }

    #[test]
    fn move_text_shifts_and_stays_inside_image() {
        assert_eq!(move_text((10.0, 10.0), egui::vec2(5.0, -3.0), IMG), (15.0, 7.0));
        assert_eq!(move_text((10.0, 10.0), egui::vec2(-50.0, 900.0), IMG), (0.0, IMG[1] as f32));
    }

    #[test]
    fn fit_scales_down_and_centers() {
        let m = fit(rect(0.0, 0.0, 100.0, 100.0), IMG, 1.0);
        assert_eq!(m.scale, 0.5);
        assert_eq!(m.screen_rect(IMG), rect(0.0, 25.0, 100.0, 75.0));
    }

    #[test]
    fn fit_never_exceeds_max_scale() {
        let m = fit(rect(0.0, 0.0, 1000.0, 1000.0), IMG, 0.5);
        assert_eq!(m.scale, 0.5);
        assert_eq!(m.screen_rect(IMG), rect(450.0, 475.0, 550.0, 525.0));
    }

    #[test]
    fn fit_respects_avail_offset() {
        let m = fit(rect(10.0, 40.0, 210.0, 140.0), IMG, 1.0);
        assert_eq!(m.screen_rect(IMG), rect(10.0, 40.0, 210.0, 140.0));
    }

    #[test]
    fn map_roundtrips() {
        let m = fit(rect(10.0, 40.0, 110.0, 140.0), IMG, 1.0);
        assert_eq!(m.to_screen((0.0, 0.0)), egui::pos2(10.0, 65.0));
        assert_eq!(m.to_screen((200.0, 100.0)), egui::pos2(110.0, 115.0));
        assert_eq!(m.to_image(egui::pos2(60.0, 90.0)), (100.0, 50.0));
    }

    #[test]
    fn clamp_point_stays_inside_image() {
        assert_eq!(clamp_point((-5.0, 120.0), IMG), (0.0, 100.0));
        assert_eq!(clamp_point((50.0, 20.0), IMG), (50.0, 20.0));
    }

    #[test]
    fn style_resolves_palette_and_sizes() {
        assert_eq!(S.rgba(), PALETTE[0]);
        assert_eq!(S.stroke(), 6.0);
        assert_eq!(S.text_size(), 28.0);
    }

    #[test]
    fn drag_builds_arrow() {
        let a = drag_annotation(Tool::Arrow, (10.0, 10.0), (60.0, 40.0), S, IMG).unwrap();
        assert_eq!(
            a,
            Annotation::Arrow {
                from: (10.0, 10.0),
                to: (60.0, 40.0),
                color: PALETTE[0],
                width: 6.0
            }
        );
    }

    #[test]
    fn drag_normalizes_rect_corners() {
        let a = drag_annotation(Tool::Rect, (60.0, 40.0), (10.0, 10.0), S, IMG).unwrap();
        assert_eq!(
            a,
            Annotation::Rect {
                min: (10.0, 10.0),
                max: (60.0, 40.0),
                color: PALETTE[0],
                width: 6.0
            }
        );
    }

    #[test]
    fn drag_highlight_uses_translucent_color() {
        let a = drag_annotation(
            Tool::Highlight,
            (0.0, 0.0),
            (50.0, 20.0),
            Style { color: 1, width: 0 },
            IMG,
        )
        .unwrap();
        let [r, g, b, _] = PALETTE[1];
        assert_eq!(
            a,
            Annotation::Highlight {
                min: (0.0, 0.0),
                max: (50.0, 20.0),
                color: [r, g, b, HIGHLIGHT_ALPHA]
            }
        );
    }

    #[test]
    fn drag_pixelate_uses_block_size() {
        let a = drag_annotation(Tool::Pixelate, (5.0, 5.0), (80.0, 60.0), S, IMG).unwrap();
        assert_eq!(
            a,
            Annotation::Pixelate {
                min: (5.0, 5.0),
                max: (80.0, 60.0),
                block: PIXELATE_BLOCK
            }
        );
    }

    #[test]
    fn drag_is_clamped_to_image() {
        let a = drag_annotation(Tool::Rect, (-20.0, -20.0), (500.0, 500.0), S, IMG).unwrap();
        assert_eq!(
            a,
            Annotation::Rect {
                min: (0.0, 0.0),
                max: (200.0, 100.0),
                color: PALETTE[0],
                width: 6.0
            }
        );
    }

    #[test]
    fn tiny_drags_and_text_tool_make_nothing() {
        assert_eq!(
            drag_annotation(Tool::Arrow, (10.0, 10.0), (11.0, 11.0), S, IMG),
            None
        );
        assert_eq!(
            drag_annotation(Tool::Rect, (10.0, 10.0), (50.0, 11.0), S, IMG),
            None
        );
        assert_eq!(
            drag_annotation(Tool::Text, (10.0, 10.0), (50.0, 50.0), S, IMG),
            None
        );
    }

    #[test]
    fn text_annotation_trims_blank_and_sizes() {
        assert_eq!(text_annotation((5.0, 5.0), "   ", S, IMG), None);
        assert_eq!(
            text_annotation((5.0, 5.0), "hi", S, IMG),
            Some(Annotation::Text {
                pos: (5.0, 5.0),
                text: "hi".into(),
                color: PALETTE[0],
                size: 28.0
            })
        );
    }

    #[test]
    fn pixelate_prefix_covers_last_pixelate() {
        let px = Annotation::Pixelate {
            min: (0.0, 0.0),
            max: (5.0, 5.0),
            block: 4,
        };
        let tx = Annotation::Text {
            pos: (0.0, 0.0),
            text: "a".into(),
            color: PALETTE[0],
            size: 10.0,
        };
        assert_eq!(pixelate_prefix(&[]), 0);
        assert_eq!(pixelate_prefix(std::slice::from_ref(&tx)), 0);
        assert_eq!(pixelate_prefix(&[tx.clone(), px.clone(), tx.clone()]), 2);
        assert_eq!(pixelate_prefix(&[px.clone(), tx.clone(), px]), 3);
    }

    #[test]
    fn arrow_geometry_head_points_at_target() {
        let (base, [tip, b1, b2]) = arrow_geometry((0.0, 0.0), (100.0, 0.0), 6.0).unwrap();
        assert_eq!(tip, (100.0, 0.0));
        assert_eq!(base, (70.0, 0.0));
        assert_eq!(b1, (70.0, 18.0));
        assert_eq!(b2, (70.0, -18.0));
        assert_eq!(arrow_geometry((1.0, 1.0), (1.2, 1.0), 6.0), None);
    }
}
