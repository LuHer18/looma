//! Annotation model and a tiny CPU rasterizer that burns annotations into an
//! image. Coordinates are in pixels of the cropped image. Annotations are
//! applied in order, so later ones draw over (or pixelate) earlier ones.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use image::{Rgba, RgbaImage};

pub type Color = [u8; 4];
pub type Point = (f32, f32);

#[derive(Debug, Clone, PartialEq)]
pub enum Annotation {
    Arrow {
        from: Point,
        to: Point,
        color: Color,
        width: f32,
    },
    Rect {
        min: Point,
        max: Point,
        color: Color,
        width: f32,
    },
    Highlight {
        min: Point,
        max: Point,
        color: Color,
    },
    Pixelate {
        min: Point,
        max: Point,
        block: u32,
    },
    Text {
        pos: Point,
        text: String,
        color: Color,
        size: f32,
    },
}

/// Font used for text annotations (bundled with egui, no extra file).
pub const FONT: &[u8] = epaint_default_fonts::UBUNTU_LIGHT;

/// Return `base` with every annotation burned in.
pub fn flatten(base: &RgbaImage, annotations: &[Annotation]) -> RgbaImage {
    let mut img = base.clone();
    for a in annotations {
        match a {
            Annotation::Arrow {
                from,
                to,
                color,
                width,
            } => draw_arrow(&mut img, *from, *to, *color, *width),
            Annotation::Rect {
                min,
                max,
                color,
                width,
            } => {
                let (a, b, c, d) = (*min, (max.0, min.1), *max, (min.0, max.1));
                for (p, q) in [(a, b), (b, c), (c, d), (d, a)] {
                    draw_segment(&mut img, p, q, *width, *color);
                }
            }
            Annotation::Highlight { min, max, color } => {
                let (x0, y0, x1, y1) = pixel_bounds(&img, *min, *max);
                for y in y0..y1 {
                    for x in x0..x1 {
                        blend(&mut img, x, y, *color, 1.0);
                    }
                }
            }
            Annotation::Pixelate { min, max, block } => {
                pixelate(&mut img, *min, *max, (*block).max(1))
            }
            Annotation::Text {
                pos,
                text,
                color,
                size,
            } => draw_text(&mut img, *pos, text, *color, *size),
        }
    }
    img
}

/// Integer pixel bounds `[x0, x1) x [y0, y1)` of a rectangle, normalized and clamped.
fn pixel_bounds(img: &RgbaImage, a: Point, b: Point) -> (i64, i64, i64, i64) {
    let clamp_x = |v: f32| (v.round() as i64).clamp(0, i64::from(img.width()));
    let clamp_y = |v: f32| (v.round() as i64).clamp(0, i64::from(img.height()));
    let (x0, x1) = (clamp_x(a.0.min(b.0)), clamp_x(a.0.max(b.0)));
    let (y0, y1) = (clamp_y(a.1.min(b.1)), clamp_y(a.1.max(b.1)));
    (x0, y0, x1, y1)
}

/// Source-over blend of `color` with extra `coverage` (0..=1) at (x, y).
fn blend(img: &mut RgbaImage, x: i64, y: i64, color: Color, coverage: f32) {
    if x < 0 || y < 0 || x >= i64::from(img.width()) || y >= i64::from(img.height()) {
        return;
    }
    let a = f32::from(color[3]) / 255.0 * coverage.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let px = img.get_pixel_mut(x as u32, y as u32);
    for i in 0..3 {
        px.0[i] = (f32::from(px.0[i]) * (1.0 - a) + f32::from(color[i]) * a).round() as u8;
    }
    px.0[3] = (f32::from(px.0[3]) + (255.0 - f32::from(px.0[3])) * a).round() as u8;
}

/// Anti-aliased thick segment with round caps.
fn draw_segment(img: &mut RgbaImage, p: Point, q: Point, width: f32, color: Color) {
    let r = width / 2.0;
    let pad = r + 1.0;
    let (x0, x1) = (
        (p.0.min(q.0) - pad).floor() as i64,
        (p.0.max(q.0) + pad).ceil() as i64,
    );
    let (y0, y1) = (
        (p.1.min(q.1) - pad).floor() as i64,
        (p.1.max(q.1) + pad).ceil() as i64,
    );
    for y in y0..y1 {
        for x in x0..x1 {
            let d = dist_to_segment((x as f32 + 0.5, y as f32 + 0.5), p, q);
            blend(img, x, y, color, r - d + 0.5);
        }
    }
}

fn dist_to_segment(c: Point, p: Point, q: Point) -> f32 {
    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((c.0 - p.0) * dx + (c.1 - p.1) * dy) / len2).clamp(0.0, 1.0)
    };
    let (ex, ey) = (p.0 + t * dx - c.0, p.1 + t * dy - c.1);
    (ex * ex + ey * ey).sqrt()
}

/// Shaft plus a filled triangular head that scales with the stroke width.
fn draw_arrow(img: &mut RgbaImage, from: Point, to: Point, color: Color, width: f32) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let head_len = (width * 5.0).max(14.0).min(len);
    let half = head_len * 0.6;
    let base = (to.0 - ux * head_len, to.1 - uy * head_len);
    draw_segment(img, from, (base.0 + ux, base.1 + uy), width, color);
    let b1 = (base.0 - uy * half, base.1 + ux * half);
    let b2 = (base.0 + uy * half, base.1 - ux * half);
    fill_triangle(img, [to, b1, b2], color);
}

/// Anti-aliased convex triangle (coverage from distance to the nearest edge).
fn fill_triangle(img: &mut RgbaImage, v: [Point; 3], color: Color) {
    let xs = v.map(|p| p.0);
    let ys = v.map(|p| p.1);
    let x0 = xs.iter().cloned().fold(f32::MAX, f32::min).floor() as i64 - 1;
    let x1 = xs.iter().cloned().fold(f32::MIN, f32::max).ceil() as i64 + 1;
    let y0 = ys.iter().cloned().fold(f32::MAX, f32::min).floor() as i64 - 1;
    let y1 = ys.iter().cloned().fold(f32::MIN, f32::max).ceil() as i64 + 1;
    // Signed distance to edge (a, b), positive on the side of `inside`.
    let edge = |a: Point, b: Point, inside: Point, c: Point| {
        let (nx, ny) = (a.1 - b.1, b.0 - a.0);
        let n = (nx * nx + ny * ny).sqrt().max(f32::EPSILON);
        let side = |p: Point| ((p.0 - a.0) * nx + (p.1 - a.1) * ny) / n;
        side(c) * side(inside).signum()
    };
    for y in y0..y1 {
        for x in x0..x1 {
            let c = (x as f32 + 0.5, y as f32 + 0.5);
            let d = edge(v[0], v[1], v[2], c)
                .min(edge(v[1], v[2], v[0], c))
                .min(edge(v[2], v[0], v[1], c));
            blend(img, x, y, color, d + 0.5);
        }
    }
}

/// Replace each `block`-sized cell inside the region with its average color.
fn pixelate(img: &mut RgbaImage, min: Point, max: Point, block: u32) {
    let (x0, y0, x1, y1) = pixel_bounds(img, min, max);
    let block = i64::from(block);
    let mut by = y0;
    while by < y1 {
        let mut bx = x0;
        while bx < x1 {
            let (ex, ey) = ((bx + block).min(x1), (by + block).min(y1));
            let mut sum = [0u64; 4];
            for y in by..ey {
                for x in bx..ex {
                    let p = img.get_pixel(x as u32, y as u32).0;
                    for i in 0..4 {
                        sum[i] += u64::from(p[i]);
                    }
                }
            }
            let n = ((ex - bx) * (ey - by)) as u64;
            let avg = Rgba(sum.map(|s| ((s + n / 2) / n) as u8));
            for y in by..ey {
                for x in bx..ex {
                    img.put_pixel(x as u32, y as u32, avg);
                }
            }
            bx += block;
        }
        by += block;
    }
}

/// Draw (possibly multi-line) text with its top-left corner at `pos`.
fn draw_text(img: &mut RgbaImage, pos: Point, text: &str, color: Color, size: f32) {
    let Ok(font) = FontRef::try_from_slice(FONT) else {
        return;
    };
    let sf = font.as_scaled(PxScale::from(size));
    let mut baseline = pos.1 + sf.ascent();
    for line in text.lines() {
        let mut x = pos.0;
        let mut prev = None;
        for ch in line.chars() {
            let id = sf.glyph_id(ch);
            if let Some(p) = prev {
                x += sf.kern(p, id);
            }
            prev = Some(id);
            let glyph = id.with_scale_and_position(sf.scale(), ab_glyph::point(x, baseline));
            x += sf.h_advance(id);
            if let Some(outline) = font.outline_glyph(glyph) {
                let b = outline.px_bounds();
                outline.draw(|gx, gy, c| {
                    blend(
                        img,
                        b.min.x as i64 + i64::from(gx),
                        b.min.y as i64 + i64::from(gy),
                        color,
                        c,
                    );
                });
            }
        }
        baseline += sf.height() + sf.line_gap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = [255, 0, 0, 255];

    fn white(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]))
    }

    #[test]
    fn no_annotations_is_identity() {
        let base = RgbaImage::from_fn(8, 8, |x, y| Rgba([x as u8 * 30, y as u8 * 30, 7, 255]));
        assert_eq!(flatten(&base, &[]), base);
    }

    #[test]
    fn pixelate_averages_blocks_inside_region_only() {
        // 4x2 image: left 2x2 block is black/white checker, right half untouched.
        let base = RgbaImage::from_fn(4, 2, |x, y| {
            if x < 2 && (x + y) % 2 == 0 {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([200, 200, 200, 255])
            }
        });
        let out = flatten(
            &base,
            &[Annotation::Pixelate {
                min: (0.0, 0.0),
                max: (2.0, 2.0),
                block: 2,
            }],
        );
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            assert_eq!(out.get_pixel(x, y), &Rgba([100, 100, 100, 255]));
        }
        assert_eq!(out.get_pixel(2, 0), base.get_pixel(2, 0));
        assert_eq!(out.get_pixel(3, 1), base.get_pixel(3, 1));
    }

    #[test]
    fn highlight_blends_translucent_color() {
        let out = flatten(
            &white(4, 4),
            &[Annotation::Highlight {
                min: (1.0, 1.0),
                max: (3.0, 3.0),
                color: [255, 255, 0, 128],
            }],
        );
        let p = out.get_pixel(1, 1).0;
        assert_eq!((p[0], p[1], p[3]), (255, 255, 255));
        assert!((126..=128).contains(&p[2]), "blue was {}", p[2]);
        assert_eq!(out.get_pixel(0, 0), &Rgba([255, 255, 255, 255]));
        assert_eq!(out.get_pixel(3, 3), &Rgba([255, 255, 255, 255]));
    }

    #[test]
    fn rect_strokes_edges_not_center() {
        let out = flatten(
            &white(20, 20),
            &[Annotation::Rect {
                min: (2.0, 2.0),
                max: (18.0, 18.0),
                color: RED,
                width: 2.0,
            }],
        );
        assert_eq!(out.get_pixel(10, 2), &Rgba(RED));
        assert_eq!(out.get_pixel(2, 10), &Rgba(RED));
        assert_eq!(out.get_pixel(10, 10), &Rgba([255, 255, 255, 255]));
        assert_eq!(out.get_pixel(10, 6), &Rgba([255, 255, 255, 255]));
    }

    #[test]
    fn arrow_draws_shaft_and_head() {
        let out = flatten(
            &white(60, 20),
            &[Annotation::Arrow {
                from: (2.0, 10.0),
                to: (58.0, 10.0),
                color: RED,
                width: 3.0,
            }],
        );
        assert_eq!(out.get_pixel(20, 10), &Rgba(RED), "shaft");
        assert_eq!(out.get_pixel(50, 6), &Rgba(RED), "head wider than shaft");
        assert_eq!(
            out.get_pixel(20, 2),
            &Rgba([255, 255, 255, 255]),
            "away from arrow"
        );
    }

    #[test]
    fn text_draws_inside_its_box_only() {
        let base = white(80, 40);
        let out = flatten(
            &base,
            &[Annotation::Text {
                pos: (4.0, 4.0),
                text: "Hi".into(),
                color: RED,
                size: 24.0,
            }],
        );
        let changed: Vec<(u32, u32)> = out
            .enumerate_pixels()
            .filter(|(x, y, p)| *p != base.get_pixel(*x, *y))
            .map(|(x, y, _)| (x, y))
            .collect();
        assert!(!changed.is_empty(), "text drew nothing");
        assert!(
            changed
                .iter()
                .all(|&(x, y)| (4..40).contains(&x) && (4..32).contains(&y)),
            "text escaped its box"
        );
    }

    #[test]
    fn empty_text_changes_nothing() {
        let base = white(10, 10);
        let out = flatten(
            &base,
            &[Annotation::Text {
                pos: (1.0, 1.0),
                text: String::new(),
                color: RED,
                size: 12.0,
            }],
        );
        assert_eq!(out, base);
    }
}
