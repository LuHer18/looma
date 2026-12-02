//! looma: low-resource screenshot tool.
//!
//! Process model (keeps idle consumption minimal):
//! - `looma daemon`  : resident, no GPU/egui; tray + global hotkey; spawns children.
//! - `looma capture` : short-lived egui process (overlay + editor), exits when done.
//! - `looma pin <png>`: short-lived always-on-top window showing an image.
//! - `looma clip`    : (internal, Linux) holds a copied PNG on the clipboard.

mod annotate;
mod capture;
mod clip;
mod daemon;
mod editor;
mod overlay;
mod pin;
mod platform;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
looma - lightweight screenshot tool

Usage:
  looma daemon          Run the tray + global hotkey daemon
                        (Cmd+Shift+2 on macOS, Ctrl+Shift+2 elsewhere starts a capture)
  looma capture         Capture the screen and open the selection overlay
  looma capture --save <file.png>
                        Capture the primary monitor straight to a PNG file
  looma pin <file.png>  Pin an image in an always-on-top window
  looma pin -           Same, reading the PNG from stdin
  looma clip            Put a PNG from stdin on the clipboard (on Linux it
                        stays running until another app replaces it)
  looma help            Show this help
";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Daemon,
    Capture { save: Option<PathBuf> },
    Pin(pin::Source),
    Clip,
    Help,
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Command, String> {
    let mut it = args.into_iter();
    match it.next().as_deref() {
        None | Some("help" | "-h" | "--help") => Ok(Command::Help),
        Some("daemon") => Ok(Command::Daemon),
        Some("clip") => Ok(Command::Clip),
        Some("capture") => match it.next().as_deref() {
            None => Ok(Command::Capture { save: None }),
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
            .map(|p| {
                Command::Pin(if p == "-" {
                    pin::Source::Stdin
                } else {
                    pin::Source::File(PathBuf::from(p))
                })
            })
            .ok_or_else(|| "pin: missing <file.png>".to_string()),
        Some(other) => Err(format!("unknown command: {other}")),
    }
}

fn main() -> ExitCode {
    let cmd = match parse_args(std::env::args().skip(1)) {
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
        Command::Capture { save: None } => report(capture_interactive()),
        Command::Pin(source) => report(
            pin::load(&source)
                .and_then(pin::run)
                .map(|()| "pin closed".into()),
        ),
        Command::Clip => report(clip::hold()),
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

fn capture_interactive() -> Result<String, String> {
    let shot = capture::primary(capture::capture_monitors()?).ok_or("no monitors found")?;
    let action = overlay::run(&shot)?;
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
        assert_eq!(parse(&["capture"]), Ok(Command::Capture { save: None }));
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
        assert_eq!(parse(&["clip"]), Ok(Command::Clip));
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
