//! Screen capture backend.
//!
//! `xcap` covers every target platform:
//! - macOS: CoreGraphics (needs the Screen Recording permission).
//! - Linux X11: XCB.
//! - Linux Wayland: GNOME Shell D-Bus, then xdg-desktop-portal Screenshot,
//!   then wlroots screencopy, in that order.

use image::RgbaImage;

/// One captured monitor, in global logical coordinates.
pub struct MonitorShot {
    pub x: i32,
    pub y: i32,
    pub scale: f32,
    pub is_primary: bool,
    pub image: RgbaImage,
}

/// A rectangle in image pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// Capture every connected monitor.
pub fn capture_monitors() -> Result<Vec<MonitorShot>, String> {
    let monitors = xcap::Monitor::all().map_err(|e| format!("listing monitors: {e}"))?;
    if monitors.is_empty() {
        return Err("no monitors found".into());
    }
    monitors
        .iter()
        .map(|m| {
            let err = |e: xcap::XCapError| format!("capturing monitor: {e}");
            Ok(MonitorShot {
                x: m.x().map_err(err)?,
                y: m.y().map_err(err)?,
                scale: m.scale_factor().map_err(err)?,
                is_primary: m.is_primary().unwrap_or(false),
                image: m.capture_image().map_err(err)?,
            })
        })
        .collect()
}

/// Pick the primary monitor, falling back to the first one.
pub fn primary(shots: Vec<MonitorShot>) -> Option<MonitorShot> {
    let idx = shots.iter().position(|s| s.is_primary).unwrap_or(0);
    shots.into_iter().nth(idx)
}

/// Crop `img` to `rect`, clamped to the image bounds. Negative sizes are
/// normalized (dragging up/left). Returns `None` if the result is empty.
pub fn crop(img: &RgbaImage, rect: Rect) -> Option<RgbaImage> {
    let (x0, x1) = ordered(rect.x, rect.w, img.width());
    let (y0, y1) = ordered(rect.y, rect.h, img.height());
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (x, y, w, h) = (x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
    Some(image::imageops::crop_imm(img, x, y, w, h).to_image())
}

/// Normalize a (start, size) span and clamp it to `0..=limit`.
fn ordered(start: i64, size: i64, limit: u32) -> (i64, i64) {
    let (a, b) = if size < 0 {
        (start + size, start)
    } else {
        (start, start + size)
    };
    let limit = i64::from(limit);
    (a.clamp(0, limit), b.clamp(0, limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn sample(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| Rgba([x as u8, y as u8, 0, 255]))
    }

    #[test]
    fn crop_inside_bounds_keeps_pixels() {
        let img = sample(10, 10);
        let out = crop(
            &img,
            Rect {
                x: 2,
                y: 3,
                w: 4,
                h: 5,
            },
        )
        .unwrap();
        assert_eq!(out.dimensions(), (4, 5));
        assert_eq!(out.get_pixel(0, 0), &Rgba([2, 3, 0, 255]));
        assert_eq!(out.get_pixel(3, 4), &Rgba([5, 7, 0, 255]));
    }

    #[test]
    fn crop_normalizes_negative_size() {
        let img = sample(10, 10);
        let out = crop(
            &img,
            Rect {
                x: 6,
                y: 8,
                w: -4,
                h: -5,
            },
        )
        .unwrap();
        assert_eq!(out.dimensions(), (4, 5));
        assert_eq!(out.get_pixel(0, 0), &Rgba([2, 3, 0, 255]));
    }

    #[test]
    fn crop_clamps_to_bounds() {
        let img = sample(10, 10);
        let out = crop(
            &img,
            Rect {
                x: -3,
                y: 7,
                w: 6,
                h: 10,
            },
        )
        .unwrap();
        assert_eq!(out.dimensions(), (3, 3));
        assert_eq!(out.get_pixel(0, 0), &Rgba([0, 7, 0, 255]));
    }

    #[test]
    fn crop_empty_or_outside_is_none() {
        let img = sample(10, 10);
        assert!(
            crop(
                &img,
                Rect {
                    x: 2,
                    y: 2,
                    w: 0,
                    h: 5
                }
            )
            .is_none()
        );
        assert!(
            crop(
                &img,
                Rect {
                    x: 20,
                    y: 0,
                    w: 5,
                    h: 5
                }
            )
            .is_none()
        );
    }
}
