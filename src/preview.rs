//! Preview card shown after a region capture (`looma preview -`): a small
//! floating, always-on-top card in the bottom-left corner with a thumbnail and
//! actions: edit, copy, save, OCR (copy the text) and pin.
//!
//! It runs in its own process so the capture process (holding the full-screen
//! screenshot and its GPU texture) can exit right away. The card does not take
//! focus when it appears, so the app the user was in keeps it and the
//! already-copied capture can be pasted at once.
//!
//! On macOS the card puts the capture on the clipboard as a promise and closes
//! itself once an app pastes it (see `pasteboard`).

use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use image::RgbaImage;

use crate::capture;
use crate::editor::{self, Editor};
use crate::overlay::{self, Action, Outcome};

const CARD_W: f32 = 320.0;
const PAD: f32 = 12.0;
const HEADER_H: f32 = 30.0;
const BAR_H: f32 = 50.0;
const THUMB_MAX_H: f32 = 190.0;
const THUMB_MIN_H: f32 = 60.0;
/// Gap between the card and the edges of the screen's work area.
const MARGIN: f32 = 16.0;
const RADIUS: u8 = 18;

const BG: Color32 = Color32::from_rgba_premultiplied(36, 36, 39, 248);
const BORDER: Color32 = Color32::from_gray(72);
const ICON: Color32 = Color32::from_gray(225);
const MUTED: Color32 = Color32::from_gray(140);
const HOVER: Color32 = Color32::from_gray(62);

/// Thumbnail size (points) for an image of `px` pixels: fills the card width,
/// at most `THUMB_MAX_H` tall, never enlarged past 1 point per pixel.
pub fn thumb_size(px: [u32; 2]) -> Vec2 {
    let (w, h) = (px[0].max(1) as f32, px[1].max(1) as f32);
    let max_w = CARD_W - 2.0 * PAD;
    let scale = (max_w / w).min(THUMB_MAX_H / h).min(1.0);
    vec2(w * scale, h * scale)
}

/// Whole card size (points) for an image of `px` pixels.
pub fn card_size(px: [u32; 2]) -> Vec2 {
    let thumb_h = thumb_size(px).y.max(THUMB_MIN_H);
    vec2(CARD_W, HEADER_H + thumb_h + BAR_H + PAD / 2.0)
}

/// Top-left corner that puts a `size` card in the bottom-left of `area`.
pub fn bottom_left(area: Rect, size: Vec2) -> Pos2 {
    pos2(
        area.min.x + MARGIN,
        (area.max.y - size.y - MARGIN).max(area.min.y),
    )
}

/// Editor window size (points): the image at 1:1 plus room for the toolbar,
/// scaled down to fit in 85% of `area`, and never smaller than 560x380.
pub fn editor_size(px: [u32; 2], ppp: f32, area: Vec2) -> Vec2 {
    let chrome = vec2(24.0, 24.0 + 44.0);
    let want = vec2(px[0] as f32 / ppp, px[1] as f32 / ppp) + chrome;
    let max = area * 0.85;
    vec2(want.x.min(max.x), want.y.min(max.y)).max(vec2(560.0, 380.0))
}

/// Show the preview card for `img`; blocks until it is closed.
pub fn run(img: RgbaImage) -> Result<(), String> {
    let px = [img.width(), img.height()];
    let size = card_size(px);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("looma")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_active(false)
        .with_inner_size(size);
    let placed = crate::platform::work_area().map(|area| bottom_left(area, size));
    if let Some(pos) = placed {
        viewport = viewport.with_position(pos);
    }
    let options = eframe::NativeOptions {
        viewport,
        event_loop_builder: Some(Box::new(|_builder| {
            #[cfg(target_os = "macos")]
            {
                use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
                // No Dock icon, and do not steal focus from the app the user is in.
                _builder.with_activation_policy(ActivationPolicy::Accessory);
                _builder.with_activate_ignoring_other_apps(false);
            }
        })),
        ..Default::default()
    };
    let pixels =
        egui::ColorImage::from_rgba_unmultiplied([px[0] as usize, px[1] as usize], img.as_raw());
    eframe::run_native(
        "looma preview",
        options,
        Box::new(move |cc| {
            let thumb = cc
                .egui_ctx
                .load_texture("preview", pixels, egui::TextureOptions::LINEAR);
            #[cfg(target_os = "macos")]
            let promise = {
                let ctx = cc.egui_ctx.clone();
                crate::pin::encode_png(&img)
                    .and_then(|png| {
                        crate::pasteboard::promise_png(&png, move || ctx.request_repaint())
                    })
                    .inspect_err(|e| {
                        eprintln!("warning: {e}; copying directly");
                        if let Err(e) = crate::clip::copy(&img) {
                            eprintln!("error: {e}");
                        }
                    })
                    .ok()
            };
            Ok(Box::new(Card {
                #[cfg(target_os = "macos")]
                promise,
                img,
                thumb,
                placed: placed.is_some(),
                mode: Mode::Card,
                card_pos: placed,
                ocr: None,
                status: None,
                close_at: None,
            }))
        }),
    )
    .map_err(|e| format!("preview: {e}"))
}

enum Mode {
    Card,
    Edit(Box<Editor>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Button {
    Edit,
    Copy,
    Save,
    Ocr,
    Pin,
}

const BUTTONS: [(Button, &str); 5] = [
    (Button::Edit, "Edit (E)"),
    (Button::Copy, "Copy (Cmd+C)"),
    (Button::Save, "Save (Cmd+S)"),
    (Button::Ocr, "Copy text (O)"),
    (Button::Pin, "Pin (Cmd+P)"),
];

struct Card {
    /// The capture promised on the clipboard; pasting it closes the card.
    #[cfg(target_os = "macos")]
    promise: Option<crate::pasteboard::Promise>,
    img: RgbaImage,
    thumb: egui::TextureHandle,
    /// Whether the window has been put in its corner yet.
    placed: bool,
    mode: Mode,
    /// Where the card was before switching to the editor (to go back there).
    card_pos: Option<Pos2>,
    ocr: Option<JoinHandle<Result<String, String>>>,
    /// A short message shown in the header (OCR result, errors).
    status: Option<String>,
    /// Close the window at this instant (after showing a final status).
    close_at: Option<Instant>,
}

impl eframe::App for Card {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        #[cfg(target_os = "macos")]
        if let Some(p) = &self.promise {
            p.settle();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Pasted somewhere: the card has done its job (not while editing).
        #[cfg(target_os = "macos")]
        if matches!(self.mode, Mode::Card) && self.promise.as_ref().is_some_and(|p| p.pasted()) {
            println!("pasted; closing preview");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if let Some(at) = self.close_at {
            if Instant::now() >= at {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(at - Instant::now());
            }
        }
        if !self.placed {
            // No work area from the OS: use the monitor size once it is known.
            if let Some(monitor) = ctx.input(|i| i.viewport().monitor_size) {
                let area = Rect::from_min_size(Pos2::ZERO, monitor - vec2(0.0, 32.0));
                let pos = bottom_left(area, card_size(self.px()));
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                self.card_pos = Some(pos);
                self.placed = true;
            }
        }
        self.poll_ocr(&ctx);
        if let Mode::Edit(editor) = &mut self.mode {
            let view = ui.max_rect();
            ui.painter()
                .rect_filled(view, RADIUS / 2, Color32::from_gray(24));
            if let Some(ev) = editor.show(ui) {
                let annotations = editor.annotations().to_vec();
                let action = match ev {
                    editor::Event::Copy => Some(Action::Copy),
                    editor::Event::Save => Some(Action::Save),
                    editor::Event::Pin => Some(Action::Pin),
                    editor::Event::Cancel => None,
                };
                match action {
                    Some(action) => self.finish(&ctx, action, annotations),
                    None => self.back_to_card(&ctx),
                }
            }
            return;
        }
        if let Some(b) = self.card_ui(ui) {
            self.press(&ctx, b);
        }
    }
}

impl Card {
    fn px(&self) -> [u32; 2] {
        [self.img.width(), self.img.height()]
    }

    fn full_rect(&self) -> capture::Rect {
        capture::Rect {
            x: 0,
            y: 0,
            w: i64::from(self.img.width()),
            h: i64::from(self.img.height()),
        }
    }

    /// Run `action` on the image (with `annotations`) and close the card.
    fn finish(
        &mut self,
        ctx: &egui::Context,
        action: Action,
        annotations: Vec<crate::annotate::Annotation>,
    ) {
        let outcome = Outcome {
            action,
            rect: self.full_rect(),
            annotations,
        };
        match overlay::apply(outcome, &self.img) {
            Ok(msg) => {
                println!("{msg}");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => {
                eprintln!("error: {e}");
                self.status = Some(e);
                if matches!(self.mode, Mode::Edit(_)) {
                    self.back_to_card(ctx);
                }
            }
        }
    }

    fn press(&mut self, ctx: &egui::Context, button: Button) {
        match button {
            Button::Edit => self.open_editor(ctx),
            Button::Copy => self.finish(ctx, Action::Copy, Vec::new()),
            Button::Save => self.finish(ctx, Action::Save, Vec::new()),
            Button::Pin => self.finish(ctx, Action::Pin, Vec::new()),
            Button::Ocr if self.ocr.is_none() => match crate::pin::encode_png(&self.img) {
                Ok(png) => {
                    self.status = Some("Recognizing text…".into());
                    self.ocr = Some(std::thread::spawn(move || crate::ocr::recognize(&png)));
                }
                Err(e) => self.status = Some(e),
            },
            Button::Ocr => {}
        }
    }

    fn poll_ocr(&mut self, ctx: &egui::Context) {
        let Some(job) = self.ocr.take_if(|j| j.is_finished()) else {
            if self.ocr.is_some() {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            return;
        };
        let result = job
            .join()
            .unwrap_or_else(|_| Err("ocr: crashed".into()))
            .and_then(|text| {
                if text.trim().is_empty() {
                    Err("No text found".into())
                } else {
                    crate::clip::copy_text(&text).map(|()| text)
                }
            });
        match result {
            Ok(text) => {
                println!("copied {} characters of text", text.chars().count());
                self.status = Some("Text copied ✓".into());
                self.close_at = Some(Instant::now() + Duration::from_millis(900));
            }
            Err(e) => self.status = Some(e),
        }
    }

    fn open_editor(&mut self, ctx: &egui::Context) {
        self.card_pos = ctx
            .input(|i| i.viewport().outer_rect)
            .map(|r| r.min)
            .or(self.card_pos);
        let area = crate::platform::work_area().or_else(|| {
            ctx.input(|i| i.viewport().monitor_size)
                .map(|m| Rect::from_min_size(Pos2::ZERO, m))
        });
        let area = area.unwrap_or(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0)));
        let size = editor_size(self.px(), ctx.pixels_per_point(), area.size());
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(
            area.center() - size / 2.0,
        ));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.status = None;
        self.mode = Mode::Edit(Box::new(Editor::new(ctx, self.img.clone())));
    }

    fn back_to_card(&mut self, ctx: &egui::Context) {
        self.mode = Mode::Card;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(card_size(self.px())));
        if let Some(pos) = self.card_pos {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
        }
    }

    /// Draw the card; returns the button the user pressed (click or key).
    fn card_ui(&mut self, ui: &mut egui::Ui) -> Option<Button> {
        let ctx = ui.ctx().clone();
        let view = ui.max_rect();
        let card = view.shrink(0.5);
        let painter = ui.painter().clone();
        painter.rect(
            card,
            RADIUS,
            BG,
            Stroke::new(1.0, BORDER),
            egui::StrokeKind::Inside,
        );

        // The whole card drags the window; widgets added later sit on top.
        let body = ui.interact(
            view,
            egui::Id::unique("card"),
            egui::Sense::click_and_drag(),
        );
        if body.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        // Header: close button, drag handle, status.
        let header = Rect::from_min_size(view.min, vec2(view.width(), HEADER_H));
        let close = Rect::from_center_size(
            pos2(header.min.x + 24.0, header.center().y + 2.0),
            vec2(24.0, 24.0),
        );
        let close_resp = ui
            .interact(close, egui::Id::unique("close"), egui::Sense::click())
            .on_hover_text("Close (Esc)");
        if close_resp.hovered() {
            painter.circle_filled(close.center(), 11.0, HOVER);
        }
        draw_close(&painter, close.center());
        match &self.status {
            Some(msg) => {
                painter.text(
                    pos2(header.center().x, header.center().y + 2.0),
                    egui::Align2::CENTER_CENTER,
                    msg,
                    egui::FontId::proportional(12.0),
                    ICON,
                );
            }
            None => draw_handle(&painter, pos2(header.center().x, header.center().y + 1.0)),
        }

        // Thumbnail, centred in its slot.
        let thumb = thumb_size(self.px());
        let slot = Rect::from_min_size(
            pos2(view.min.x + PAD, header.max.y),
            vec2(view.width() - 2.0 * PAD, thumb.y.max(THUMB_MIN_H)),
        );
        let thumb_rect = Rect::from_center_size(slot.center(), thumb);
        egui::Image::from_texture(&self.thumb)
            .corner_radius(6)
            .paint_at(ui, thumb_rect);

        // Action bar.
        let bar = Rect::from_min_max(
            pos2(view.min.x + PAD, slot.max.y),
            pos2(view.max.x - PAD, view.max.y - PAD / 2.0),
        );
        let step = bar.width() / BUTTONS.len() as f32;
        let mut pressed = None;
        for (i, (button, tip)) in BUTTONS.iter().enumerate() {
            let c = pos2(bar.min.x + step * (i as f32 + 0.5), bar.center().y);
            let hit = Rect::from_center_size(c, vec2(38.0, 38.0));
            let busy = *button == Button::Ocr && self.ocr.is_some();
            let resp = ui
                .interact(hit, egui::Id::unique(tip), egui::Sense::click())
                .on_hover_text(*tip);
            if resp.hovered() && !busy {
                painter.rect_filled(hit, 9, HOVER);
            }
            let color = if busy { MUTED } else { ICON };
            draw_icon(&painter, *button, c, color);
            if resp.clicked() {
                pressed = Some(*button);
            }
        }

        let keys = ctx.input(|i| {
            let cmd = i.modifiers.command;
            if i.key_pressed(egui::Key::Escape) {
                return Err(());
            }
            Ok(if cmd && i.key_pressed(egui::Key::C) {
                Some(Button::Copy)
            } else if cmd && i.key_pressed(egui::Key::S) {
                Some(Button::Save)
            } else if cmd && i.key_pressed(egui::Key::P) {
                Some(Button::Pin)
            } else if !cmd && i.key_pressed(egui::Key::E) {
                Some(Button::Edit)
            } else if !cmd && i.key_pressed(egui::Key::O) {
                Some(Button::Ocr)
            } else {
                None
            })
        });
        if close_resp.clicked() || keys.is_err() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return None;
        }
        pressed.or(keys.ok().flatten())
    }
}

fn line(p: &egui::Painter, a: Pos2, b: Pos2, color: Color32) {
    p.line_segment([a, b], Stroke::new(1.7, color));
}

fn draw_close(p: &egui::Painter, c: Pos2) {
    let d = 5.0;
    line(p, c + vec2(-d, -d), c + vec2(d, d), ICON);
    line(p, c + vec2(-d, d), c + vec2(d, -d), ICON);
}

/// Six-dot grip that hints the card can be dragged.
fn draw_handle(p: &egui::Painter, c: Pos2) {
    for row in [-2.5, 2.5] {
        for col in [-7.0, 0.0, 7.0] {
            p.circle_filled(c + vec2(col, row), 1.6, MUTED);
        }
    }
}

fn draw_icon(p: &egui::Painter, button: Button, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.7, color);
    let closed = |pts: Vec<Pos2>| egui::Shape::closed_line(pts, stroke);
    match button {
        Button::Edit => {
            // Pencil: a slanted body with a pointed tip at the bottom-left.
            let d = vec2(1.0, -1.0).normalized();
            let n = vec2(1.0, 1.0).normalized() * 2.6;
            let (a, b) = (c + vec2(-4.0, 4.0), c + vec2(6.0, -6.0));
            p.add(closed(vec![a + n, b + n, b - n, a - n, a - d * 4.5]));
            line(p, b - d * 3.0 + n, b - d * 3.0 - n, color);
        }
        Button::Copy => {
            let back = Rect::from_min_size(c + vec2(-7.0, -8.0), vec2(10.0, 12.0));
            let front = back.translate(vec2(4.0, 4.0));
            p.rect_stroke(back, 2, stroke, egui::StrokeKind::Middle);
            p.rect(front, 2, BG, stroke, egui::StrokeKind::Middle);
        }
        Button::Save => {
            // Floppy disk.
            let body = Rect::from_center_size(c, vec2(15.0, 15.0));
            p.rect_stroke(body, 3, stroke, egui::StrokeKind::Middle);
            let shutter = Rect::from_min_size(body.min + vec2(4.0, 0.0), vec2(7.0, 4.5));
            p.rect_stroke(shutter, 1, stroke, egui::StrokeKind::Middle);
            let label = Rect::from_min_max(body.min + vec2(3.5, 8.5), body.max - vec2(3.5, 0.0));
            p.rect_stroke(label, 1, stroke, egui::StrokeKind::Middle);
        }
        Button::Ocr => {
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
        Button::Pin => {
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_fills_width_and_caps_height() {
        assert_eq!(thumb_size([2960, 1000]), vec2(296.0, 100.0));
        let tall = thumb_size([400, 1600]);
        assert_eq!(tall.y, THUMB_MAX_H);
        assert!((tall.x / tall.y - 0.25).abs() < 1e-4);
        // Small captures are not enlarged.
        assert_eq!(thumb_size([100, 40]), vec2(100.0, 40.0));
    }

    #[test]
    fn card_keeps_room_for_tiny_thumbnails() {
        let tiny = card_size([20, 10]);
        assert_eq!(tiny.x, CARD_W);
        assert_eq!(tiny.y, HEADER_H + THUMB_MIN_H + BAR_H + PAD / 2.0);
    }

    #[test]
    fn card_sits_in_the_bottom_left_corner() {
        let area = Rect::from_min_size(pos2(0.0, 25.0), vec2(1440.0, 800.0));
        let pos = bottom_left(area, vec2(320.0, 300.0));
        assert_eq!(pos, pos2(MARGIN, 825.0 - 300.0 - MARGIN));
    }

    #[test]
    fn editor_window_fits_the_screen() {
        let area = vec2(1440.0, 900.0);
        assert_eq!(editor_size([400, 200], 2.0, area), vec2(560.0, 380.0));
        let big = editor_size([2940, 1912], 2.0, area);
        assert!(big.x <= 1440.0 * 0.85 + 0.01 && big.y <= 900.0 * 0.85 + 0.01);
    }
}
