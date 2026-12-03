//! looma: low-resource screenshot tool.
//!
//! Process model (keeps idle consumption minimal):
//! - `looma daemon`  : resident, no GPU/egui; tray + global hotkey; spawns children.
//! - `looma capture` : short-lived egui process (overlay + editor), exits when done.
//! - `looma pin <png>`: short-lived always-on-top window showing an image.
//! - `looma preview <png>`: short-lived card with actions for a capture.
//! - `looma clip`    : (internal, Linux) holds copied data on the clipboard.

mod annotate;
mod capture;
mod cards;
mod clip;
mod config;
mod daemon;
mod editor;
mod icons;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod login;
mod ocr;
mod overlay;
#[cfg(target_os = "macos")]
mod pasteboard;
mod pin;
mod platform;
#[cfg(target_os = "linux")]
mod portal_keys;
mod preview;
mod settings;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
looma - lightweight screenshot tool

Usage:
  looma daemon          Run the tray + global hotkey daemon
                        Defaults: Cmd+Shift+2 region, Cmd+Shift+1 full screen,
                        Print Screen choose (Ctrl instead of Cmd on Linux);
                        change them with `looma settings`
  looma capture         Capture the screen and open the selection overlay
  looma capture --full  Capture the whole screen and open the preview card
  looma capture --choose
                        Overlay with a region / full-screen chooser
  looma capture --save <file.png>
                        Capture the primary monitor straight to a PNG file
  looma pin <file.png>  Pin an image in an always-on-top window
  looma pin -           Same, reading the PNG from stdin
  looma preview <file.png>
                        Show the preview card (edit/copy/save/OCR/pin);
                        `-` reads the PNG from stdin
  looma clip [--text]   Put a PNG (or text) from stdin on the clipboard (on
                        Linux it stays running until another app replaces it)
  looma settings        Change the capture shortcuts
                        (saved in ~/.config/looma/config.toml)
  looma help            Show this help
";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Daemon,
    Capture { save: Option<PathBuf> },
    CaptureFull,
    CaptureChoose,
    Pin(pin::Source),
    Preview(pin::Source),
    Clip { text: bool },
    Settings,
    Help,
}

/// `-` means stdin, anything else is a file path.
fn source(arg: String) -> pin::Source {
    if arg == "-" {
        pin::Source::Stdin
    } else {
        pin::Source::File(PathBuf::from(arg))
    }
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Command, String> {
    let mut it = args.into_iter();
    match it.next().as_deref() {
        None | Some("help" | "-h" | "--help") => Ok(Command::Help),
        Some("daemon") => Ok(Command::Daemon),
        Some("settings") => Ok(Command::Settings),
        Some("clip") => match it.next().as_deref() {
            None => Ok(Command::Clip { text: false }),
            Some("--text") => Ok(Command::Clip { text: true }),
            Some(other) => Err(format!("clip: unknown option: {other}")),
        },
        Some("preview") => it
            .next()
            .map(|p| Command::Preview(source(p)))
            .ok_or_else(|| "preview: missing <file.png>".to_string()),
        Some("capture") => match it.next().as_deref() {
            None => Ok(Command::Capture { save: None }),
            Some("--full") => Ok(Command::CaptureFull),
            Some("--choose") => Ok(Command::CaptureChoose),
            Some("--save") => it
                .next()
                .map(|p| Command::Capture {
                    save: Some(PathBuf::from(p)),
                })
                .ok_or_else(|| "capture: --save needs <file.png>".to_string()),
            Some(other) => Err(format!("capture: unknown option: {other}")),
        },
        Some("pin") => it
            .next()
            .map(|p| Command::Pin(source(p)))
            .ok_or_else(|| "pin: missing <file.png>".to_string()),
        Some(other) => Err(format!("unknown command: {other}")),
    }
}

/// Launched by double-clicking looma.app (inside a bundle, no command):
/// run the daemon. Finder may pass a `-psn_…` process serial number.
fn launched_as_app() -> bool {
    let in_bundle =
        std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"));
    let no_command = std::env::args().skip(1).all(|a| a.starts_with("-psn_"));
    in_bundle && no_command
}

fn main() -> ExitCode {
    let args: Vec<String> = if launched_as_app() {
        vec!["daemon".into()]
    } else {
        std::env::args().skip(1).collect()
    };
    let cmd = match parse_args(args) {
        Ok(cmd) => cmd,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match cmd {
        Command::Help => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Command::Capture { save: Some(path) } => report(save_full_screen(&path)),
        Command::Capture { save: None } => report(capture_interactive(false)),
        Command::CaptureChoose => report(capture_interactive(true)),
        Command::CaptureFull => report(capture_full()),
        Command::Pin(source) => report(
            pin::load(&source)
                .and_then(pin::run)
                .map(|()| "pin closed".into()),
        ),
        Command::Preview(source) => report(
            pin::load(&source)
                .and_then(preview::run)
                .map(|()| "preview closed".into()),
        ),
        Command::Clip { text } => report(clip::hold(text)),
        Command::Settings => report(settings::run().map(|()| "settings closed".into())),
        Command::Daemon => report(daemon::run().map(|()| "daemon stopped".into())),
    }
}

/// Print the outcome and map it to an exit code.
fn report(result: Result<String, String>) -> ExitCode {
    match result {
        Ok(msg) => {
            println!("{msg}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn save_full_screen(path: &Path) -> Result<String, String> {
    let shot = capture::primary(capture::capture_monitors()?).ok_or("no monitors found")?;
    shot.image
        .save(path)
        .map_err(|e| format!("saving {}: {e}", path.display()))?;
    Ok(format!("saved {}", path.display()))
}

/// Whole primary screen straight to the preview card (copied, like a region).
fn capture_full() -> Result<String, String> {
    cards::close_all();
    let shot = capture::primary(capture::capture_monitors()?).ok_or("no monitors found")?;
    let (w, h) = shot.image.dimensions();
    let outcome = overlay::Outcome {
        action: overlay::Action::Preview,
        rect: capture::Rect {
            x: 0,
            y: 0,
            w: i64::from(w),
            h: i64::from(h),
        },
        annotations: Vec::new(),
    };
    overlay::apply(outcome, &shot.image)
}

fn capture_interactive(choose: bool) -> Result<String, String> {
    // A new capture replaces any open preview card (and keeps it out of the shot).
    cards::close_all();
    let shot = capture::primary(capture::capture_monitors()?).ok_or("no monitors found")?;
    let action = overlay::run(&shot, choose)?;
    overlay::apply(action, &shot.image)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, String> {
        parse_args(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_subcommands() {
        assert_eq!(parse(&[]), Ok(Command::Help));
        assert_eq!(parse(&["daemon"]), Ok(Command::Daemon));
        assert_eq!(parse(&["settings"]), Ok(Command::Settings));
        assert_eq!(parse(&["capture"]), Ok(Command::Capture { save: None }));
        assert_eq!(parse(&["capture", "--full"]), Ok(Command::CaptureFull));
        assert_eq!(parse(&["capture", "--choose"]), Ok(Command::CaptureChoose));
        assert_eq!(
            parse(&["capture", "--save", "s.png"]),
            Ok(Command::Capture {
                save: Some("s.png".into())
            })
        );
        assert_eq!(
            parse(&["pin", "a.png"]),
            Ok(Command::Pin(pin::Source::File("a.png".into())))
        );
        assert_eq!(parse(&["pin", "-"]), Ok(Command::Pin(pin::Source::Stdin)));
        assert_eq!(parse(&["clip"]), Ok(Command::Clip { text: false }));
        assert_eq!(parse(&["clip", "--text"]), Ok(Command::Clip { text: true }));
        assert_eq!(
            parse(&["preview", "-"]),
            Ok(Command::Preview(pin::Source::Stdin))
        );
        assert_eq!(
            parse(&["preview"]),
            Err("preview: missing <file.png>".into())
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(parse(&["pin"]), Err("pin: missing <file.png>".into()));
        assert_eq!(parse(&["nope"]), Err("unknown command: nope".into()));
        assert_eq!(
            parse(&["capture", "--save"]),
            Err("capture: --save needs <file.png>".into())
        );
        assert_eq!(
            parse(&["capture", "-x"]),
            Err("capture: unknown option: -x".into())
        );
    }
}
