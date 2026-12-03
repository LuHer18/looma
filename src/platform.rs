//! Small OS integrations for the overlay window.
//!
//! macOS: when our window closes, AppKit activates whatever window is next in
//! the z-order (not necessarily the app the user was in). We remember the
//! frontmost app before showing the overlay and hand focus back to it while we
//! are still the active app, which macOS allows. While the overlay is up, the
//! menu bar and Dock are hidden so the whole screen is selectable.
//!
//! `work_area` gives the part of the main screen not covered by the menu bar
//! and Dock, so the preview card can sit in the bottom-left corner.
//!
//! Other platforms: no-ops; the window manager restores focus itself.

#[cfg(target_os = "macos")]
mod imp {
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationOptions, NSApplicationPresentationOptions,
        NSRunningApplication, NSWorkspace,
    };

    pub struct FocusGuard(Option<Retained<NSRunningApplication>>);

    /// Remember the app that is frontmost right now (before our window shows).
    pub fn remember_focus() -> FocusGuard {
        let ws = NSWorkspace::sharedWorkspace();
        let ours = NSRunningApplication::currentApplication();
        FocusGuard(ws.frontmostApplication().filter(|app| **app != *ours))
    }

    impl FocusGuard {
        /// Give focus back to the remembered app.
        pub fn restore(&self) {
            if let Some(app) = &self.0 {
                app.activateWithOptions(NSApplicationActivationOptions::empty());
            }
        }
    }

    /// Hide the menu bar and Dock while our app is active.
    pub fn enter_overlay_mode() {
        if let Some(mtm) = MainThreadMarker::new() {
            let opts = NSApplicationPresentationOptions::HideDock
                | NSApplicationPresentationOptions::HideMenuBar;
            NSApplication::sharedApplication(mtm).setPresentationOptions(opts);
        }
    }

    /// The main screen minus menu bar and Dock, in points with the origin at
    /// the top-left of the main screen (winit's coordinate space).
    pub fn work_area() -> Option<eframe::egui::Rect> {
        let mtm = MainThreadMarker::new()?;
        let screen = objc2_app_kit::NSScreen::mainScreen(mtm)?;
        let (full, vis) = (screen.frame(), screen.visibleFrame());
        let top = full.size.height - (vis.origin.y + vis.size.height);
        Some(eframe::egui::Rect::from_min_size(
            eframe::egui::pos2(vis.origin.x as f32, top as f32),
            eframe::egui::vec2(vis.size.width as f32, vis.size.height as f32),
        ))
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub struct FocusGuard;

    pub fn remember_focus() -> FocusGuard {
        FocusGuard
    }

    impl FocusGuard {
        pub fn restore(&self) {}
    }

    pub fn enter_overlay_mode() {}

    pub fn work_area() -> Option<eframe::egui::Rect> {
        None
    }
}

pub use imp::{FocusGuard, enter_overlay_mode, remember_focus, work_area};

/// Path to the looma binary, for spawning child processes. On Linux, once the
/// binary is replaced (a rebuild or an upgrade) while this process runs,
/// `current_exe` reads `/path/looma (deleted)`; the new binary sits at the
/// original path, so spawn that one.
pub fn looma_exe() -> std::io::Result<std::path::PathBuf> {
    std::env::current_exe().map(strip_deleted)
}

fn strip_deleted(exe: std::path::PathBuf) -> std::path::PathBuf {
    if cfg!(target_os = "linux") && !exe.exists() {
        if let Some(live) = exe.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
            return live.into();
        }
    }
    exe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_path_is_kept() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(strip_deleted(exe.clone()), exe);
    }

    #[test]
    fn deleted_suffix_is_stripped_on_linux() {
        let gone = std::path::PathBuf::from("/nonexistent/looma (deleted)");
        let want = if cfg!(target_os = "linux") {
            "/nonexistent/looma"
        } else {
            "/nonexistent/looma (deleted)"
        };
        assert_eq!(strip_deleted(gone), std::path::PathBuf::from(want));
    }
}
