//! `looma daemon`: resident trigger process (S7) with no egui/GL context (S3).
//!
//! A winit event loop that never creates a window waits for a global hotkey
//! (and, on macOS, tray menu clicks) and spawns `looma capture` as a child
//! process, one at a time. All GPU work lives in that short-lived child.

use std::process::{Child, Command, Stdio};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::window::WindowId;

/// Events forwarded into the winit loop from the hotkey / tray callbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UserEvent {
    Capture,
    #[cfg(target_os = "macos")]
    Quit,
}

/// Global hotkey definition: Cmd+Shift+2 on macOS, Ctrl+Shift+2 elsewhere.
fn hotkey_spec() -> (Modifiers, Code) {
    let primary = if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };
    (primary | Modifiers::SHIFT, Code::Digit2)
}

/// Something that can report whether it is still running (a child process).
trait Running {
    fn is_running(&mut self) -> bool;
}

impl Running for Child {
    fn is_running(&mut self) -> bool {
        // Err(_) => cannot tell; treat as finished so the daemon never wedges.
        matches!(self.try_wait(), Ok(None))
    }
}

/// Keeps at most one capture child alive.
struct Gate<C: Running> {
    child: Option<C>,
}

impl<C: Running> Gate<C> {
    fn new() -> Self {
        Self { child: None }
    }

    /// Reap a finished child; true when a new capture may be started.
    fn ready(&mut self) -> bool {
        if self.child.as_mut().is_some_and(Running::is_running) {
            return false;
        }
        self.child = None; // is_running's try_wait already reaped it (no zombie left behind)
        true
    }

    fn set(&mut self, child: C) {
        self.child = Some(child);
    }
}

/// Spawn `<current exe> capture` with all stdio detached.
fn spawn_capture() -> Result<Child, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    Command::new(exe)
        .arg("capture")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("spawning capture: {e}"))
}

/// Pixel size of the (square) tray icon.
#[cfg(target_os = "macos")]
const ICON_SIZE: u32 = 18;

/// Monochrome template icon (RGBA, black + alpha): a viewfinder with four
/// corner brackets and a centre dot. macOS tints template icons itself.
#[cfg(target_os = "macos")]
fn icon_rgba() -> Vec<u8> {
    let n = ICON_SIZE;
    let (lo, hi, arm) = (2, n - 3, 5); // bracket box [lo, hi], arm length
    let mut px = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let near_x = x < lo + arm && x >= lo || x >= hi + 1 - arm && x <= hi;
            let near_y = y < lo + arm && y >= lo || y >= hi + 1 - arm && y <= hi;
            let edge_x = x == lo || x == hi;
            let edge_y = y == lo || y == hi;
            let bracket = (edge_x && near_y) || (edge_y && near_x);
            let dot = (8..=9).contains(&x) && (8..=9).contains(&y);
            if bracket || dot {
                px[((y * n + x) * 4 + 3) as usize] = 255;
            }
        }
    }
    px
}

struct App {
    gate: Gate<Child>,
    #[cfg(target_os = "macos")]
    proxy: EventLoopProxy<UserEvent>,
    #[cfg(target_os = "macos")]
    tray: Option<tray_icon::TrayIcon>,
}

impl App {
    fn trigger_capture(&mut self) {
        if !self.gate.ready() {
            return;
        }
        match spawn_capture() {
            Ok(child) => self.gate.set(child),
            Err(e) => eprintln!("looma daemon: {e}"),
        }
    }

    #[cfg(target_os = "macos")]
    fn build_tray(&mut self) -> Result<(), String> {
        use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
        use tray_icon::{Icon, TrayIconBuilder};

        let capture = MenuItem::new("Capture", true, None);
        let quit = MenuItem::new("Quit looma", true, None);
        let menu = Menu::new();
        menu.append_items(&[&capture, &PredefinedMenuItem::separator(), &quit])
            .map_err(|e| format!("tray menu: {e}"))?;

        let (capture_id, quit_id) = (capture.id().clone(), quit.id().clone());
        let proxy = self.proxy.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let ev = if e.id == capture_id {
                UserEvent::Capture
            } else if e.id == quit_id {
                UserEvent::Quit
            } else {
                return;
            };
            let _ = proxy.send_event(ev);
        })));

        let icon = Icon::from_rgba(icon_rgba(), ICON_SIZE, ICON_SIZE)
            .map_err(|e| format!("tray icon: {e}"))?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon_templated(icon)
            .with_tooltip("looma")
            .build()
            .map_err(|e| format!("tray: {e}"))?;
        self.tray = Some(tray);
        Ok(())
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        // Created here (not before the loop) because macOS requires the tray
        // to be built once NSApplication is running.
        #[cfg(target_os = "macos")]
        if self.tray.is_none()
            && let Err(e) = self.build_tray()
        {
            eprintln!("looma daemon: warning: {e}");
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Capture => self.trigger_capture(),
            #[cfg(target_os = "macos")]
            UserEvent::Quit => event_loop.exit(),
        }
        let _ = event_loop; // unused on platforms without a Quit event
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

/// Register the global hotkey and forward presses into the loop.
/// The returned manager must stay alive for the registration to hold.
fn register_hotkey(proxy: EventLoopProxy<UserEvent>) -> Result<GlobalHotKeyManager, String> {
    let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
    let (mods, code) = hotkey_spec();
    let hotkey = HotKey::new(Some(mods), code);
    let id = hotkey.id();
    manager.register(hotkey).map_err(|e| e.to_string())?;
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.id == id && e.state == HotKeyState::Pressed {
            let _ = proxy.send_event(UserEvent::Capture);
        }
    }));
    Ok(manager)
}

pub fn run() -> Result<(), String> {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activation_policy(ActivationPolicy::Accessory);
    }
    let event_loop = builder.build().map_err(|e| format!("event loop: {e}"))?;

    let _hotkey = match register_hotkey(event_loop.create_proxy()) {
        Ok(m) => Some(m),
        Err(e) => {
            eprintln!("looma daemon: warning: could not register the global hotkey: {e}");
            None
        }
    };

    let mut app = App {
        gate: Gate::new(),
        #[cfg(target_os = "macos")]
        proxy: event_loop.create_proxy(),
        #[cfg(target_os = "macos")]
        tray: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("event loop: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(bool);
    impl Running for Fake {
        fn is_running(&mut self) -> bool {
            self.0
        }
    }

    #[test]
    fn gate_allows_first_capture() {
        let mut g: Gate<Fake> = Gate::new();
        assert!(g.ready());
    }

    #[test]
    fn gate_blocks_while_child_runs() {
        let mut g = Gate::new();
        g.set(Fake(true));
        assert!(!g.ready());
        assert!(!g.ready());
    }

    #[test]
    fn gate_reaps_finished_child() {
        let mut g = Gate::new();
        g.set(Fake(false));
        assert!(g.ready());
        assert!(g.child.is_none());
    }

    #[test]
    fn real_child_is_tracked() {
        let mut child = Command::new("sleep").arg("5").spawn().expect("spawn sleep");
        assert!(child.is_running());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!child.is_running());
    }

    #[test]
    fn hotkey_is_primary_modifier_shift_2() {
        let (mods, code) = hotkey_spec();
        assert_eq!(code, Code::Digit2);
        assert!(mods.contains(Modifiers::SHIFT));
        if cfg!(target_os = "macos") {
            assert!(mods.contains(Modifiers::META) && !mods.contains(Modifiers::CONTROL));
        } else {
            assert!(mods.contains(Modifiers::CONTROL) && !mods.contains(Modifiers::META));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn icon_is_rgba_template_sized() {
        let px = icon_rgba();
        assert_eq!(px.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        let alphas: Vec<u8> = px.chunks(4).map(|p| p[3]).collect();
        assert!(alphas.iter().any(|&a| a == 255), "has drawn pixels");
        assert!(alphas.iter().any(|&a| a == 0), "has transparent pixels");
        assert!(
            px.chunks(4).all(|p| p[..3] == [0, 0, 0]),
            "monochrome black"
        );
    }
}
