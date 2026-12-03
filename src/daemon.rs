//! `looma daemon`: resident trigger process (S7) with no egui/GL context (S3).
//!
//! A winit event loop that never creates a window waits for a global hotkey
//! and tray menu clicks (macOS menu bar, Linux StatusNotifierItem) and spawns
//! `looma capture` as a child process, one at a time. All GPU work lives in
//! that short-lived child.
//!
//! Wayland forbids global key grabs, so there the hotkey is not registered:
//! bind `looma capture` to a shortcut in the desktop settings instead.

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
    /// Drag a region in the overlay.
    CaptureRegion,
    /// The whole screen, straight to the preview card.
    CaptureFull,
    /// Overlay with a region / full-screen chooser (Print Screen).
    CaptureChoose,
    Quit,
}

/// Cmd on macOS, Ctrl elsewhere.
fn primary() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    }
}

/// Main hotkey (region): Cmd+Shift+2 on macOS, Ctrl+Shift+2 elsewhere.
fn hotkey_spec() -> (Modifiers, Code) {
    (primary() | Modifiers::SHIFT, Code::Digit2)
}

/// Full-screen hotkey: Cmd+Shift+1 on macOS, Ctrl+Shift+1 elsewhere.
fn full_hotkey_spec() -> (Modifiers, Code) {
    (primary() | Modifiers::SHIFT, Code::Digit1)
}

/// Every global hotkey: region, full screen, and the Print Screen key, which
/// opens the overlay with a region / full-screen chooser. On macOS a PC
/// keyboard's Print Screen key arrives as F13, so both are registered.
fn hotkeys() -> Vec<(Option<Modifiers>, Code, UserEvent)> {
    let (rm, rc) = hotkey_spec();
    let (fm, fc) = full_hotkey_spec();
    let mut keys = vec![
        (Some(rm), rc, UserEvent::CaptureRegion),
        (Some(fm), fc, UserEvent::CaptureFull),
    ];
    let print: &[Code] = if cfg!(target_os = "macos") {
        &[Code::PrintScreen, Code::F13]
    } else {
        &[Code::PrintScreen]
    };
    for &key in print {
        keys.push((None, key, UserEvent::CaptureChoose));
    }
    keys
}

/// Whether a global hotkey can be grabbed: not inside a Linux Wayland session
/// (`WAYLAND_DISPLAY` set), where key grabs are not allowed.
fn hotkey_supported(wayland_display: Option<&std::ffi::OsStr>) -> bool {
    !(cfg!(target_os = "linux") && wayland_display.is_some())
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
fn spawn_capture(mode: UserEvent) -> Result<Child, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let args: &[&str] = match mode {
        UserEvent::CaptureFull => &["capture", "--full"],
        UserEvent::CaptureChoose => &["capture", "--choose"],
        _ => &["capture"],
    };
    Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // Keep children's warnings and errors in the daemon's stderr/log.
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("spawning capture: {e}"))
}

/// Pixel size of the (square) tray icon.
const ICON_SIZE: u32 = 18;

/// Monochrome template icon (RGBA, black + alpha): a viewfinder with four
/// corner brackets and a centre dot. macOS tints template icons itself.
#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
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

/// The template icon as SNI pixmap data (ARGB32, network byte order) drawn in
/// a light grey, which reads on the dark panels most Linux desktops use.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn argb_light(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks(4)
        .flat_map(|p| [p[3], 0xE6, 0xE6, 0xE6])
        .collect()
}

/// Linux tray (StatusNotifierItem over D-Bus): a click starts a region
/// capture; the menu offers region, full screen and quit.
#[cfg(target_os = "linux")]
struct LinuxTray(EventLoopProxy<UserEvent>);

#[cfg(target_os = "linux")]
impl ksni::Tray for LinuxTray {
    fn id(&self) -> String {
        "looma".into()
    }
    fn title(&self) -> String {
        "looma".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let n = ICON_SIZE as i32;
        vec![ksni::Icon {
            width: n,
            height: n,
            data: argb_light(&icon_rgba()),
        }]
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.0.send_event(UserEvent::CaptureRegion);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let item = |label: &str, ev: UserEvent| {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |t: &mut Self| {
                    let _ = t.0.send_event(ev);
                }),
                ..Default::default()
            }
            .into()
        };
        vec![
            item("Capture Region (Ctrl+Shift+2)", UserEvent::CaptureRegion),
            item("Capture Full Screen (Ctrl+Shift+1)", UserEvent::CaptureFull),
            ksni::MenuItem::Separator,
            item("Quit looma", UserEvent::Quit),
        ]
    }
}

#[cfg(target_os = "linux")]
fn spawn_linux_tray(
    proxy: EventLoopProxy<UserEvent>,
) -> Result<ksni::blocking::Handle<LinuxTray>, String> {
    use ksni::blocking::TrayMethods;
    LinuxTray(proxy).spawn().map_err(|e| format!("tray: {e}"))
}

struct App {
    gate: Gate<Child>,
    #[cfg(target_os = "macos")]
    proxy: EventLoopProxy<UserEvent>,
    #[cfg(target_os = "macos")]
    tray: Option<tray_icon::TrayIcon>,
}

impl App {
    fn trigger_capture(&mut self, mode: UserEvent) {
        if !self.gate.ready() {
            return;
        }
        match spawn_capture(mode) {
            Ok(child) => self.gate.set(child),
            Err(e) => eprintln!("looma daemon: {e}"),
        }
    }

    #[cfg(target_os = "macos")]
    fn build_tray(&mut self) -> Result<(), String> {
        use tray_icon::menu::accelerator::Accelerator;
        use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
        use tray_icon::{Icon, TrayIconBuilder};

        // The accelerators only label the items with their global shortcuts.
        let (mods, code) = hotkey_spec();
        let region = MenuItem::new("Capture Region", true, Some(Accelerator::new(mods, code)));
        let (fm, fc) = full_hotkey_spec();
        let full = MenuItem::new("Capture Full Screen", true, Some(Accelerator::new(fm, fc)));
        let quit = MenuItem::new("Quit looma", true, None);
        let menu = Menu::new();
        menu.append_items(&[&region, &full, &PredefinedMenuItem::separator(), &quit])
            .map_err(|e| format!("tray menu: {e}"))?;

        let (region_id, full_id, quit_id) =
            (region.id().clone(), full.id().clone(), quit.id().clone());
        let proxy = self.proxy.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let ev = if e.id == region_id {
                UserEvent::CaptureRegion
            } else if e.id == full_id {
                UserEvent::CaptureFull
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
            UserEvent::CaptureRegion | UserEvent::CaptureFull | UserEvent::CaptureChoose => {
                self.trigger_capture(event)
            }
            UserEvent::Quit => event_loop.exit(),
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

/// Register the global hotkeys and forward presses into the loop. Keys that
/// another app already owns are skipped with a warning. The returned manager
/// must stay alive for the registrations to hold.
fn register_hotkey(proxy: EventLoopProxy<UserEvent>) -> Result<GlobalHotKeyManager, String> {
    let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
    let mut bound = Vec::new();
    for (mods, code, ev) in hotkeys() {
        let hotkey = HotKey::new(mods, code);
        match manager.register(hotkey) {
            Ok(()) => bound.push((hotkey.id(), ev)),
            Err(e) => eprintln!("looma daemon: warning: hotkey {hotkey:?} unavailable: {e}"),
        }
    }
    if bound.is_empty() {
        return Err("no hotkey could be registered".into());
    }
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state != HotKeyState::Pressed {
            return;
        }
        if let Some(&(_, ev)) = bound.iter().find(|(id, _)| *id == e.id) {
            let _ = proxy.send_event(ev);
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

    let _hotkey = if !hotkey_supported(std::env::var_os("WAYLAND_DISPLAY").as_deref()) {
        eprintln!(
            "looma daemon: Wayland does not allow global hotkeys; bind `looma capture` \
             to a shortcut in your desktop settings (the tray menu also works)"
        );
        None
    } else {
        match register_hotkey(event_loop.create_proxy()) {
            Ok(m) => Some(m),
            Err(e) => {
                eprintln!("looma daemon: warning: could not register the global hotkey: {e}");
                None
            }
        }
    };

    // Kept alive for the daemon's lifetime; dropping the handle removes the tray.
    #[cfg(target_os = "linux")]
    let _tray = spawn_linux_tray(event_loop.create_proxy())
        .inspect_err(|e| eprintln!("looma daemon: warning: {e} (no StatusNotifier host?)"))
        .ok();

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
    fn hotkeys_cover_region_full_and_print_screen() {
        let keys = hotkeys();
        let (rm, rc) = hotkey_spec();
        let (fm, fc) = full_hotkey_spec();
        assert_eq!(fc, Code::Digit1);
        assert_eq!(fm, rm);
        assert!(keys.contains(&(Some(rm), rc, UserEvent::CaptureRegion)));
        assert!(keys.contains(&(Some(fm), fc, UserEvent::CaptureFull)));
        assert!(keys.contains(&(None, Code::PrintScreen, UserEvent::CaptureChoose)));
        assert_eq!(
            keys.iter().any(|k| k.1 == Code::F13),
            cfg!(target_os = "macos")
        );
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

    #[test]
    fn hotkey_skipped_only_on_linux_wayland() {
        let wl = Some(std::ffi::OsStr::new("wayland-0"));
        assert!(hotkey_supported(None));
        assert_eq!(hotkey_supported(wl), !cfg!(target_os = "linux"));
    }

    #[test]
    fn argb_icon_is_light_and_keeps_alpha() {
        let argb = argb_light(&icon_rgba());
        assert_eq!(argb.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        for (a, r) in argb.chunks(4).zip(icon_rgba().chunks(4)) {
            assert_eq!(a[0], r[3], "alpha first (ARGB)");
            if r[3] == 255 {
                assert_eq!(&a[1..], &[0xE6, 0xE6, 0xE6]);
            }
        }
    }

    #[test]
    fn icon_is_rgba_template_sized() {
        let px = icon_rgba();
        assert_eq!(px.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        let alphas: Vec<u8> = px.chunks(4).map(|p| p[3]).collect();
        assert!(alphas.contains(&255), "has drawn pixels");
        assert!(alphas.contains(&0), "has transparent pixels");
        assert!(
            px.chunks(4).all(|p| p[..3] == [0, 0, 0]),
            "monochrome black"
        );
    }
}
