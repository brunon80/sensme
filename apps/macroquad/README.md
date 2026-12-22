# apps/macroquad — `sensme-poc`

Native Macroquad shell recreating the Sony PSP SensMe Channels experience
(1:1 clean-room port of the web shell's frozen visual baseline), running the
real Moodwave engine through direct linking. Integrated into the production
workspace (December 2026) from the standalone PoC that lived at
`~/projects/sensme-macroquad-poc`.

One core, many shells (AGENTS.md §2): this crate is presentation + I/O only.
It consumes `moodwave-core`, `moodwave-psp-orig` and `moodwave-audio` from
`crates/` exclusively through the typed `src/appcore/` integration layer —
never rusqlite or DSP directly. The frozen engine (`crates/sensme-orig`)
stays byte-pinned, workspace-excluded and integrity-gated as in production.

## Status

Phases 1–10 of the standalone exploration are complete — the full phase
reports (hardware-rendering validation, Windows native validation, channel
selection, options menu, now-playing furniture, direct Rust integration,
web-fidelity sweep) are preserved in `docs/PHASE*.md`.

Post-integration verified state (2026-12-21, WSL2 Linux, llvmpipe):

- `cargo fmt --check` / `cargo clippy --workspace --all-targets -- -D warnings`
  / `cargo test --workspace` green (121 shell tests), frozen-engine integrity
  gate green (`cargo test --manifest-path crates/sensme-orig/Cargo.toml`).
- Engine-aware input probe `tools/x_input_probe.py`: **21/21** — real scan →
  classify → channel navigation → two-step pending → real playback transport
  (Space pause/resume over ALSA→Pulse) → favourites persistence → caption
  states → chip clicks → back to channels.
- Deterministic `--shot` captures byte-identical across runs (PNG + JSON) for
  the channel grid and now-playing screens.
- Native Windows validation (RTX 5070 hardware GL, WASAPI, 51/51 probe)
  passed in the standalone era (Phase 5/9); the import flow was exercised on
  Windows builds. Metal runtime still NOT TESTED (no macOS).

Desktop shell integration added 2026-12-22 (media session + tray +
close-to-tray; see the section below): Linux side verified green in-workspace
(178 shell tests, clippy `-D warnings`, fmt); the Windows-only modules are
type-checked against `windows` 0.54 for `x86_64-pc-windows-gnu` via a scratch
harness (the workspace itself cannot cross-build here — rusqlite's bundled C
has no mingw toolchain on this host), so the native Windows runtime check
remains with the Windows build loop (`check_win.bat`).

## Build & run

All commands below assume the CWD is `apps/macroquad/` — the shell's
`assets/` resolve relative to the process CWD (the same requirement the
standalone PoC had when run from its own root):

```sh
cargo run -p sensme-poc            # interactive: boots on Channel Selection
                                   # (arrows move the grid selection, Up/Down
                                   # switch the grid row, Enter enters,
                                   # Esc → Now-Playing; there the two-step
                                   # staging applies, Space pauses/resumes
                                   # real audio, F toggles the persisted
                                   # favourite, and the caption chips
                                   # [Esc]/[Space]/[F] (idle: [O]) are
                                   # clickable). O opens the options menu
                                   # (Up/Down/Enter/Left navigate, Esc/X
                                   # close); M prints the menu-state seam to
                                   # stderr; Space/F/S print the np furniture
                                   # seam; S writes snapshot.json and the
                                   # per-entry counts seam.
cargo run -p sensme-poc -- --music <dir>
                                   # scan + classify <dir> on boot (else
                                   # MOODWAVE_MUSIC_DIR, else the persisted
                                   # music dir). Runtime data (library.db,
                                   # settings.json) lives in MOODWAVE_DATA_DIR,
                                   # else %APPDATA%\moodwave (Windows) or
                                   # ~/.local/share/moodwave (Linux). The same
                                   # binding is what the empty-screen Import
                                   # action writes: the native folder dialog's
                                   # result is persisted as a location
                                   # reference (audio is never copied) and
                                   # survives restart exactly like --music.
cargo build -p sensme-poc --no-default-features
                                   # build without audio (playback commands
                                   # honestly report "built without audio
                                   # support")
cargo test -p sensme-poc           # slot model, tween, camera, scene,
                                   # channels, options, npview, render,
                                   # snapshot, appcore (contracts, queue
                                   # building, settings, engine worker)
cargo run -p sensme-poc -- --shot <state> --png out.png [--json out.json]
                                   # deterministic capture (window keeps the
                                   # frozen 480×272 baseline exact);
                                   # --size WxH captures the letterbox too.
                                   # NP states: idle|nav25|nav50|nav100|
                                   # pending|final; channel states:
                                   # ch_idle|ch_nav25|ch_nav50|ch_nav100|
                                   # ch_row|ch_enter|ch_exit|ch_press|
                                   # ch_hover|ch_menu|ch_menu_view|
                                   # ch_menu_help|ch_menu_about|np_menu;
                                   # furniture: np_full|np_collapsed|np_pause|
                                   # np_fav|np_enter|np_track2|np_dim;
                                   # marquee: np_marquee|np_marquee_end;
                                   # web-fidelity sweep: boot|empty|
                                   # update_card|update_status.
                                   # NOTE: the two np_marquee* captures may
                                   # differ by ≤4 AA-edge pixels (±1/channel):
                                   # the long-title glyph load pushes
                                   # macroquad's font atlas past its repack
                                   # threshold, whose sprite order varies per
                                   # process. All other captures are
                                   # byte-identical run-to-run.
cargo run -p sensme-poc -- --bench # 240-frame timing loop (`--bench np` for
                                   # now-playing)
cargo run -p sensme-poc -- --glinfo
                                   # print live GL vendor/renderer/version/
                                   # GLSL strings
```

Requirements: stable Rust, system OpenGL/X11 headers on Linux, plus
**`libasound2-dev`** for the default `playback` feature (`libasound2-plugins`
too, to reach WSLg's PulseAudio from ALSA — CI installs it). Windows needs
the MSVC toolset only (WASAPI, no system audio dependency). The native folder
picker needs an XDG portal backend or `zenity` on Linux (Windows/macOS use
the native dialogs; without a backend the picker honestly reports "no
selection" instead of faking one).

## Desktop shell integration (media session + tray + close-to-tray)

The native twin of the web shell's Media Session integration
(`apps/web/src/engine/mediaSession.ts`, ADR-017): the OS now-playing surface
shows the current track + album art and hardware media keys drive playback.

- **Windows** — System Media Transport Controls (SMTC): the Win10/11 media
  flyout (title/artist/album, async album art via the
  `InMemoryRandomAccessStream` store path, play/pause/next/previous/stop,
  scrub bar) + hardware media keys. Tray icon: `Shell_NotifyIcon` with the
  Moodwave web mark (the exe's embedded resource ID 1 — the same `app.ico`
  the Explorer icon uses), registered **version-4**: the Windows 11 (XAML)
  taskbar only delivers mouse callbacks to version-4 icons, so a legacy
  registration would render the icon but never see a right-click.
- **Linux** — MPRIS2 on the D-Bus session bus
  (`org.mpris.MediaPlayer2.Moodwave`): the freedesktop standard every desktop
  media surface speaks (KDE/GNOME overlays, media keys, media applets);
  album art is published as a `file://` URI cached under
  `<data dir>/media-art/`. Tray icon: StatusNotifierItem (the same app mark,
  embedded at build time).
- **macOS / other** — no native surface yet: one honest stderr note at boot,
  every call a no-op; the in-app transport keeps working.

**Close to tray** (Options → View Settings → "Close to tray", default OFF,
persisted): closing the window hides it — playback, the render loop and the
media session keep running. Left-clicking the tray icon restores the window;
right-click → **Open Moodwave** / **Close Moodwave** (Close quits for real,
tearing the surfaces down first). Platform honesty: a Wayland session cannot
hide another client's surface (no protocol exists, and the shell's Wayland
backend destroys on close), so there the option persists but closing quits as
usual, reported on stderr; the default X11 backend (WSLg's XWayland included)
works. Without a session bus / tray host (bare WSL shell, headless host) the
respective surface degrades to a one-time stderr note — never a fake.

Threading: each surface runs on a dedicated thread (Windows: WinRT STA + a
hidden message-pump window SMTC binds to; Linux: a small tokio runtime on a
D-Bus thread), talking to the render loop over `mpsc` channels — commands
(polled once per frame) and diff-based state updates (track/state changes +
a 500 ms playhead ticker), the same worker/channel pattern as the folder
picker. Dependencies are target-gated and add no new crate versions:
`windows` 0.54 (already compiled into the Windows tree via cpal's WASAPI
backend — only features added) and `zbus` 5 (already in the tree via
rfd/ashpd) + `ksni` 0.3 (Unlicense; the pure-Rust SNI client — chosen over
`tray-icon`, which drags in GTK/C). No new system dependencies on any
platform.

**Single instance**: launching the app again does not open a duplicate —
the running window is foregrounded (shown if it was hidden to tray) and the
second process exits before the engine/audio boot. Windows: a named mutex
(released by the OS on crash/kill, so a dead instance never blocks a
relaunch); Linux: `flock` on `<data dir>/instance.lock` (per-data-dir, so
the input probe's scratch `MOODWAVE_DATA_DIR` is unaffected).

## Validation tooling (`tools/`)

- `x_input_probe.py` — Linux runtime input validation (see Status above).
- `input_probe_win.ps1` / `stress_win.ps1` — native Windows counterparts.
- `ref_capture.mjs` + `compare_snapshots.mjs` + `easing_gate.mjs` — capture
  the web shell's Three.js reference states and gate the port's card
  geometry / transition equivalence against them (threshold 0.01 / Δ=0).
- `gen_slotmodel_reference.mjs` — regenerates `reference/slotmodel_expected.json`
  from the production slot-model functions (`apps/web/src/ui/NowPlaying.tsx`).
- `gpu_probe.sh` + `egl_probe.c` — read-only GPU/graphics evidence collector
  (run before any hardware-rendering work).

## Layout

- `src/` — `tokens` (design-token constants), `slotmodel` (ported slot
  math), `tween` (bezier port), `scene` (Now-Playing state machine +
  tweens), `npview` (now-playing furniture state: play/favourite/caption),
  `marquee` (now-playing line-scroll math — the web marquee keyframes),
  `channels` (Channel Selection state + globe geometry), `options`
  (options-menu state machine + item tables), `viewport` (letterbox fit +
  coordinate conversion), `camera` (calibrated perspective + NDC cameras),
  `shaders` (GLSL+MSL material sources), `render` (passes, CPU mesh
  rebuilds, textures, scene-RT + blit), `snapshot` (JSON diagnostics),
  `appcore/` (integration layer: typed engine contracts, worker thread that
  owns the single `Library` connection, settings/favourites persistence,
  isolated playback, native folder picker on its own `rfd`+tokio thread,
  and the OS desktop-shell integration — `appcore/shell.rs` facade with the
  Windows SMTC/tray (`shell/`) and Linux MPRIS/StatusNotifierItem
  (`shell/`) surfaces plus the platform window hide/show helpers
  (`x11win`, `win_hwnd`)),
  `main` (window, screen state machine, shot/bench modes).
- `assets/` — channel backdrops (JPEG, re-encoded for the 480×272 canvas),
  the daytime backdrop (`bg_day.png`), the app mark (`icon.png` — a copy of
  the Moodwave web mark `apps/web/public/icons/icon-512.png`, embedded for
  the Linux tray icon; provenance: `docs/UI_REFERENCES/PROVENANCE.md`), test
  covers (`covers/` — dev-only
  fixtures, not shipped by the installer; tracks without embedded art draw
  the synthesized placeholder, `src/placeholder.rs`), Source Sans 3 fonts
  (SIL OFL), placeholder glyph layers (`placeholder/`, embedded into the
  binary via `include_bytes!`). Clean-room/user-provided only — no Sony
  assets (AGENTS.md §7; provenance in the production repo's
  `docs/UI_REFERENCES/PROVENANCE.md`).
- `reference/` — `tokens.json` (read-only copy of
  `contracts/design-tokens/tokens.json`; all visual values must come from
  here — never hardcode ad-hoc values, AGENTS.md §6) and
  `slotmodel_expected.json` (generated reference).
- `shaders/` — Phase 1 porting notes (canonical sources live in
  `src/shaders.rs`).
- `tools/` — validation tooling (above).
- `docs/` — exploration phase reports (historical; standalone era).

## Windows workflow

`build_win.bat` / `run_win.bat` / `test_win.bat` / `check_win.bat` drive the
native Windows validation from a Windows-local copy of the source (9P paths
are too slow/flaky for cargo+MSVC). Since the integration the shell is a
workspace member, so the Windows-local copy must mirror the whole repository
(the engine crates + `fixtures/` live outside this directory); see
`tools/README.md`.

### Terminal diagnostics (Windows)

The exe is a GUI-subsystem build (`#![windows_subsystem = "windows"]`), so
double-clicking it never opens a CMD window beside the app. Started from a
cmd/PowerShell prompt instead, `src/console.rs` attaches the process to that
console, so the `eprintln!` diagnostics (engine errors, playback, snapshot
writes) show there. Launches that already redirect or pipe output —
`run_win.bat`'s `2> logs\last.log`, `cargo run` — hand the process valid
inherited handles, which are left untouched (the redirection still wins).
While attached, Ctrl+C/Ctrl+Break typed at the prompt are ignored (they
belong to the shell — the prompt returns immediately for GUI-subsystem
children); closing the terminal ends the app, same as a console build.

### Windows installer

`installer/` builds the single-file Windows setup (Inno Setup 6):

```bat
installer\build_installer.bat
```

One-time prereq on top of the MSVC + Rust workflow above:
`winget install -e --id JRSoftware.InnoSetup`. The script then

1. runs `cargo build --release -p sensme-poc` (workspace `target\release\`),
2. injects the crate version into the script (`/DMyAppVersion`, parsed from
   `Cargo.toml` so installer / exe / script never drift),
3. compiles `installer\moodwave.iss` → `installer\dist\Moodwave-<ver>-Setup.exe`.

The setup wizard: pick the install folder (default `%ProgramFiles%\Moodwave`),
then — on the *Select Additional Tasks* page — it **asks whether to create a
desktop shortcut** (default: yes). The shortcut, the setup exe, the installed
exe's Explorer/taskbar icon and the *Apps & Features* entry all use the
Moodwave web mark: `apps/web/public/icons/icon-512.png`, generated into
`installer\app.ico` (multi-resolution 16–256 px) and embedded into the exe at
build time (`build.rs` + `winres`, target-gated so it never touches
Linux/macOS builds). Shortcuts set *WorkingDir* to the install folder — the
shell loads `assets/` relative to its CWD.

Uninstall is standard Windows: *Apps & Features → Moodwave → Uninstall*
(Inno's `unins000.exe`) removes the program files and the desktop shortcut
the installer created.

## Linux installer (AppImage)

`installer/appimage/` builds the single-file Linux AppImage (x86-64) — the
counterpart of the Windows setup:

```sh
apps/macroquad/installer/appimage/build_appimage.sh
```

The script

1. runs `cargo build --release -p sensme-poc` (workspace `target/release/`),
2. assembles the AppDir under `installer/dist/AppDir` — the binary, the
   runtime assets (the same explicit groups `moodwave.iss` ships), the
   desktop entry + the Moodwave web mark (the `app.ico` source,
   `apps/web/public/icons/icon-512.png`), an `AppRun` exec shim and the
   non-system shared libraries (`libasound.so.2`, `libwayland-client.so.0`,
   `libffi.so.8`; the GL/X11 stack is *not* bundled — miniquad dlopen()s it
   at runtime, and bundling driver-adjacent GL libraries breaks hardware GL
   paths),
3. packages it with appimagetool (pinned release 1.9.1, sha256-verified,
   cached under `installer/appimage/.cache/`) →
   `installer/dist/Moodwave-<ver>-x86_64.AppImage`.

Build-time prereqs on top of the Rust workflow: `squashfs-tools`
(`mksquashfs`), `libasound2-dev` + `libwayland-dev` (the build-time link
deps of the playback and folder-picker stacks — the same set CI installs),
and `curl`/`wget` for the first run only.

Runtime on the user's machine: a normal desktop Linux (X11 or Wayland —
the system GL/X11 stack), FUSE (`libfuse2` on newer distros) or
`--appimage-extract-and-run`. The shell finds its own assets inside the
read-only mount (`$APPDIR/usr/share/moodwave`; `src/main.rs`), so it runs
from any working directory; relative `--music`/`--png`/`--json` args
resolve against the launch directory before the switch.

**glibc baseline:** the artifact only runs on hosts whose glibc is at least
as new as the build host's. CI builds on ubuntu-24.04 (glibc 2.39, the
widest supported baseline on GitHub Actions); a local build on a newer
host (e.g. Ubuntu 26.04) produces an AppImage that will not start on older
distros — build on (or via a container of) the oldest base to support.

Releases: every push to `dev`/`main` publishes the AppImage alongside the
Windows setup .exe (`.github/workflows/release.yml`, `linux-appimage` job):
`main` → rolling `v<ver>` full release, `dev` → per-push
`v<ver>-dev.<run>` pre-release.

## Boundary rules (post-integration)

- This crate is a workspace member but a shell: engine changes belong in
  `crates/` and flow to the shell through the workspace — the standalone
  era's one-way vendored `crates/` copies are retired (the shell consumes
  the production crates directly).
- The frozen PSP engine is never edited in place (AGENTS.md §4); a
  classifier change means a new frozen release with updated integrity pins.
- No Sony assets or trademarks (AGENTS.md §7); recreated assets record
  their reference source in the production repo's provenance file.
