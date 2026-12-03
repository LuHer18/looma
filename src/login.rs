//! "Open at Login" on macOS: a per-user LaunchAgent that starts
//! `looma daemon` when the user logs in. It lists the app's bundle
//! identifier, so System Settings → General → Login Items shows it as looma.

use std::path::PathBuf;

/// The app's bundle identifier (also used in `scripts/package-macos.sh`).
pub const BUNDLE_ID: &str = "io.github.luher18.looma";

fn plist_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library/LaunchAgents")
            .join(format!("{BUNDLE_ID}.plist")),
    )
}

/// Whether looma is set to open at login.
pub fn enabled() -> bool {
    plist_path().is_some_and(|p| p.exists())
}

/// The LaunchAgent that runs `exe daemon` at login.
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

/// Turn "Open at Login" on or off.
pub fn set(on: bool) -> Result<(), String> {
    let path = plist_path().ok_or("HOME is not set")?;
    if !on {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("removing {}: {e}", path.display())),
        };
    }
    let exe = std::env::current_exe().map_err(|e| format!("locating looma: {e}"))?;
    let exe = exe.to_str().ok_or("looma's path is not valid UTF-8")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    }
    std::fs::write(&path, plist(exe)).map_err(|e| format!("writing {}: {e}", path.display()))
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
}
