//! Clipboard ownership.
//!
//! On Linux (X11 and Wayland) the clipboard contents live in the process that
//! set them, so a copy made by a short-lived process would vanish when it
//! exits. There the data is handed to a detached `looma clip` helper (no GUI,
//! no GPU) that serves it until another app takes the clipboard and then
//! exits. macOS keeps the data in the pasteboard server, so it is set
//! directly.

use std::process::{Command, Stdio};

use image::RgbaImage;

/// What goes on the clipboard.
pub enum Content<'a> {
    Image(&'a RgbaImage),
    Text(&'a str),
}

/// Put `img` on the system clipboard in a way that survives this process.
pub fn copy(img: &RgbaImage) -> Result<(), String> {
    if cfg!(target_os = "linux") {
        spawn_helper(&["clip"], &crate::pin::encode_png(img)?, "clipboard")
    } else {
        set(Content::Image(img), false)
    }
}

/// Put `text` on the system clipboard in a way that survives this process.
pub fn copy_text(text: &str) -> Result<(), String> {
    if cfg!(target_os = "linux") {
        spawn_helper(&["clip", "--text"], text.as_bytes(), "clipboard")
    } else {
        set(Content::Text(text), false)
    }
}

/// `looma clip [--text]`: read a PNG (or UTF-8 text) from stdin and own the
/// clipboard until another application replaces it (Linux); elsewhere set it
/// and return at once.
pub fn hold(text: bool) -> Result<String, String> {
    if text {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut s)
            .map_err(|e| format!("reading stdin: {e}"))?;
        set(Content::Text(&s), true)?;
    } else {
        let img = crate::pin::load(&crate::pin::Source::Stdin)?;
        set(Content::Image(&img), true)?;
    }
    Ok("clipboard released".into())
}

fn set(content: Content, wait: bool) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("clipboard: {e}"))?;
    #[cfg(target_os = "linux")]
    if wait {
        use arboard::SetExtLinux;
        let set = cb.set().wait();
        return match content {
            Content::Image(img) => set.image(image_data(img)),
            Content::Text(t) => set.text(t),
        }
        .map_err(|e| format!("clipboard: {e}"));
    }
    let _ = wait;
    match content {
        Content::Image(img) => cb.set_image(image_data(img)),
        Content::Text(t) => cb.set_text(t),
    }
    .map_err(|e| format!("clipboard: {e}"))
}

fn image_data(img: &RgbaImage) -> arboard::ImageData<'_> {
    arboard::ImageData {
        width: img.width() as usize,
        height: img.height() as usize,
        bytes: std::borrow::Cow::Borrowed(img.as_raw()),
    }
}

/// Start a detached `looma <args>` process and send it `input` over stdin,
/// so only that small process stays alive after this one exits.
pub fn spawn_helper(args: &[&str], input: &[u8], what: &str) -> Result<(), String> {
    use std::io::Write;
    let exe = crate::platform::looma_exe().map_err(|e| format!("{what}: locating looma: {e}"))?;
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        // Errors from helpers end up wherever ours go (e.g. the daemon log).
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("{what}: starting helper: {e}"))?;
    let mut stdin = child.stdin.take().ok_or(format!("{what}: no stdin"))?;
    stdin
        .write_all(input)
        .map_err(|e| format!("{what}: sending data: {e}"))
}
