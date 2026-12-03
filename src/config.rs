//! User settings: the capture shortcuts, kept in
//! `$XDG_CONFIG_HOME/looma/config.toml` (default `~/.config/looma/`).
//!
//! ```toml
//! [hotkeys]
//! region = ["Cmd+Shift+2"]
//! full = ["Cmd+Shift+1"]
//! choose = ["PrintScreen", "F13"]
//! ```
//!
//! Each action takes a list of shortcuts in global-hotkey's syntax
//! (`Cmd`/`Ctrl`/`Alt`/`Shift` + a key such as `2`, `A`, `F13`,
//! `PrintScreen`). An empty list disables the action. Only this small TOML
//! subset is read, so no TOML parser is needed.

use std::path::PathBuf;
use std::str::FromStr;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};

/// What a shortcut does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// Drag a region in the overlay.
    Region,
    /// The whole screen, straight to the preview card.
    Full,
    /// The overlay with a region / full-screen chooser.
    Choose,
}

impl Action {
    pub const ALL: [Action; 3] = [Action::Region, Action::Full, Action::Choose];

    /// The action's name in the config file (and its portal shortcut id).
    pub fn key(self) -> &'static str {
        match self {
            Action::Region => "region",
            Action::Full => "full",
            Action::Choose => "choose",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Action::Region => "Capture region",
            Action::Full => "Capture full screen",
            Action::Choose => "Choose region or full screen",
        }
    }
}

/// Cmd on macOS, Ctrl elsewhere, as written in the config file.
fn primary() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Shortcuts per action, in `Action::ALL` order.
    pub hotkeys: [Vec<String>; 3],
}

impl Default for Config {
    fn default() -> Self {
        let p = primary();
        let mut choose = vec!["PrintScreen".to_string()];
        if cfg!(target_os = "macos") {
            // A PC keyboard's Print Screen key arrives as F13 on macOS.
            choose.push("F13".into());
        }
        Self {
            hotkeys: [
                vec![format!("{p}+Shift+2")],
                vec![format!("{p}+Shift+1")],
                choose,
            ],
        }
    }
}

impl Config {
    pub fn get(&self, action: Action) -> &Vec<String> {
        &self.hotkeys[action as usize]
    }

    pub fn get_mut(&mut self, action: Action) -> &mut Vec<String> {
        &mut self.hotkeys[action as usize]
    }

    /// Every valid shortcut with its action; invalid entries are reported
    /// and skipped.
    pub fn bindings(&self) -> Vec<(HotKey, Action)> {
        let mut out = Vec::new();
        for action in Action::ALL {
            for s in self.get(action) {
                match HotKey::from_str(s) {
                    Ok(hk) => out.push((hk, action)),
                    Err(e) => eprintln!("looma: ignoring shortcut {s:?} for {}: {e}", action.key()),
                }
            }
        }
        out
    }

    /// Read the config from `text`; anything missing keeps its default.
    pub fn parse(text: &str) -> Self {
        let mut cfg = Config::default();
        let mut section = String::new();
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_string();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if section != "hotkeys" {
                continue;
            }
            let Some(action) = Action::ALL.into_iter().find(|a| a.key() == key.trim()) else {
                continue;
            };
            *cfg.get_mut(action) = strings(value);
        }
        cfg
    }

    pub fn to_toml(&self) -> String {
        let mut out = String::from(
            "# looma settings. Shortcuts: Cmd/Ctrl/Alt/Shift + a key (2, A, F13,\n\
             # PrintScreen, ...). An empty list disables the action.\n\n[hotkeys]\n",
        );
        for action in Action::ALL {
            let items: Vec<String> = self.get(action).iter().map(|s| format!("{s:?}")).collect();
            out.push_str(&format!("{} = [{}]\n", action.key(), items.join(", ")));
        }
        out
    }
}

/// `"a"` or `["a", "b"]` → the quoted strings.
fn strings(value: &str) -> Vec<String> {
    value
        .split('"')
        .skip(1)
        .step_by(2)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("looma").join("config.toml")
}

/// The saved config, or the defaults when there is none.
pub fn load() -> Config {
    std::fs::read_to_string(path())
        .map(|t| Config::parse(&t))
        .unwrap_or_default()
}

pub fn save(cfg: &Config) -> Result<(), String> {
    let path = path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    }
    std::fs::write(&path, cfg.to_toml()).map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Human-readable shortcut: `Cmd+Shift+2` (`Super` instead of `Cmd` off
/// macOS).
pub fn display(hotkey: &HotKey) -> String {
    let cmd = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Super"
    };
    let mut parts = Vec::new();
    for (flag, name) in [
        (Modifiers::CONTROL, "Ctrl"),
        (Modifiers::META, cmd),
        (Modifiers::ALT, "Alt"),
        (Modifiers::SHIFT, "Shift"),
    ] {
        if hotkey.mods.intersects(flag) {
            parts.push(name.to_string());
        }
    }
    parts.push(key_name(hotkey.key));
    parts.join("+")
}

/// Whether two shortcut strings mean the same keys.
pub fn same(a: &str, b: &str) -> bool {
    match (HotKey::from_str(a), HotKey::from_str(b)) {
        (Ok(a), Ok(b)) => a.id() == b.id(),
        _ => a.eq_ignore_ascii_case(b),
    }
}

fn key_name(code: Code) -> String {
    let name = code.to_string();
    if let Some(d) = name.strip_prefix("Digit") {
        return d.to_string();
    }
    if let Some(k) = name.strip_prefix("Key") {
        return k.to_string();
    }
    match code {
        Code::PrintScreen => "Print Screen".into(),
        _ => name,
    }
}

/// Config-file spelling of a key pressed in the settings window, or `None`
/// when it is a bare modifier or cannot be a global shortcut.
pub fn shortcut_text(cmd: bool, ctrl: bool, alt: bool, shift: bool, key: &str) -> Option<String> {
    let mut parts = Vec::new();
    if ctrl {
        parts.push("Ctrl");
    }
    if cmd {
        parts.push("Cmd");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    parts.push(key);
    let text = parts.join("+");
    HotKey::from_str(&text).ok().map(|_| text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_round_trips_through_toml() {
        let cfg = Config::default();
        assert_eq!(Config::parse(&cfg.to_toml()), cfg);
        assert_eq!(
            cfg.bindings().len(),
            cfg.hotkeys.iter().map(Vec::len).sum::<usize>()
        );
    }

    #[test]
    fn parse_reads_lists_strings_and_empty() {
        let cfg = Config::parse(
            "# hi\n[hotkeys]\nregion = \"Ctrl+Alt+R\"  # note\nfull = []\nchoose = [\"F13\", \"PrintScreen\"]\n",
        );
        assert_eq!(cfg.get(Action::Region), &vec!["Ctrl+Alt+R".to_string()]);
        assert!(cfg.get(Action::Full).is_empty());
        assert_eq!(cfg.get(Action::Choose).len(), 2);
    }

    #[test]
    fn parse_keeps_defaults_for_missing_entries() {
        let cfg = Config::parse("[hotkeys]\nfull = [\"Ctrl+F\"]\n");
        assert_eq!(
            cfg.get(Action::Region),
            Config::default().get(Action::Region)
        );
    }

    #[test]
    fn bindings_skip_invalid_shortcuts() {
        let cfg = Config::parse(
            "[hotkeys]\nregion = [\"Cmd+Shift+2\", \"Nope+Q+Z\"]\nfull = []\nchoose = []\n",
        );
        assert_eq!(cfg.bindings().len(), 1);
    }

    #[test]
    fn display_is_readable() {
        let hk = HotKey::from_str("Cmd+Shift+2").unwrap();
        let s = display(&hk);
        if cfg!(target_os = "macos") {
            assert_eq!(s, "Cmd+Shift+2");
        } else {
            assert_eq!(s, "Super+Shift+2");
        }
        assert!(same("shift+cmd+2", "Cmd+Shift+2"));
        assert!(!same("Cmd+Shift+2", "Cmd+Shift+1"));
        assert_eq!(
            display(&HotKey::from_str("PrintScreen").unwrap()),
            "Print Screen"
        );
    }

    #[test]
    fn shortcut_text_rejects_unknown_keys() {
        assert_eq!(
            shortcut_text(true, false, false, true, "2").as_deref(),
            Some("Cmd+Shift+2")
        );
        assert_eq!(shortcut_text(false, false, false, false, "NotAKey"), None);
    }
}
