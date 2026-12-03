# looma-mvp
Low-resource Shottr-like screenshot tool in Rust + egui for macOS and Linux (Wayland + X11).
Architecture: tiny resident daemon (tray + global hotkey, no GPU) spawns a short-lived egui process per capture.

## Specs
- S1: "proyecto similar a Shottr pero con egui"
- S2: "que funcione par linux y mac principalmente"; Linux display servers: "Wayland + X11"
- S3: "La idea es disminuir el consumo" — idle daemon must not hold an egui/GPU context; egui lives only while a capture/editor/pin window is open.
- S4: MVP: "Captura de región/pantalla completa → portapapeles" ("El núcleo: seleccionar área, copiar y/o guardar PNG.")
- S5: MVP: "Editor de anotaciones" ("Flechas, rectángulos, texto, blur/pixelado, highlighter.")
- S6: MVP: "Pin flotante de captura" ("Ventana siempre-encima con la captura, como Shottr.")
- S7: Trigger: "Daemon con tray + hotkey global" ("Experiencia Shottr; daemon liviano, egui solo al capturar.")
- S8 (out of MVP): "Extras: OCR, color picker, regla de píxeles"
- S9: "Cuando tome la captura queria ver algo asi" (screenshot: floating dark card with ✕, drag grip, thumbnail, buttons edit/copy/save/OCR/pin). Answers: appears "Al soltar el mouse"; "Sí, copiar al aparecer"; OCR "Implementarlo ahora"; "Abajo a la izquierda, sin auto-cierre".

## Tasks
- T1 [S1,S3] Scaffold: git, cargo binary `looma` with subcommands `daemon`, `capture`, `pin <png>` — inline — commit: d6a8248 (done)
- T2 [S2,S4] Capture backend: macOS + X11 via xcap, Wayland via xcap (GNOME Shell → xdg portal → wlroots; ashpd not needed) — inline — commit: f7c01c1 (done; verified on macOS, Linux pending)
- T3 [S4] Capture overlay (egui): frozen screenshot, region/full selection, copy to clipboard, save PNG — inline — commit: 54e0efa (done; verified on macOS by user)
- T4 [S5] Annotation editor: arrow, rect, text, blur/pixelate, highlighter; flatten to PNG — inline + workers — commit: 98f8bf0 (done; verified on macOS by user)
- T5 [S6] Pin window: always-on-top borderless image window — worker + inline — commit: 6ac7b63 (done; verified on macOS by user)
- T6 [S7,S3] Daemon: tray (macOS tray-icon, Linux ksni/SNI) + global hotkey (global-hotkey on macOS/X11, GlobalShortcuts portal on Wayland, fallback: DE shortcut running `looma capture`); spawns child process — inline — commit: T6a 8ab5fb3 (done; verify PASS headless, manual tray/hotkey test pending on macOS); T6b: see L17 (done; Linux runtime unverified)
- T8 [S9,S8] Preview card after region capture (`looma preview -` process): auto-copy, edit (editor moves from overlay into the card), copy, save, OCR (macOS Vision, Linux tesseract CLI), pin — inline — commit: 2342604 + 4f71a44 (done; capture→card→paste-closes and crosshair verified on macOS by user)
- T7 [S3] Measure idle/active RSS & CPU, README with install/permissions notes — inline — commit: see L19 (done; interactive capture footprint not measured)

## Log
- L1 (user, verbatim): "Hola, dentro de esta carpeta quiero hacer un proyecto similar a Shottr pero con egui, que funcione par linux y mac principalmente. La idea es disminuir el consumo, dime que requieres y la vamos construyendo."
- L2 (user answers): MVP = "Captura de región/pantalla completa → portapapeles, Editor de anotaciones, Pin flotante de captura"; Linux = "Wayland + X11"; trigger = "Daemon con tray + hotkey global (Recomendado)"; toolchain = "Sí, instalalo vos".
- L3: rustup installed rustc 1.100.1 stable (aarch64-apple-darwin). Dev host is macOS; Linux paths need verification on a Linux machine.
- L4 (decision): clipboard on Linux is lost when the owning process exits; the daemon (long-lived) will own the clipboard, the capture child hands the PNG back via stdout/IPC. Standalone `looma capture` (no daemon) keeps a background clipboard holder (arboard wait) until replaced.
- L5: T2 verified on macOS: `looma capture --save` → 1920x1080 PNG in 0.23s; release binary 345K. xcap 0.9.11 handles Wayland internally.
- L6: T3 verified by user on macOS: selection exact, Cmd+S saves crisp PNG, focus returns to previous app (fix: remember frontmost app + restore before close; hide menu bar/Dock via presentationOptions). "Dark/blurry" copy was Ghostty translucent blurred background, not a bug. Follow-ups: save filename uses UTC (switch to local time); Linux clipboard ownership (L4) still pending.
- L7: Slice boundary 1 = d6a8248..65e7acd (T1-T3, ~519 authored lines). Next slice starts with T4.
- L8: PR #1 (T1-T3) merged into main by user request ("Puedes aceptar tu mismo la PR?"), merge commit 8598892. RDD assess: medium, reviewDue false (under_budget). No CI configured.
- L9: T4 verified by user on macOS (rect, arrow, pixelate, text burned in). Blur delivered as pixelate. Esc cancels whole capture (not back to selection). Engine src/annotate.rs, UI src/editor.rs; save filename now local time (libc localtime_r).
- L10: Slice 2 = 72f0ab8..1d38a81 (T4, ~965 authored lines, one feature unit: engine + UI + tests).
- L11: PR #2 (T4) merged into main by user request ("realiza el PR y mergealo"), merge commit 025d1ab. RDD assess: medium, reviewDue false.
- L12: T5 verified by user on macOS (Cmd+P pins selection; "pinned 614x469"). Cmd+P without a selection now does nothing (whole-screen pin just covered the screen). Pin process idle: 0% CPU, ~100 MB RSS (egui/GL baseline on macOS) - revisit in T7.
- L13: PR #3 (T5) merged into main by user request, merge commit 32c5642. RDD assess: medium, reviewDue false.
- L14 (T6 plan): split into T6a (daemon core: winit event loop without windows, macOS tray via tray-icon as Accessory app, global hotkey via global-hotkey crate Cmd+Shift+2 / Ctrl+Shift+2 for macOS+X11, spawns one `looma capture` child at a time) and T6b (Linux: ksni tray, Wayland GlobalShortcuts portal or DE-shortcut fallback, daemon-owned clipboard). Dev host is macOS only.
- L15: T6a committed 8ab5fb3 after user "Adelante continua". gentle-ai-verify: S3 PASS, S7 PASS headless (idle 0% CPU, ~74 MB RSS); tray rendering/hotkey delivery need manual check. Linux std target installed for `cargo check --target x86_64-unknown-linux-gnu`.
- L16 (decision, replaces L4): Linux clipboard is held by a detached `looma clip` helper (arboard SetExtLinux::wait) that exits when another app takes the clipboard — same pattern as `pin -`; works with or without the daemon, no IPC.
- L17: T6b: Linux tray via ksni (SNI over D-Bus, pure-Rust zbus; Capture/Quit menu, click = capture); Wayland skips the global hotkey (WAYLAND_DISPLAY set) and tells the user to bind `looma capture` as a DE shortcut (GlobalShortcuts portal deferred); `looma clip` helper per L16; pin spawn reuses clip::spawn_with_png; repo run through rustfmt. macOS: 48 tests pass, clippy clean. `cargo check --target x86_64-unknown-linux-gnu` is blocked on macOS by libspa-sys (xcap's pipewire dep needs Linux headers) — Linux build + runtime must be verified on a Linux machine.
- L18: PR #4 (T6) merged into main by user request ("haz el merge y seguimos con T7"), merge commit e863e66.
- L19: T7 measurements (macOS, release, 2940x1912 Retina): daemon idle 0% CPU, phys_footprint 12 MB (RSS 72 MB); pin 1200x900 idle 0%, 69 MB; `capture --save` 0.56 s, 79 MB peak RSS; binary 3.9 MB. Found + fixed: a full-screen-sized pin kept repainting (~9% CPU, 332 MB) because the window asked for more than the screen; pins now scale down to 90% of the monitor (full-screen pin: 0% CPU, 226 MB). README.md added (build, Linux deps — unverified, usage/keys, macOS Screen Recording, Wayland shortcut/clipboard notes). Interactive `looma capture` footprint needs a human at the overlay — not measured.
- L20: PR #5 (T7) merged into main by user request, merge commit 8ea04c9.
- L21: T8 built. Overlay: releasing a drag ≥4pt opens the card (overlay editor/E/Cmd+P removed; keys now act on the whole screen). Card: separate process, transparent rounded window, vector-drawn icons, macOS Accessory + activate_ignoring_other_apps(false) so focus stays in the user's app (checked: frontmost stayed ghostty). Idle 0% CPU, 54 MB. OCR via objc2-vision, threaded; first run ~26 s (model load), then 0.14 s; text clipboard via `looma clip --text` on Linux.
- L22 (user, T8 feedback): "cuando yo ya pegue la captura, deberia cerrarse automaticamente" + "no aparce el icono del cursor cuando uno usa el recorte habitual en mac". Fixes: overlay sets CursorIcon::Crosshair; macOS card puts the capture on NSPasteboard as a lazy promise (NSPasteboardItemDataProvider, PNG+TIFF) and closes on the first data request. Raycast (running on dev host) read the promise within 1 s → false "paste"; fixed by adding org.nspasteboard.TransientType; on exit `settle` rewrites real data without the marker so history managers still get it. Verified: card stays open with Raycast running; simulated paste (osascript PNGf read) closes it in <1 s; clipboard keeps the image after exit. Linux: no paste detection (card stays until closed).
- L23: user confirmed on macOS: paste closes the card, crosshair cursor shows ("SI lo identifico de manera correcta, y tambien vi el cursor en cruz").
- L24: user verified card Save + Edit→arrow→Save on macOS (files 18-57-58, 19-02-44). Cmd+Shift+2 "no funciona" was the daemon not running; started it (manual hotkey/tray check pending). User: "ese menu interno de edicion prefiero que sea con iconos en lugar de palabras" → editor toolbar now vector icons (new src/icons.rs shared with the card); screenshot-checked.
- L25: user: editor window could not be moved → toolbar empty area is now a drag grip. User: "Lo de capturar texto es lo que veo que no funciona" → OCR copied the text but the card never closed (close_at set with no repaint scheduled), so it looked stuck; fixed with request_repaint_after; verified card closes ~2 s after O with text on clipboard.
- L26: user bug "a veces ... se cierra rapido el menu" → daemon log showed a public.png request 805 ms after the promise with Ghostty frontmost and no paste (Claude Code's background "Image in clipboard" check). Fix: only a request with Cmd held (NSEvent modifierFlags) counts as a paste; background reads re-promise after 1 s (max 3). Verified: background read keeps card open, Cmd-held read closes it. Child stderr now goes to the daemon log; close reasons and clipboard requests are logged.
