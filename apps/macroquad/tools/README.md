# tools/

- `gen_slotmodel_reference.mjs` — regenerates `reference/slotmodel_expected.json`
  from the production slot-model functions (copied verbatim from
  `apps/web/src/ui/NowPlaying.tsx` @ 2531aea, tokens inlined). Run:
  `node tools/gen_slotmodel_reference.mjs > reference/slotmodel_expected.json`

- `ref_capture.mjs` — captures the Three.js reference app at the six
  comparison states. Expects `pnpm preview` on :4173 (production repo,
  read-only) and the tagged MP3s at `/tmp/reflib/t1..t6.mp3`. Imports
  through the `window.__moodwave.importFiles` seam, reloads (IndexedDB
  persistence), enters the first channel with tracks, drives the
  two-step navigation, and writes `shots/ref_<state>.png` +
  `shots/ref_<state>.json` (the `cards3d()` snapshot). Mid-transition
  states are captured progress-matched (rAF poll until the k=0 card's
  scale crosses the exact PoC eased value). Playwright is imported by
  absolute path from the production repo's pnpm store (no new deps).

- `compare_snapshots.mjs` — geometry gate: PoC snapshot JSON vs the
  reference `cards3d()` JSON per state and per slot `k` (reference rects
  halved from the 960×544 viewport). Threshold 0.01.

- `easing_gate.mjs` — transition-equivalence gate: solves the reference's
  eased progress `e` from the k=0 card scale in a mid-transition
  snapshot, then verifies every card's every field equals
  `from + (to−from)·e` with endpoints from the reference's own idle and
  pending snapshots (Δ = 0 proves identical interpolation + easing).

- `x_input_probe.py` — runtime input validation (Phase 3, updated in
  Phases 8–9): drives the interactive binary's real X11 event loop with
  synthetic keyboard and mouse events (ctypes + libX11, no new
  dependencies). Phase 9: it boots the app on the real engine with a
  scratch music dir (six 60 s synthetic WAVs under `/tmp`, never the
  user's library) and a scratch `MOODWAVE_DATA_DIR`, waits for the
  `counts [...]` seam, navigates the two-row grid to a channel the
  classifier actually populated, then asserts the two-step pending
  semantics, real playback transport (Space pause/resume — requires an
  audio-capable build + output device), F favourite persistence, the
  Phase 8 caption states and chip clicks (parsed from the app's
  `np playing=… favourite=… caption=… track=[…] chips=[…] rects=[…]`
  seam). Run from `apps/macroquad/` (the binary lives in the workspace
  `target/`): `python3 tools/x_input_probe.py :0 .
  ../../target/release/sensme-poc` (or under `Xvfb :99 -ac -screen 0
  640x360x24`).

- `gpu_probe.sh` + `egl_probe.c` — GPU/graphics evidence collector
  (Phase 4). Answers, with evidence, whether a *hardware* OpenGL
  renderer is reachable: compute visibility, WSL/WSLg versions, DRM
  nodes and their drivers, X11 DRI2/DRI3 presence, EGL driver selection
  on surfaceless/Wayland/X11, and the PoC's own `--glinfo`, ending with
  a `HARDWARE GL` / `SOFTWARE GL ONLY` / `NO GL DRIVER` verdict.
  Read-only. Run: `bash tools/gpu_probe.sh` (builds `egl_probe` itself).
  Use this *before* any hardware-rendering work to confirm the gate.

- `input_probe_win.ps1` — native Windows input validation (Phase 5,
  extended in Phases 6–9), counterpart of `x_input_probe.py`: posts
  real `WM_MOUSEMOVE/WM_KEYDOWN/WM_KEYUP/WM_LBUTTONDOWN/WM_LBUTTONUP`
  messages to the interactive window and asserts channel-screen
  navigation, letterbox hit-testing after a live resize (clicks computed
  from the snapshot's logical rects × the `viewport fit` line the app
  logs to stderr), bar clicks ignored, the Now-Playing two-step pending
  semantics, focus recovery (via the app's `S`-key snapshot, screen-
  aware: channel or NP), the Phase 7 options menu (section E: O
  opens, Up/Down/Enter/Left navigation, live toggles, All-Day grid
  rebuild, row clicks and scrim-click close — parsed from the app's
  `M`-key menu seam on stderr: `menu open=… page=… sel=… panel=…
  rows=[…]`, row rects scaled through the logged fit), the Phase 8
  now-playing furniture (section F: Space pause/resume, F favourite,
  state-dependent caption sets, idle collapse to `[O] Options`, action
  re-show, Space/Esc chip clicks — parsed from the app's `np …` seam:
  `np playing=… favourite=… caption=… track=[…] chips=[…] rects=[…]`),
  and Phase 9 engine behavior: the app boots with `MOODWAVE_MUSIC_DIR`
  pointed at `probe_music\` (six 60 s synthetic WAVs) and a scratch
  `MOODWAVE_DATA_DIR`; the probe waits for the `counts [...]` seam,
  navigates row-aware to a populated channel, and asserts the real
  track (`track=[id=…]`) and real WASAPI transport. Run inside
  Windows: `powershell -File tools\input_probe_win.ps1`. Notes:
  `SendInput` from a WSL-launched process cannot reach the console
  session — posting to the window is the supported path; miniquad
  button events read the cursor position updated only by
  `WM_MOUSEMOVE`, so clicks must be preceded by a move (see the script
  header); keys are posted as Win32 scan codes (O=0x18, M=0x32,
  X=0x2D, …).

- `stress_win.ps1` — Windows startup/render/shutdown cycles with RSS
  reporting (Phase 5 stability check).

## Native Windows build (Phase 5)

The canonical source lives in the production workspace (the shell is a
workspace member: `apps/macroquad/` + `crates/` + `fixtures/`); the native
build runs on a Windows-local copy of the whole repo (9P paths are too
slow/flaky for cargo+MSVC):

```bash
rsync -a --delete --exclude target --exclude .git --exclude node_modules \
  --exclude apps/web --exclude apps/macroquad/shots --exclude baseline \
  --exclude bench --exclude spike --exclude phase15 --exclude references-local \
  --exclude 'fixtures/formats/*[0-9]*.mp3' \
  /home/bruno/projects/sensme/ /mnt/c/Users/bruno/projects/sensme-win/
```

(standalone-era copies synced only this directory — that layout predates the
integration and no longer matches the workspace.) In the Windows copy: `build_win.bat`
(vcvars64 + `cargo build --release -p sensme-poc`), `run_win.bat <args>` (runs the
exe, stderr captured to `logs\last.log`), `test_win.bat`
(test/fmt/clippy). Toolchain: rustup `stable-x86_64-pc-windows-msvc`
+ VS 18 Build Tools + SDK 10.0.26100.
