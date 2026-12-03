//! `looma daemon`: resident trigger process (S7) with no egui/GL context (S3).
//!
//! A winit event loop that never creates a window waits for global hotkeys
//! and tray menu clicks (macOS menu bar, Linux StatusNotifierItem) and spawns
//! `looma capture` as a child process, one at a time. All GPU work lives in
//! that short-lived child.
//!
//! Shortcuts come from the config file (`config.rs`). `looma settings` sends
//! SIGUSR1 while it records a shortcut (hotkeys paused, so pressing the old
//! one does not start a capture) and SIGHUP when done (config reloaded).
//!
//! Wayland forbids global key grabs, so there the shortcuts go through the
//! desktop's GlobalShortcuts portal instead (`portal_keys.rs`), and the
//! tray's Settings… opens the desktop's own shortcut dialog.

use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::window::WindowId;

use crate::config::{self, Action};

/// Events forwarded into the winit loop from hotkey, tray and signal callbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UserEvent {
    Capture(Action),
    /// Open the settings window.
    Settings,
    /// Turn "Open at Login" on or off (macOS; Linux toggles it in the tray).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    ToggleLogin,
    /// Unregister the hotkeys (settings is recording a shortcut).
    Pause,
    /// Re-read the config and register its hotkeys.
    Reload,
    Quit,
}

/// File holding the running daemon's PID, for `signal`.
fn pid_path() -> std::path::PathBuf {
    crate::cards::runtime_path("daemon.pid")
}

/// Send `sig` to the running daemon; false when none is running.
pub fn signal(sig: i32) -> bool {
    let Some(pid) = std::fs::read_to_string(pid_path())
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
    else {
        return false;
    };
    // SAFETY: plain kill(2) on a PID verified to be a looma process.
    crate::cards::is_looma(pid) && unsafe { libc::kill(pid, sig) } == 0
}

/// Block SIGHUP / SIGUSR1 in this thread and every thread created after it,
/// so they are only received by `watch_signals` (otherwise their default
/// action would kill the daemon). Must run before anything spawns threads,
/// including the event loop.
fn block_signals() -> libc::sigset_t {
    // SAFETY: sigset manipulation on a local set.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGHUP);
        libc::sigaddset(&mut set, libc::SIGUSR1);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
    }
}

/// Turn the blocked SIGHUP / SIGUSR1 into loop events.
fn watch_signals(set: libc::sigset_t, proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || {
        loop {
            let mut sig = 0;
            // SAFETY: waits for one of the blocked signals.
            if unsafe { libc::sigwait(&set, &mut sig) } != 0 {
                return;
            }
            let ev = if sig == libc::SIGUSR1 {
                UserEvent::Pause
            } else {
                UserEvent::Reload
            };
            if proxy.send_event(ev).is_err() {
                return;
            }
        }
    });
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

/// Spawn `<current exe> <args>` with stdin/stdout detached.
fn spawn_looma(args: &[&str]) -> Result<Child, String> {
    let exe = crate::platform::looma_exe().map_err(|e| format!("current_exe: {e}"))?;
    Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // Keep children's warnings and errors in the daemon's stderr/log.
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("spawning looma {}: {e}", args.join(" ")))
}

fn capture_args(action: Action) -> &'static [&'static str] {
    match action {
        Action::Region => &["capture"],
        Action::Full => &["capture", "--full"],
        Action::Choose => &["capture", "--choose"],
    }
}

/// Pixel size of the (square) tray icon: 18 pt at 2x, so it stays sharp on
/// Retina screens (tray-icon shows it 18 pt tall).
const ICON_SIZE: u32 = 36;

/// Monochrome template icon (RGBA, black + alpha): looma's "L" crop corner
/// (`assets/tray.png`, drawn by `assets/make_icons.swift`). macOS tints
/// template icons itself.
#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
fn icon_rgba() -> Vec<u8> {
    image::load_from_memory_with_format(
        include_bytes!("../assets/tray.png"),
        image::ImageFormat::Png,
    )
    .map(|img| img.to_rgba8().into_raw())
    .unwrap_or_else(|_| vec![0; (ICON_SIZE * ICON_SIZE * 4) as usize])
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
struct LinuxTray {
    proxy: EventLoopProxy<UserEvent>,
    /// "Open at Login" check mark (the autostart entry exists).
    login: bool,
}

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
        let _ = self.proxy.send_event(UserEvent::Capture(Action::Region));
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let item = |label: &str, ev: UserEvent| {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |t: &mut Self| {
                    let _ = t.proxy.send_event(ev);
                }),
                ..Default::default()
            }
            .into()
        };
        vec![
            item("Capture Region", UserEvent::Capture(Action::Region)),
            item("Capture Full Screen", UserEvent::Capture(Action::Full)),
            ksni::MenuItem::Separator,
            item("Settings…", UserEvent::Settings),
            ksni::menu::CheckmarkItem {
                label: "Open at Login".into(),
                checked: self.login,
                activate: Box::new(|t: &mut Self| {
                    match crate::login::set(!t.login) {
                        Ok(()) => t.login = !t.login,
                        Err(e) => eprintln!("looma daemon: {e}"),
                    }
                }),
                ..Default::default()
            }
            .into(),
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
    LinuxTray {
        proxy,
        login: crate::login::enabled(),
    }
    .spawn()
    .map_err(|e| format!("tray: {e}"))
}

/// The registered global hotkeys and which action each one triggers.
struct Hotkeys {
    manager: GlobalHotKeyManager,
    registered: Vec<HotKey>,
    /// Shared with the hotkey event handler.
    bound: Arc<Mutex<Vec<(u32, Action)>>>,
}

impl Hotkeys {
    fn new(proxy: EventLoopProxy<UserEvent>) -> Result<Self, String> {
        let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
        let bound: Arc<Mutex<Vec<(u32, Action)>>> = Arc::default();
        let lookup = bound.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state != HotKeyState::Pressed {
                return;
            }
            let hit = lookup
                .lock()
                .ok()
                .and_then(|b| b.iter().find(|(id, _)| *id == e.id).map(|&(_, a)| a));
            if let Some(action) = hit {
                let _ = proxy.send_event(UserEvent::Capture(action));
            }
        }));
        Ok(Self {
            manager,
            registered: Vec::new(),
            bound,
        })
    }

    fn clear(&mut self) {
        for hk in self.registered.drain(..) {
            let _ = self.manager.unregister(hk);
        }
        if let Ok(mut b) = self.bound.lock() {
            b.clear();
        }
    }

    /// Register `bindings`, replacing the current ones. Keys another app
    /// already owns are skipped with a warning.
    fn apply(&mut self, bindings: &[(HotKey, Action)]) {
        self.clear();
        let mut bound = Vec::new();
        for &(hk, action) in bindings {
            match self.manager.register(hk) {
                Ok(()) => {
                    self.registered.push(hk);
                    bound.push((hk.id(), action));
                }
                Err(e) => eprintln!(
                    "looma daemon: warning: shortcut {} unavailable: {e}",
                    config::display(&hk)
                ),
            }
        }
        if let Ok(mut b) = self.bound.lock() {
            *b = bound;
        }
    }
}

struct App {
    gate: Gate<Child>,
    hotkeys: Option<Hotkeys>,
    /// Wayland: shortcuts bound through the desktop portal.
    #[cfg(target_os = "linux")]
    portal: Option<crate::portal_keys::PortalKeys>,
    #[cfg(target_os = "macos")]
    proxy: EventLoopProxy<UserEvent>,
    #[cfg(target_os = "macos")]
    tray: Option<MacTray>,
}

#[cfg(target_os = "macos")]
struct MacTray {
    _icon: tray_icon::TrayIcon,
    region: tray_icon::menu::MenuItem,
    full: tray_icon::menu::MenuItem,
    login: tray_icon::menu::CheckMenuItem,
}

impl App {
    fn trigger_capture(&mut self, action: Action) {
        if !self.gate.ready() {
            return;
        }
        match spawn_looma(capture_args(action)) {
            Ok(child) => self.gate.set(child),
            Err(e) => eprintln!("looma daemon: {e}"),
        }
    }

    fn reload(&mut self) {
        let cfg = config::load();
        let bindings = cfg.bindings();
        if let Some(h) = &mut self.hotkeys {
            h.apply(&bindings);
        }
        #[cfg(target_os = "macos")]
        self.label_menu(&bindings);
    }

    /// Show each action's first shortcut next to its tray menu item.
    #[cfg(target_os = "macos")]
    fn label_menu(&self, bindings: &[(HotKey, Action)]) {
        use tray_icon::menu::accelerator::Accelerator;
        let Some(tray) = &self.tray else { return };
        let accel = |action| {
            bindings
                .iter()
                .find(|(_, a)| *a == action)
                .map(|(hk, _)| Accelerator::new(hk.mods, hk.key))
        };
        let _ = tray.region.set_accelerator(accel(Action::Region));
        let _ = tray.full.set_accelerator(accel(Action::Full));
    }

    #[cfg(target_os = "macos")]
    fn build_tray(&mut self) -> Result<(), String> {
        use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
        use tray_icon::{Icon, TrayIconBuilder};

        let region = MenuItem::new("Capture Region", true, None);
        let full = MenuItem::new("Capture Full Screen", true, None);
        let settings = MenuItem::new("Settings…", true, None);
        let login = CheckMenuItem::new("Open at Login", true, crate::login::enabled(), None);
        let quit = MenuItem::new("Quit looma", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &region,
            &full,
            &PredefinedMenuItem::separator(),
            &settings,
            &login,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .map_err(|e| format!("tray menu: {e}"))?;

        let ids = [
            (region.id().clone(), UserEvent::Capture(Action::Region)),
            (full.id().clone(), UserEvent::Capture(Action::Full)),
            (settings.id().clone(), UserEvent::Settings),
            (login.id().clone(), UserEvent::ToggleLogin),
            (quit.id().clone(), UserEvent::Quit),
        ];
        let proxy = self.proxy.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if let Some((_, ev)) = ids.iter().find(|(id, _)| *id == e.id) {
                let _ = proxy.send_event(*ev);
            }
        })));

        let icon = Icon::from_rgba(icon_rgba(), ICON_SIZE, ICON_SIZE)
            .map_err(|e| format!("tray icon: {e}"))?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon_templated(icon)
            .with_tooltip("looma")
            .build()
            .map_err(|e| format!("tray: {e}"))?;
        self.tray = Some(MacTray {
            _icon: tray,
            region,
            full,
            login,
        });
        self.label_menu(&config::load().bindings());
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
            UserEvent::Capture(action) => self.trigger_capture(action),
            UserEvent::Settings => {
                #[cfg(target_os = "linux")]
                if let Some(p) = &self.portal
                    && p.send(crate::portal_keys::Cmd::Configure)
                {
                    return;
                }
                if let Err(e) = spawn_looma(&["settings"]) {
                    eprintln!("looma daemon: {e}");
                }
            }
            UserEvent::Pause => {
                if let Some(h) = &mut self.hotkeys {
                    h.clear();
                }
            }
            UserEvent::Reload => self.reload(),
            UserEvent::ToggleLogin => {
                #[cfg(target_os = "macos")]
                if let Some(tray) = &self.tray {
                    // The menu already flipped the check mark.
                    let on = tray.login.is_checked();
                    if let Err(e) = crate::login::set(on) {
                        eprintln!("looma daemon: {e}");
                        tray.login.set_checked(crate::login::enabled());
                    }
                }
            }
            UserEvent::Quit => event_loop.exit(),
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

/// Removes the PID file when the daemon exits.
struct PidFile(std::path::PathBuf);

impl Drop for PidFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// PID of a looma daemon that is already running, if any.
fn running_daemon() -> Option<i32> {
    let pid = std::fs::read_to_string(pid_path())
        .ok()?
        .trim()
        .parse::<i32>()
        .ok()?;
    (pid != std::process::id() as i32 && crate::cards::is_looma(pid)).then_some(pid)
}

pub fn run() -> Result<(), String> {
    if let Some(pid) = running_daemon() {
        return Err(format!("looma is already running (pid {pid})"));
    }
    let signals = block_signals();
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activation_policy(ActivationPolicy::Accessory);
    }
    let event_loop = builder.build().map_err(|e| format!("event loop: {e}"))?;
    watch_signals(signals, event_loop.create_proxy());
    let _pid = std::fs::write(pid_path(), std::process::id().to_string())
        .ok()
        .map(|()| PidFile(pid_path()));

    let wayland = !hotkey_supported(std::env::var_os("WAYLAND_DISPLAY").as_deref());
    // The desktop finds looma's name and icon (and the portal its app id)
    // through this entry.
    #[cfg(target_os = "linux")]
    if let Err(e) = crate::login::install_app_entry() {
        eprintln!("looma daemon: warning: installing the launcher entry: {e}");
    }
    #[cfg(target_os = "linux")]
    let portal = wayland.then(|| {
        let proxy = event_loop.create_proxy();
        crate::portal_keys::spawn(&config::load(), move |a| {
            let _ = proxy.send_event(UserEvent::Capture(a));
        })
    });
    let hotkeys = if wayland {
        None
    } else {
        match Hotkeys::new(event_loop.create_proxy()) {
            Ok(mut h) => {
                h.apply(&config::load().bindings());
                Some(h)
            }
            Err(e) => {
                eprintln!("looma daemon: warning: global hotkeys unavailable: {e}");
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
        hotkeys,
        #[cfg(target_os = "linux")]
        portal,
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
    fn each_action_has_its_capture_args() {
        assert_eq!(capture_args(Action::Region), ["capture"]);
        assert_eq!(capture_args(Action::Full), ["capture", "--full"]);
        assert_eq!(capture_args(Action::Choose), ["capture", "--choose"]);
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
            px.chunks(4)
                .filter(|p| p[3] > 0)
                .all(|p| p[..3] == [0, 0, 0]),
            "monochrome black"
        );
    }
}
