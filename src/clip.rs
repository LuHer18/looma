//! Clipboard ownership.
//!
//! On Linux (X11 and Wayland) the clipboard contents live in the process that
//! set them, so a copy made by the short-lived capture process would vanish
//! when it exits. There the PNG is handed to a detached `looma clip` helper
//! (no GUI, no GPU) that serves it until another app takes the clipboard and
//! then exits. macOS keeps the data in the pasteboard server, so it is set
//! directly.

use std::process::{Command, Stdio};

use image::RgbaImage;

/// Put `img` on the system clipboard in a way that survives this process.
pub fn copy(img: &RgbaImage) -> Result<(), String> {
    if cfg!(target_os = "linux") {
        spawn_with_png(&["clip"], &crate::pin::encode_png(img)?, "clipboard")
    } else {
        set(img, false)
    }
}

/// `looma clip`: read a PNG from stdin and own the clipboard until another
/// application replaces it (Linux); elsewhere set it and return at once.
pub fn hold() -> Result<String, String> {
    let img = crate::pin::load(&crate::pin::Source::Stdin)?;
    set(&img, true)?;
    Ok("clipboard released".into())
}

fn set(img: &RgbaImage, wait: bool) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("clipboard: {e}"))?;
    let data = arboard::ImageData {
        width: img.width() as usize,
        height: img.height() as usize,
        bytes: std::borrow::Cow::Borrowed(img.as_raw()),
    };
    #[cfg(target_os = "linux")]
    if wait {
        use arboard::SetExtLinux;
        return cb
            .set()
            .wait()
            .image(data)
            .map_err(|e| format!("clipboard: {e}"));
    }
    let _ = wait;
    cb.set_image(data).map_err(|e| format!("clipboard: {e}"))
}

/// Start a detached `looma <args>` process and send it `png` over stdin, so
/// only that small process stays alive after this one exits.
pub fn spawn_with_png(args: &[&str], png: &[u8], what: &str) -> Result<(), String> {
    use std::io::Write;
    let exe = std::env::current_exe().map_err(|e| format!("{what}: locating looma: {e}"))?;
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{what}: starting helper: {e}"))?;
    let mut stdin = child.stdin.take().ok_or(format!("{what}: no stdin"))?;
    stdin
        .write_all(png)
        .map_err(|e| format!("{what}: sending image: {e}"))
}
