# Phase 9 — Direct Rust Integration Report

**Goal (recap):** turn the standalone Macroquad PoC into one self-contained
native executable that runs on the real Moodwave engine — no HTTP server, no
Vite/browser, no JS runtime, no external backend, no duplicated SensMe engine.
Macroquad is the presentation layer; the copied engine crates are the single
source of truth for analysis, classification, selection and library state.

**Verdict: PASS.** The PoC now boots, scans, classifies, filters, displays and
plays real library data on both validated platforms, with every prior visual
gate still green.

---

## 1. What was integrated (and what was not)

Exactly four crates were copied **verbatim** from the production repo into a
Cargo workspace inside the PoC (`crates/`), preserving provenance and licenses:

| Crate | Role | Notes |
|---|---|---|
| `sensme-orig` | frozen PSP reconstruction engine | excluded from the workspace exactly as in production; its `integrity` test (Phase-14 file pins, public surface, SHA-256 NIST vectors) passes unchanged: **3/3** |
| `moodwave-psp-orig` | PSP-era classification adapter | `PSP_ENGINE_VERSION` gates stored classifications |
| `moodwave-audio` | deterministic feature extraction | f32 path, window semantics untouched |
| `moodwave-core` (feature `db`) | library + SQLite persistence | one `Library` connection, owned by the worker |

No web-only crates (`moodwave-ffi`, Tauri, apps) were copied. No path
dependency escapes the PoC tree — the app builds with the production repo
absent. Synthetic fixtures (`fixtures/formats/tone.*`) were copied for tests;
the user's private library is never used by any test or probe.

## 2. Architecture (as built)

Three layers, per `docs/PHASE9_INTEGRATION_ARCHITECTURE.md`:

1. **Presentation** (`src/` — macroquad): screens, tweens, letterbox, hit
   testing. Never touches `rusqlite` or DSP.
2. **Integration** (`src/appcore/`): the single bridge.
   - `model.rs` — typed contracts only: `EngineCommand`
     (ScanAndAnalyze / Rebuild / DeleteAll / Shutdown), `EngineEvent`
     (Status / Snapshot / Error), `EngineStatus`, `LibrarySnapshot`,
     `ClassifiedTrack`, `QueueEntry`. No stringly-typed protocol.
   - `engine.rs` — the worker thread owns the one `Library` connection
     (rusqlite `Connection` is not `Sync`); bounded-memory PCM streaming;
     feature-vector v2 layout mirrored from `moodwave-ffi`; `needs_analysis`
     skips tracks already classified at the current engine version.
   - `mod.rs` — `AppCore`: one snapshot copy, `poll()` drains events
     non-blocking each frame; `build_queue()` is a pure function of
     (snapshot, favourites, entry) — channel queues are real library slices.
   - `settings.rs` — JSON settings + favourites in `default_data_dir()`
     (`MOODWAVE_DATA_DIR` override; `%APPDATA%\moodwave` on Windows).
   - `playback.rs` — isolated playback component (§5).
3. **Engine** (`crates/`): unmodified copies.

Shot/bench/glinfo modes never boot the engine: the deterministic fallback
queue and fabricated dot grid are preserved there, keeping the frozen
snapshots byte-stable.

## 3. Engine ↔ UI wiring

- Boot precedence: `--music <dir>` → `MOODWAVE_MUSIC_DIR` → persisted
  `music_dir`; a scan+analyze is requested immediately.
- Every new snapshot refreshes grid counts (empty channels dim and are
  unselectable — the real PSP empty-channel path) and, if a channel is open,
  its Now-Playing queue.
- Entering a channel rebuilds the queue from the classified library and
  **starts playback of its first track** (PSP: "music playback directly from
  channel selection"). The transport state flips only on a real start.
- While the transport is on, confirming a different card switches the real
  audio to that track. Natural end-of-track flips the transport off — never
  a fabricated loop.
- Engine progress is surfaced as a top-left status line (`type.small` token,
  only while Scanning/Analyzing/Error) plus an `engine:` stderr seam.
- Options actions are real where the engine supports them: Music Scan,
  Clear and Rebuild / Delete All Music execute engine commands; Metadata
  Lookup and Block List remain honest no-ops (no such subsystem).
- Shutdown: macroquad 0.4.16 has no window-close query API, so
  `Drop for AppCore` is the shutdown hook — cancel flag, `Shutdown` command,
  playback stop, worker join.

## 4. Honesty rules enforced (AGENTS.md §3)

- **No fake playback success:** the UI flips to "playing" only when rodio
  actually starts the sink; failures log `playback: <reason>`.
- **No fabricated library state in interactive mode:** an empty channel can
  not be entered (counts gate); if the library empties under an open channel
  (Options → Delete All), the app stops playback and returns to the grid.
  The deterministic fallback queue exists **only** in shot mode.
- **Feature-off build is honest:** `--no-default-features` reports
  "built without audio support (`playback` feature)" on every play command.

## 5. Playback component (Tier 2, deliberate addition)

The engine has **no playback subsystem** (its decode path is an analysis-only
bounded window). Playback is a feature-gated component — `rodio` 0.20
(symphonia decode, cpal output) behind the default-on `playback` feature —
kept fully isolated from the render loop (cpal mixes on its own thread) and
from the worker. Linux builds need `libasound2-dev` (and `libasound2-plugins`
to reach WSLg's PulseAudio from ALSA); Windows uses WASAPI with no system
dependency. macOS would use CoreAudio via cpal — **not built or tested** (§8).

## 6. Bugs found and fixed during integration validation

- **Resume restarted the track:** `pause()` cleared the component's playing
  flag, so the resume branch never matched and Space-after-pause replayed
  from 0. Resume now keys on the live sink (same path, not drained).
- **Empty-channel entry fabricated a queue:** entering an empty channel fell
  back to the shot-mode queue. Removed; the counts gate blocks entry and a
  mid-session emptying returns to the grid (`ChannelState::abort`).
- **Probe navigation was row-blind:** the grid is two rows; the X11 probe
  pressed only Left/Right and landed on empty Favourites. Fixed to move rows
  (Up/Down) — which is what exposed the honesty bug above.

## 7. Validation evidence

### Linux (WSL2, llvmpipe — software GL; playback via ALSA→WSLg PulseAudio)

- `cargo test` **96/96** (default features) and **96/96**
  (`--no-default-features`); `sensme-orig` integrity **3/3**.
- Engine integration tests: `pipeline_classifies_fixtures_and_skips_current`
  (five tone fixtures → classified with binary channel scores; re-scan skips
  current) and `worker_thread_roundtrip_scan_delete_shutdown`.
- Interactive input probe (`tools/x_input_probe.py`, six 60 s synthetic WAV
  fixtures in a scratch dir, scratch data dir): **21/21 PASS** — counts seam
  → row-aware navigation → real queue in Now-Playing → real WASAPI-equivalent
  playback start on entry → Space pause/resume → F favourite persistence →
  caption collapse/re-show → chip clicks → Esc back. Zero playback errors.
- Shot gate: **JSON geometry 30/30 byte-identical** to the committed
  baselines; all Phase 8 NP PNGs pixel-identical; the older Phase 3–7
  baseline PNG diffs are **identical in file set and magnitude to the
  pre-integration run** (llvmpipe vs the hardware path the baselines were
  captured on; ≤1 LSB run-to-run noise reproduces with the *same* binary).
  Phase 9 changed zero pixels of shot mode.
- Release binary builds with and without `playback`.

### Windows (native MSVC, RTX 5070)

- `cargo build --release` + `cargo test --release`: **96/96**.
- `--glinfo`: `NVIDIA Corporation / GeForce RTX 5070 / 3.1.0 NVIDIA 621.47`
  (hardware path, as in Phase 5).
- Input probe (`tools/input_probe_win.ps1`, updated for Phase 9):
  **51/51 PASS**, including the new counts-seam navigation, real-track
  assertion (`track=[id=…]`), and real WASAPI transport checks
  (playing on entry, pause/resume, chip clicks).
- Shot gate: all Phase 8 NP states + `ch_idle` + `idle` **byte-identical**
  to the committed `shots_win/` baselines on NVIDIA; the differing files are
  the pre-Phase-6 carousel baselines, and the current Windows snapshot JSON
  matches the current Linux snapshot JSON **exactly** (the baseline JSON
  diff is the documented Phase 6 canvas-reporting change).
- Stress gate (`tools/stress_win.ps1`): 3 boot/kill cycles, no leftover
  processes.

### macOS / Metal

**NOT TESTED.** No macOS host is available. The Metal gfx API is requested
explicitly (`AppleGfxApi::Metal`) as established in Phase 3, cpal would use
CoreAudio, and the MSL shader sources ship alongside the GLSL ones — but no
macOS build or run has been performed. Treat all macOS claims as unverified.

## 8. Persistence & compatibility

- Engine DB (`library.db`) lives in the data dir, written by `moodwave-core`
  with its own schema — same crate, same schema as production; stored
  classifications carry the engine/weights versions, and the PoC only reads
  classifications produced by the current `PSP_ENGINE_VERSION` (never
  re-decodes for re-classification).
- App-level settings/favourites are separate JSON (not the engine DB),
  survive restart, and are exercised by the probes (favourite toggles
  persist across the probe run).

## 9. Deliverables

- `docs/PHASE9_INTEGRATION_ARCHITECTURE.md` (Phase 0 design).
- This report.
- Updated `README.md` (workspace layout, features, `--music`, data dir,
  Linux ALSA requirement).
- Updated probes: `tools/x_input_probe.py` (engine-aware, 21 checks),
  `tools/input_probe_win.ps1` (engine-aware, 51 checks).

## 10. Known limits

- Linux hardware GL remains blocked on this WSL2 machine (Phase 4 finding);
  Linux validation runs on llvmpipe. Windows covers the hardware path.
- Raw GPU frame time remains unmeasurable (driver vsync, Phase 5 finding).
- Metadata Lookup / Block List Settings stay no-ops (no engine subsystem).
- The PoC's vendored crates are a snapshot; re-syncing them from production
  is a manual step (integrity test guards `sensme-orig` only).
