# looma

A lightweight screenshot tool in the spirit of Shottr, written in Rust + egui,
for macOS and Linux (X11 and Wayland).

- Capture a region or the whole screen → clipboard or PNG
- Annotate: arrows, rectangles, text, pixelate, highlighter
- Pin a capture in a floating always-on-top window
- Preview card after each region capture: edit, copy, save, OCR, pin
- Tray icon + global hotkey

## Why it stays light

looma is split into processes so nothing heavy sits in memory while you are
not capturing:

| Process | Lives | Holds a GPU/egui context |
|---|---|---|
| `looma daemon` | always (tray + hotkey) | no |
| `looma capture` | one capture: overlay + editor | yes, then exits |
| `looma preview` | while the preview card is open | yes |
| `looma pin` | while a pin is open | yes |
| `looma clip` | Linux only, until something else is copied | no |

Measured on macOS (Apple Silicon, 2940×1912 Retina screen, release build,
December 2026). `phys_footprint` is the memory the process really owns; `ps`
RSS also counts shared system frameworks.

| | CPU when idle | phys_footprint | RSS |
|---|---|---|---|
| Daemon, idle | 0% (0.00 s CPU over 30 s) | 12 MB | 72 MB |
| Preview card | 0% | 54 MB | — |
| Pin 1200×900 | 0% | 69 MB | — |
| Pin full screen (scaled to 90% of the screen) | 0% | 226 MB | — |
| `capture --save` (headless, full screen) | 0.56 s total | — | 79 MB peak |

Release binary: 3.9 MB (`opt-level = "s"`, LTO, stripped).

## Build

Requires Rust (stable, edition 2024).

```sh
cargo build --release
# binary: target/release/looma
```

### Linux build dependencies

Not verified on a Linux machine yet. These are the system libraries the
dependencies link against (Debian/Ubuntu names; Fedora uses `-devel`):

```sh
sudo apt install build-essential pkg-config clang libclang-dev \
  libpipewire-0.3-dev libxcb1-dev libgbm-dev libwayland-dev \
  libxkbcommon-dev libegl1-mesa-dev
```

## Usage

```sh
looma daemon               # tray icon + global hotkey (run this at login)
looma capture              # interactive capture right now
looma capture --full       # full screen to the preview card
looma capture --choose     # overlay with the region / full-screen bar
looma capture --save f.png # full screen straight to a file, no UI
looma pin f.png            # pin an image (or `looma pin -` to read stdin)
looma preview f.png        # open the preview card for an image
```

Global hotkeys (Ctrl instead of Cmd on Linux X11; on Wayland, see below):

| Key | Action |
|---|---|
| Cmd+Shift+2 | capture a region |
| Cmd+Shift+1 | capture the full screen (straight to the preview card) |
| Print Screen | choose: a bar offers Region (drag) or Full Screen (click or F) |

Mac keyboards have no Print Screen key. On a PC keyboard plugged into a Mac it
arrives as F13; looma listens for both. On Linux, GNOME and KDE usually grab
Print Screen themselves. If looma can't register it, the daemon logs a warning;
free the key in your desktop's settings.

The tray menu offers Capture Region, Capture Full Screen, Settings… and Quit.

### Changing the shortcuts

Open **Settings…** from the tray menu (or run `looma settings`). Click **+ Add**
next to an action, press the new shortcut, then **Save**. The daemon picks up
the change right away. While you record a shortcut, the daemon's hotkeys are
paused, so pressing a current one records it instead of starting a capture.
Each action can have several shortcuts, or none.

They are stored in `~/.config/looma/config.toml`, which you can also edit by
hand (then send the daemon `SIGHUP`, or open and save Settings):

```toml
[hotkeys]
region = ["Cmd+Shift+2"]
full = ["Cmd+Shift+1"]
choose = ["PrintScreen", "F13"]
```

Shortcuts are `Cmd`/`Ctrl`/`Alt`/`Shift` plus a key (`2`, `A`, `F13`,
`PrintScreen`, …). A key without modifiers is only accepted for function keys
and Print Screen.

### In the capture overlay

Drag a region and release the mouse: the region is copied to the clipboard and
the preview card opens. Without dragging, keys act on the whole screen:

| Key | Action |
|---|---|
| Enter / Cmd+C | copy the whole screen |
| Cmd+S | save the whole screen to `~/Pictures/looma/looma-YYYY-MM-DD_HH-MM-SS.png` |
| Esc | cancel |

On Linux, Cmd means Ctrl.

### Preview card

A floating card in the bottom-left corner. It does not take focus from the app
you are in, so you can paste the capture right away. On macOS the card closes
by itself once you paste the capture somewhere with Cmd+V or Ctrl+V (as in
Claude Code in a terminal). Pasting from a menu does not close it. Otherwise it stays until you
close it. Drag it anywhere.

Starting a new capture closes an open card first (pins stay). The card's
capture stays on the clipboard.

Clipboard managers (Raycast, Maccy, …) do not record the capture while the card
is open. That way their automatic read does not count as a paste. They get it
when the card closes.

| Button | Key | Action |
|---|---|---|
| ✕ | Esc | close |
| pencil | E | open the annotation editor (Esc goes back to the card) |
| copy | Cmd+C | copy again and close |
| floppy | Cmd+S | save to `~/Pictures/looma/` and close |
| [a] | O | recognize the text (OCR) and copy it |
| pin | Cmd+P | pin the capture and close |

The keys work once the card has focus (click it).

OCR uses Apple's Vision framework on macOS (built in; the first run takes a few
seconds while macOS loads the model). On Linux it runs `tesseract`
(`sudo apt install tesseract-ocr`).

### In the editor

A arrow · R rectangle · T text · P pixelate · H highlighter · Cmd+Z undo.
Enter/Cmd+C copy, Cmd+S saves and Cmd+P pins the annotated image. Esc returns
to the card.

### Pin window

Drag to move it. Double-click or Esc closes it. Large images are scaled down to
fit 90% of the screen.

## Permissions and platform notes

### macOS

- **Screen Recording** is required. The first capture triggers the prompt;
  otherwise enable it in System Settings → Privacy & Security → Screen
  Recording for the app that launches looma (your terminal, or `looma`
  itself), then restart it.
- The global hotkey does not need Accessibility permission.
- Start at login: add `looma daemon` as a login item, or use a LaunchAgent.

### Linux X11

The tray uses StatusNotifierItem. GNOME needs the "AppIndicator and KStatusNotifierItem Support" extension. KDE, XFCE and most other desktops support
it out of the box.

### Linux Wayland

- Wayland does not let apps grab global keys, so the daemon does not register
  the hotkey. Bind `looma capture` to a shortcut in your desktop settings
  (GNOME: Settings → Keyboard → Custom Shortcuts; KDE: Shortcuts → Custom).
  The tray menu still works.
- Screen capture goes through GNOME Shell, the xdg-desktop-portal, or
  wlroots (screencopy), depending on the compositor. The portal may ask for
  permission on first use.
- Clipboard: on Linux the copied image would disappear when the capture
  process exits, so a tiny `looma clip` process keeps it available until you
  copy something else.

## Status

The MVP works on macOS. The Linux code paths compile only on Linux, so they have
not been built or tested yet.

Not done yet: color picker, pixel ruler.
