//! Text recognition (OCR) for a captured image.
//!
//! - macOS: the built-in Vision framework (`VNRecognizeTextRequest`), no extra
//!   install.
//! - Linux: the `tesseract` command, if it is installed.

/// A recognized line of text and where it sits in the image (normalized,
/// origin at the top-left).
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub h: f64,
}

/// Join lines in reading order: top to bottom, and left to right for lines
/// whose vertical centres are within half a line height of each other.
pub fn reading_order(mut lines: Vec<Line>) -> String {
    lines.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut rows: Vec<Vec<Line>> = Vec::new();
    for line in lines {
        let centre = line.y + line.h / 2.0;
        match rows.last_mut() {
            Some(row)
                if {
                    let first = &row[0];
                    (first.y + first.h / 2.0 - centre).abs() < first.h.max(line.h) / 2.0
                } =>
            {
                row.push(line)
            }
            _ => rows.push(vec![line]),
        }
    }
    rows.into_iter()
        .map(|mut row| {
            row.sort_by(|a, b| a.x.total_cmp(&b.x));
            row.into_iter()
                .map(|l| l.text)
                .collect::<Vec<_>>()
                .join("  ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Recognize the text in a PNG image.
pub fn recognize(png: &[u8]) -> Result<String, String> {
    imp::recognize(png)
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2::AnyThread;
    use objc2_foundation::{NSArray, NSData, NSDictionary};
    use objc2_vision::{
        VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
    };

    use super::{Line, reading_order};

    pub fn recognize(png: &[u8]) -> Result<String, String> {
        let data = NSData::with_bytes(png);
        let handler = VNImageRequestHandler::initWithData_options(
            VNImageRequestHandler::alloc(),
            &data,
            &NSDictionary::new(),
        );
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setUsesLanguageCorrection(true);
        request.setAutomaticallyDetectsLanguage(true);
        let requests = NSArray::from_retained_slice(&[objc2::rc::Retained::into_super(
            objc2::rc::Retained::into_super(request.clone()),
        )]);
        let requests: &NSArray<VNRequest> = &requests;
        handler
            .performRequests_error(requests)
            .map_err(|e| format!("ocr: {}", e.localizedDescription()))?;
        let lines = request
            .results()
            .map(|obs| {
                obs.iter()
                    .filter_map(|o| {
                        let text = o.topCandidates(1).firstObject()?.string().to_string();
                        // SAFETY: boundingBox is a plain getter on a finished observation.
                        let b = unsafe { o.boundingBox() };
                        Some(Line {
                            text,
                            x: b.origin.x,
                            // Vision's origin is bottom-left; flip to top-left.
                            y: 1.0 - b.origin.y - b.size.height,
                            h: b.size.height,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(reading_order(lines))
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::io::Write;
    use std::process::{Command, Stdio};

    pub fn recognize(png: &[u8]) -> Result<String, String> {
        let mut child = Command::new("tesseract")
            .args(["stdin", "stdout"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    "ocr: install tesseract (e.g. `sudo apt install tesseract-ocr`)".to_string()
                } else {
                    format!("ocr: starting tesseract: {e}")
                }
            })?;
        child
            .stdin
            .take()
            .ok_or("ocr: no stdin")?
            .write_all(png)
            .map_err(|e| format!("ocr: sending image: {e}"))?;
        let out = child.wait_with_output().map_err(|e| format!("ocr: {e}"))?;
        if !out.status.success() {
            return Err(format!("ocr: tesseract failed ({})", out.status));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f64, y: f64) -> Line {
        Line {
            text: text.into(),
            x,
            y,
            h: 0.1,
        }
    }

    #[test]
    fn reading_order_sorts_rows_then_columns() {
        let lines = vec![
            line("second", 0.1, 0.5),
            line("right", 0.6, 0.11),
            line("left", 0.1, 0.1),
        ];
        assert_eq!(reading_order(lines), "left  right\nsecond");
    }

    #[test]
    fn reading_order_of_nothing_is_empty() {
        assert_eq!(reading_order(Vec::new()), "");
    }
}

#[cfg(test)]
mod live {
    /// Manual check against a real image: `LOOMA_OCR_PNG=shot.png cargo test
    /// ocr_live -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs LOOMA_OCR_PNG and a real OCR engine"]
    fn ocr_live() {
        let path = std::env::var("LOOMA_OCR_PNG").expect("set LOOMA_OCR_PNG");
        let png = std::fs::read(path).unwrap();
        let text = super::recognize(&png).unwrap();
        println!("{text}");
        assert!(!text.trim().is_empty());
    }
}
