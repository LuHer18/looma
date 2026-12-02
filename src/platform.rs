//! Small OS integrations for the overlay window.
//!
//! macOS: when our window closes, AppKit activates whatever window is next in
//! the z-order (not necessarily the app the user was in). We remember the
//! frontmost app before showing the overlay and hand focus back to it while we
//! are still the active app, which macOS allows. While the overlay is up, the
//! menu bar and Dock are hidden so the whole screen is selectable.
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
}

pub use imp::{FocusGuard, enter_overlay_mode, remember_focus};
