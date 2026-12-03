//! Global shortcuts on Linux Wayland, through the xdg-desktop-portal
//! GlobalShortcuts interface (KDE Plasma 6, GNOME 48+, Hyprland, ...).
//!
//! Wayland lets no app grab keys itself. Instead looma asks the desktop to
//! bind one shortcut per capture action, proposing the first key from
//! `config.toml` for each. The desktop asks the user to confirm the first
//! time and remembers the keys from then on; they are changed in the
//! desktop's own shortcut dialog (`Cmd::Configure`, the tray's Settings…).

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use futures_lite::StreamExt;

use crate::config::{Action, Config};

/// Requests from the daemon to the portal thread.
pub enum Cmd {
    /// Open the desktop's dialog to change looma's shortcuts.
    Configure,
}

/// Handle to the portal thread.
pub struct PortalKeys {
    tx: async_channel::Sender<Cmd>,
}

impl PortalKeys {
    /// Ask the portal thread to do `cmd`. False when the thread is gone (no
    /// portal, or it failed), so the caller can fall back.
    pub fn send(&self, cmd: Cmd) -> bool {
        self.tx.try_send(cmd).is_ok()
    }
}

/// Bind the shortcuts in a background thread; `on_action` runs (on that
/// thread) each time one is pressed.
pub fn spawn(cfg: &Config, on_action: impl Fn(Action) + Send + 'static) -> PortalKeys {
    let (tx, rx) = async_channel::unbounded();
    let shortcuts: Vec<NewShortcut> = Action::ALL
        .into_iter()
        .map(|a| {
            let trigger = cfg.get(a).iter().find_map(|s| xdg_trigger(s));
            NewShortcut::new(a.key(), a.label()).preferred_trigger(trigger.as_deref())
        })
        .collect();
    std::thread::spawn(move || {
        if let Err(e) = futures_lite::future::block_on(run(shortcuts, rx, on_action)) {
            eprintln!(
                "looma daemon: warning: global shortcuts portal unavailable: {e}; bind \
                 `looma capture` to a shortcut in your desktop settings (the tray menu also works)"
            );
        }
    });
    PortalKeys { tx }
}

async fn run(
    shortcuts: Vec<NewShortcut>,
    rx: async_channel::Receiver<Cmd>,
    on_action: impl Fn(Action),
) -> Result<(), ashpd::Error> {
    // Name looma to the portal (it has no sandbox to tell it), so the
    // desktop lists the shortcuts under looma.
    if let Ok(id) = crate::login::BUNDLE_ID.parse()
        && let Err(e) = ashpd::register_host_app(id).await
    {
        eprintln!("looma daemon: note: could not register the app id with the portal: {e}");
    }
    let portal = GlobalShortcuts::new().await?;
    let session = portal.create_session(Default::default()).await?;
    let mut activated = portal.receive_activated().await?;
    let bound = portal
        .bind_shortcuts(&session, &shortcuts, None, Default::default())
        .await?
        .response()?;
    for s in bound.shortcuts() {
        let key = match s.trigger_description() {
            "" => "(none)",
            k => k,
        };
        eprintln!("looma daemon: shortcut {}: {key}", s.description());
    }

    enum Next {
        Pressed(Option<ashpd::desktop::global_shortcuts::Activated>),
        Cmd(Option<Cmd>),
    }
    loop {
        let next = futures_lite::future::or(
            async { Next::Pressed(activated.next().await) },
            async { Next::Cmd(rx.recv().await.ok()) },
        )
        .await;
        match next {
            Next::Pressed(Some(ev)) => {
                // Only this daemon's single session delivers to our connection.
                if let Some(a) = Action::ALL.into_iter().find(|a| a.key() == ev.shortcut_id()) {
                    on_action(a);
                }
            }
            Next::Cmd(Some(Cmd::Configure)) => {
                if portal.version() < 2 {
                    eprintln!(
                        "looma daemon: this desktop cannot open its shortcut dialog for looma; \
                         change the keys in its keyboard settings"
                    );
                } else if let Err(e) = portal
                    .configure_shortcuts(&session, None, Default::default())
                    .await
                {
                    eprintln!("looma daemon: opening the shortcut dialog: {e}");
                }
            }
            // The signal stream or the daemon's channel closed.
            Next::Pressed(None) | Next::Cmd(None) => return Ok(()),
        }
    }
}

/// A config shortcut (`Ctrl+Shift+2`, `PrintScreen`) in the portal's trigger
/// syntax (`CTRL+SHIFT+2`, `Print`), from the XDG shortcuts spec. `None` when
/// it does not parse.
pub fn xdg_trigger(shortcut: &str) -> Option<String> {
    let mut parts: Vec<&str> = shortcut.split('+').map(str::trim).collect();
    let key = parts.pop().filter(|k| !k.is_empty())?;
    let mut out = Vec::new();
    for m in parts {
        let m = match m.to_ascii_lowercase().as_str() {
            "cmd" | "command" | "ctrl" | "control" | "cmdorctrl" | "commandorcontrol" => "CTRL",
            "alt" | "option" => "ALT",
            "shift" => "SHIFT",
            "super" | "meta" | "win" | "logo" => "LOGO",
            _ => return None,
        };
        if !out.contains(&m) {
            out.push(m);
        }
    }
    let key = if key.eq_ignore_ascii_case("PrintScreen") || key.eq_ignore_ascii_case("Print") {
        "Print".to_string()
    } else if key.len() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric()) {
        key.to_ascii_lowercase()
    } else if let Some(n) = key.strip_prefix(['F', 'f'])
        && !n.is_empty()
        && n.chars().all(|c| c.is_ascii_digit())
    {
        format!("F{n}")
    } else {
        return None;
    };
    out.push(&key);
    Some(out.join("+"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers_use_the_xdg_syntax() {
        assert_eq!(xdg_trigger("Ctrl+Shift+2").as_deref(), Some("CTRL+SHIFT+2"));
        assert_eq!(xdg_trigger("Cmd+Alt+A").as_deref(), Some("CTRL+ALT+a"));
        assert_eq!(xdg_trigger("Super+f5").as_deref(), Some("LOGO+F5"));
        assert_eq!(xdg_trigger("PrintScreen").as_deref(), Some("Print"));
    }

    #[test]
    fn bad_triggers_are_none() {
        assert_eq!(xdg_trigger(""), None);
        assert_eq!(xdg_trigger("Ctrl+"), None);
        assert_eq!(xdg_trigger("Hyper+2"), None);
        assert_eq!(xdg_trigger("Ctrl+Space"), None);
    }
}
