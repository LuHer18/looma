# looma

A lightweight screenshot tool in the spirit of Shottr, written in Rust + egui,
for macOS and Linux (X11 and Wayland).

- Capture a region or the whole screen → clipboard or PNG
- Annotate: arrows, rectangles, text, pixelate, highlighter
- Pin a capture in a floating always-on-top window
- Tray icon + global hotkey

## Why it stays light

looma is split into processes so nothing heavy sits in memory while you are
not capturing:

| Process | Lives | Holds a GPU/egui context |
|---|---|---|
| `looma daemon` | always (tray + hotkey) | no |
| `looma capture` | one capture: overlay + editor | yes, then exits |
| `looma pin` | while a pin is open | yes |
| `looma clip` | Linux only, until something else is copied | no |

Measured on macOS (Apple Silicon, 2940×1912 Retina screen, release build,
December 2026). `phys_footprint` is the memory the process really owns; `ps`
RSS also counts shared system frameworks.

| | CPU when idle | phys_footprint | RSS |
|---|---|---|---|
| Daemon, idle | 0% (0.00 s CPU over 30 s) | 12 MB | 72 MB |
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
looma capture --save f.png # full screen straight to a file, no UI
looma pin f.png            # pin an image (or `looma pin -` to read stdin)
```

Global hotkey: **Cmd+Shift+2** on macOS, **Ctrl+Shift+2** on Linux X11. On
Wayland, see below.

### In the capture overlay

| Key | Action |
|---|---|
| drag | select a region (no selection = whole screen) |
| E | open the annotation editor for the selection |
| Enter / Cmd+C | copy to the clipboard |
| Cmd+S | save to `~/Pictures/looma/looma-YYYY-MM-DD_HH-MM-SS.png` |
| Cmd+P | pin the selection |
| Esc | cancel |

On Linux, Cmd means Ctrl.

### In the editor

A arrow · R rectangle · T text · P pixelate · H highlighter · Cmd+Z undo.
Enter, Cmd+C, Cmd+S, Cmd+P and Esc work as in the overlay.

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

Not done yet: OCR, color picker, pixel ruler.
