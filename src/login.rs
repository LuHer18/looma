//! "Open at Login": starts `looma daemon` when the user logs in.
//!
//! - macOS: a per-user LaunchAgent. It lists the app's bundle identifier, so
//!   System Settings → General → Login Items shows it as looma.
//! - Linux: an XDG autostart entry, `~/.config/autostart/<BUNDLE_ID>.desktop`,
//!   which KDE, GNOME, XFCE and most other desktops run at login.

use std::path::PathBuf;

/// The app's bundle identifier (also used in `scripts/package-macos.sh`),
/// and its app id on Linux.
pub const BUNDLE_ID: &str = "io.github.luher18.looma";

/// Whether looma is set to open at login.
pub fn enabled() -> bool {
    entry_path().is_some_and(|p| p.exists())
}

/// Turn "Open at Login" on or off.
pub fn set(on: bool) -> Result<(), String> {
    let path = entry_path().ok_or("HOME is not set")?;
    if !on {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("removing {}: {e}", path.display())),
        };
    }
    let exe = crate::platform::looma_exe().map_err(|e| format!("locating looma: {e}"))?;
    let exe = exe.to_str().ok_or("looma's path is not valid UTF-8")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    }
    std::fs::write(&path, entry(exe)).map_err(|e| format!("writing {}: {e}", path.display()))
}

#[cfg(target_os = "macos")]
fn entry_path() -> Option<PathBuf> {
    plist_path()
}

#[cfg(target_os = "macos")]
fn entry(exe: &str) -> String {
    plist(exe)
}

#[cfg(not(target_os = "macos"))]
fn entry_path() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("autostart").join(format!("{BUNDLE_ID}.desktop")))
}

#[cfg(not(target_os = "macos"))]
fn entry(exe: &str) -> String {
    desktop_entry(exe)
}

/// The XDG autostart entry that runs `exe daemon` at login.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn desktop_entry(exe: &str) -> String {
    // Desktop Entry spec: quote the program, escaping `"`, `` ` ``, `$`, `\`
    // with a backslash; the file's string escaping then doubles every
    // backslash.
    let mut quoted = String::from('"');
    for c in exe.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    let quoted = quoted.replace('\\', "\\\\");
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=looma\n\
         Comment=Screenshot tool\n\
         Exec={quoted} daemon\n\
         Icon={BUNDLE_ID}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

/// Linux: install looma's launcher entry and icon under
/// `$XDG_DATA_HOME` (default `~/.local/share`), as
/// `applications/<BUNDLE_ID>.desktop` and the hicolor icon `<BUNDLE_ID>.png`.
///
/// Wayland desktops look apps up by this id: the portal needs it to bind
/// global shortcuts, and the panel takes window icons from it. Files are
/// only rewritten when their content changed.
#[cfg(target_os = "linux")]
pub fn install_app_entry() -> Result<(), String> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or("HOME is not set")?;
    let exe = crate::platform::looma_exe().map_err(|e| format!("locating looma: {e}"))?;
    let exe = exe.to_str().ok_or("looma's path is not valid UTF-8")?;
    let icon_dir = data.join("icons/hicolor/256x256/apps");
    let icon: &[u8] = include_bytes!("../assets/icon.png");
    let launcher = desktop_entry(exe).replace(
        "X-GNOME-Autostart-enabled=true\n",
        &format!("Categories=Utility;Graphics;\nStartupWMClass={BUNDLE_ID}\n"),
    );
    write_if_changed(&icon_dir.join(format!("{BUNDLE_ID}.png")), icon)?;
    write_if_changed(
        &data.join("applications").join(format!("{BUNDLE_ID}.desktop")),
        launcher.as_bytes(),
    )
}

#[cfg(target_os = "linux")]
fn write_if_changed(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    if std::fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("writing {}: {e}", path.display()))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn plist_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library/LaunchAgents")
            .join(format!("{BUNDLE_ID}.plist")),
    )
}

/// The LaunchAgent that runs `exe daemon` at login.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn plist(exe: &str) -> String {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{BUNDLE_ID}</string>
    <key>AssociatedBundleIdentifiers</key>
    <array>
        <string>{BUNDLE_ID}</string>
    </array>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
        <string>daemon</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#,
        esc(exe)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_runs_the_daemon_and_escapes_the_path() {
        let p = plist("/Applications/a&b.app/Contents/MacOS/looma");
        assert!(p.contains("<string>/Applications/a&amp;b.app/Contents/MacOS/looma</string>"));
        assert!(p.contains("<string>daemon</string>"));
        assert!(p.contains("<key>RunAtLoad</key>\n    <true/>"));
        assert!(p.contains(BUNDLE_ID));
    }

    #[test]
    fn desktop_entry_runs_the_daemon_and_quotes_the_path() {
        let e = desktop_entry("/home/a b/$x/looma");
        assert!(e.starts_with("[Desktop Entry]\n"));
        assert!(e.contains("\nExec=\"/home/a b/\\\\$x/looma\" daemon\n"));
        assert!(e.contains("\nType=Application\n"));
    }
}
