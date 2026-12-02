//! looma: low-resource screenshot tool.
//!
//! Process model (keeps idle consumption minimal):
//! - `looma daemon`  : resident, no GPU/egui; tray + global hotkey; spawns children.
//! - `looma capture` : short-lived egui process (overlay + editor), exits when done.
//! - `looma pin <png>`: short-lived always-on-top window showing an image.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
looma - lightweight screenshot tool

Usage:
  looma daemon          Run the tray + global hotkey daemon
  looma capture         Capture the screen and open the selection overlay
  looma pin <file.png>  Pin an image in an always-on-top window
  looma help            Show this help
";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Daemon,
    Capture,
    Pin(PathBuf),
    Help,
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Command, String> {
    let mut it = args.into_iter();
    match it.next().as_deref() {
        None | Some("help" | "-h" | "--help") => Ok(Command::Help),
        Some("daemon") => Ok(Command::Daemon),
        Some("capture") => Ok(Command::Capture),
        Some("pin") => it
            .next()
            .map(|p| Command::Pin(PathBuf::from(p)))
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
        Command::Daemon | Command::Capture | Command::Pin(_) => {
            eprintln!("error: not implemented yet");
            ExitCode::FAILURE
        }
    }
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
        assert_eq!(parse(&["capture"]), Ok(Command::Capture));
        assert_eq!(parse(&["pin", "a.png"]), Ok(Command::Pin("a.png".into())));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(parse(&["pin"]), Err("pin: missing <file.png>".into()));
        assert_eq!(parse(&["nope"]), Err("unknown command: nope".into()));
    }
}
