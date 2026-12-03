//! Keeps at most one preview card around: each card registers its PID in a
//! small runtime directory, and a new capture asks the open cards to close
//! (SIGTERM) before it takes the screenshot, so old cards neither pile up
//! nor show up in the new capture.
//!
//! The card turns SIGTERM into a normal close, so it still leaves its
//! capture on the clipboard (see `pasteboard::Promise::settle`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;

/// Per-user runtime path `looma-<uid>-<name>` (in `$XDG_RUNTIME_DIR`, or
/// the temp dir).
pub fn runtime_path(name: &str) -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    // SAFETY: getuid has no preconditions.
    base.join(format!("looma-{}-{name}", unsafe { libc::getuid() }))
}

/// Where open cards register themselves (one empty file per PID).
fn registry() -> PathBuf {
    runtime_path("cards")
}

/// Registration of this card; removed again on drop.
pub struct Registration(PathBuf);

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Record this process as an open card.
pub fn register() -> Option<Registration> {
    let dir = registry();
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(std::process::id().to_string());
    std::fs::write(&path, b"").ok()?;
    Some(Registration(path))
}

/// Whether `pid` is a running looma process (guards against reused PIDs
/// from stale registry entries).
pub fn is_looma(pid: i32) -> bool {
    let Ok(ours) = std::env::current_exe() else {
        return false;
    };
    exe_of(pid).is_some_and(|exe| exe == ours)
}

#[cfg(target_os = "macos")]
fn exe_of(pid: i32) -> Option<PathBuf> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: buf is valid for its full length.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    String::from_utf8(buf).ok().map(PathBuf::from)
}

#[cfg(not(target_os = "macos"))]
fn exe_of(pid: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

/// Ask every open card to close and wait (briefly) until they are gone.
pub fn close_all() {
    let Ok(entries) = std::fs::read_dir(registry()) else {
        return;
    };
    let me = std::process::id() as i32;
    let mut asked = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<i32>().ok())
        else {
            continue;
        };
        if pid != me && is_looma(pid) {
            // SAFETY: plain kill(2) on a PID we just checked is ours.
            unsafe { libc::kill(pid, libc::SIGTERM) };
            asked.push(pid);
        } else if pid != me {
            let _ = std::fs::remove_file(entry.path()); // stale entry
        }
    }
    // Let them leave the screen before the new screenshot is taken.
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline && asked.iter().any(|&p| is_looma(p)) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Turn SIGTERM into a flag plus a repaint, so the card can close normally
/// (running `on_exit`). Call before any other thread starts: the signal is
/// blocked here and inherited by every thread created afterwards.
pub fn watch_sigterm() -> (Arc<AtomicBool>, Arc<OnceLock<egui::Context>>) {
    let flag = Arc::new(AtomicBool::new(false));
    let ctx: Arc<OnceLock<egui::Context>> = Arc::new(OnceLock::new());
    // SAFETY: sigset manipulation on a local set; blocking SIGTERM for this
    // thread only changes how it is delivered.
    let set = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
    };
    let (f, c) = (flag.clone(), ctx.clone());
    std::thread::spawn(move || {
        let mut sig = 0;
        // SAFETY: waits for the blocked SIGTERM.
        if unsafe { libc::sigwait(&set, &mut sig) } == 0 {
            f.store(true, Ordering::SeqCst);
            if let Some(ctx) = c.get() {
                ctx.request_repaint();
            }
        }
    });
    (flag, ctx)
}
