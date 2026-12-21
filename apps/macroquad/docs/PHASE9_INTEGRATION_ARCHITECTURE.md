# Phase 9 — Direct Rust Integration Architecture (Phase 0 discovery)

**Date:** 2026-12-09
**Scope:** repository discovery and integration-architecture design. No
implementation in this document. The production Moodwave repository and the
frozen PSP reconstruction are read-only inputs.

This is the Phase 0 deliverable required before any Phase 9 code change. It
records what exists, what is reused, and the target integration boundaries.

---

## 1. Existing crate inventory (production `~/projects/sensme`)

Cargo workspace `members = ["crates/*"]`, `exclude = ["crates/sensme-orig"]`.
Rust edition 2021, `rust-version 1.89`, toolchain pinned.

| Crate | Responsibility | Direct deps | Reused in Phase 9? |
|---|---|---|---|
| `sensme-orig` | Frozen, byte-pinned PSP SensMe classification engine (Phase 14 release). Vendored, integrity-gated. | `libm` | **Yes** (verbatim) |
| `moodwave-psp-orig` | Adapter around the frozen engine: PCM contract, native input chain, analysis-window policy, DB-column-bit mask → 13 core channels, gate-block fallback. | `sensme-orig` | **Yes** (verbatim) |
| `moodwave-audio` | Decode (symphonia) → original-rate interleaved i16 PCM; bounded-memory streaming decode; loudness; recoverable-error accounting. | `moodwave-psp-orig`, `serde`, `symphonia`, `thiserror` | **Yes** (verbatim) |
| `moodwave-core` | Domain models, SQLite persistence (`Library`), directory scanning (lofty), `CoreError`. `db` feature gates fs/sqlite. | `lofty?`, `rusqlite?`, `serde`, `thiserror`, `ts-rs` | **Yes** (verbatim, `db` on) |
| `moodwave-ffi` | UniFFI surface (`analyze_and_classify`). Thin orchestration reference. | audio, core, psp-orig, uniffi | **No** (UniFFI not needed; its orchestration is the reference pattern) |
| `moodwave-wasm` | wasm-bindgen surface. | audio, core(no-db), psp-orig, wasm-bindgen | **No** (web-only) |
| `moodwave-cli` | `moodwave` CLI: `psp-analyze`, `scan`, `export`. | audio, core, psp-orig, clap | **No** (CLI shell; its flow is the reference pattern) |

### 1.1 Dependency graph (the reusable subgraph)

```
sensme-orig (libm)
   └─ moodwave-psp-orig
         └─ moodwave-audio (symphonia, serde, thiserror)
moodwave-core (lofty, rusqlite[bundled], serde, thiserror, ts-rs)   ← independent of the above
```

The four reused crates form a closed subgraph with **no web-only or shell
dependencies**. `moodwave-core` does not depend on the audio/psp chain; the
application layer joins them. This is the exact set to extract.

## 2. Public APIs available for reuse

- `moodwave_audio::{load_pcm, load_pcm_bytes, load_pcm_streaming, load_pcm_with_report,
  load_pcm_bytes_with_report, AudioError, DecodeReport, StreamedDecode, PCM_CONVERSION_VERSION}`
  and re-exported `moodwave_psp_orig::Pcm`.
- `moodwave_psp_orig::{analyze_pcm, PspStream, PspOutcome, PspError, channel_scores,
  PSP_ENGINE_VERSION, ANALYSIS_WINDOW_VERSION, MAX_CHUNKS, analysis_retention_frames,
  analysis_window_offset_frames, analysis_prefix_frames, PSP_TO_CORE, PSP_CATEGORY_NAMES}`.
- `moodwave_core::Library::{open, open_in_memory, upsert_track, track_by_path, track_by_id,
  all_tracks, store_analysis, analysis_for, store_classification, classification_for, clear_all}`.
- `moodwave_core::scan::{scan_directory, ScanStats, AUDIO_EXTENSIONS}`.
- `moodwave_core::models::{Track, TrackId, Channel, Channel::ALL, ChannelScores, ToneAxes,
  FeatureVector, Classification, TONE_AXES}`.
- `moodwave_core::CoreError`.

## 3. Existing application state model

There is **no** long-lived application state object in the engine. The CLI and
FFI are stateless one-shot entry points:

- CLI `scan`: `Library::open(db)` → `scan_directory` → counters.
- CLI `psp-analyze`: `load_pcm(path)` → `analyze_pcm(pcm)` → `channel_scores(mask)` →
  names via `Channel::ALL[i].id()`.
- FFI `analyze_and_classify`: `load_pcm` → `analyze_pcm` → build a 28-value
  feature vector (20 pairs + mask + runs + chunks + fed_chunks + engine_mask +
  fallback_applied + analysis_channels + mono_unverified) + `channel_scores`.

So the **application state model is what Phase 9 must create** (see §11).

## 4. Audio and decoding pipeline

- Decode via symphonia (`gapless(false)` → raw decoder coordinates, matching the
  native captures). Output is original-rate interleaved i16 PCM (no downmix /
  resample / normalize before the engine — D-3).
- `load_pcm_streaming` bounds retained PCM to `analysis_retention_frames(rate)`
  (seek offset + ≈45 s window) while still decoding the whole track for loudness
  and packet accounting. **This is the bounded-memory path Phase 9 must use for
  library analysis** (AGENTS.md §2, §11).
- Supported rates: {22050, 32000, 44100, 48000}; channels 1 or 2. Others are
  rejected by the adapter (`PspError::UnsupportedRate/Channels`).

## 5. Classification pipeline

`analyze_pcm(pcm) → PspOutcome { mask, engine_mask, fallback_applied, pairs, … }`
then `channel_scores(mask) → [f32; 13]` (1.0 = member, 0.0 = not), ordered to
match `Channel::ALL`. The mask is read as **DB-column bits** (`CATEGORY_TO_BIT`);
`PSP_TO_CORE` maps PSP category → core channel index. Gate-block fallback picks
the argmin pair slot with a real category and is flagged `fallback_applied`.

## 6. Channel selection pipeline

Channel membership is binary per channel (the frozen engine emits a mask, not a
graded score). "Channel selection" in the UI = filter the classified library by
`channel_scores(track)[channel] >= 0.5`. There is no separate ranking engine;
ordering within a channel is an application concern (Phase 9 defines it).

## 7. Persistence model

SQLite (rusqlite bundled), `SCHEMA_VERSION = 1`, additive numbered migrations.
Tables: `tracks`, `analyses` (feature-vector f32 LE blob), `classifications`
(axis + channel f32 LE blobs). Feature vectors are endian-explicit for
cross-platform byte identity. `clear_all` keeps schema, drops rows (used for
rebuild). **Phase 9 preserves this schema unchanged.**

## 8. Playback capabilities and limitations

**No playback subsystem exists anywhere in the engine.** The only "playback"
references are the Dynamic Normalizer *gain* (a stored scalar for a future
playback stage) and loudness measurement. There is no output stream, sink, or
device code. Therefore Phase 9 must treat playback as a **deliberately
integrated local component**, not a reuse of existing engine code. The chosen
component and its isolation are documented in the implementation report; the
engine's decode path is analysis-only (bounded window) and is not a playback
pipeline.

## 9. Target integration architecture

Three layers, one process, one executable:

```
┌──────────────────────────────────────────────────────────────┐
│ Presentation (Macroquad)  — existing, unchanged screens       │
│   main.rs loop · scene.rs · channels.rs · npview.rs ·         │
│   options.rs · render.rs · viewport/camera/tokens/tween       │
├──────────────────────────────────────────────────────────────┤
│ Application integration layer (NEW, in the PoC crate)         │
│   appcore::model    typed state + events + commands          │
│   appcore::engine   background worker owning the Library     │
│   appcore::settings settings + favourites persistence        │
│   appcore::datadir  platform user-data dir                   │
│   appcore::playback isolated local audio output (Tier 2)     │
├──────────────────────────────────────────────────────────────┤
│ Engine (copied verbatim into the PoC workspace)               │
│   moodwave-core · moodwave-audio · moodwave-psp-orig ·        │
│   sensme-orig (frozen, integrity-gated)                       │
└──────────────────────────────────────────────────────────────┘
```

- The UI never touches `rusqlite` or DSP directly; it consumes `appcore` types.
- The worker thread owns the single `Library` connection (rusqlite `Connection`
  is `Send` but not `Sync`; keeping it thread-confined avoids sharing).
- The main loop drains typed events each frame (non-blocking) and sends typed
  commands; long work never blocks rendering.
- One classified-library snapshot lives in the app layer (built by the worker),
  never duplicated per screen.

### 9.1 Workspace layout (PoC becomes a Cargo workspace)

```
sensme-macroquad-poc/
  Cargo.toml            [package] sensme-poc + [workspace] members/exclude
  crates/
    sensme-orig/        verbatim copy (VENDORED.md + integrity test intact)
    moodwave-psp-orig/  verbatim copy
    moodwave-audio/     verbatim copy
    moodwave-core/      verbatim copy (db feature)
  fixtures/formats/     tone.{mp3,flac,ogg,m4a,wav} (synthetic test fixtures only)
  src/                  presentation + appcore integration layer
```

No path dependency points outside the PoC. The app builds with the production
repo absent. `sensme-orig` stays `exclude`d from the workspace (lint policy) and
is consumed as a path dependency; its integrity test re-verifies the five
byte-pinned files after the copy.

## 10. Identified risks and compatibility constraints

- **Frozen engine integrity:** the five `sensme-orig` files must remain
  byte-identical after the copy or `tests/integrity.rs` fails. Mitigation: copy
  verbatim; run the integrity test in the PoC.
- **ts-rs export tests** in `moodwave-core` write to `../../../contracts/generated/`
  (resolves to the PoC root). Harmless; they create the dir. Kept for provenance.
- **No playback in the engine:** see §8. Risk of faking — mitigated by an honest,
  isolated component and explicit "not validated on this host" reporting.
- **rusqlite `Connection` is not `Sync`:** must stay on the worker thread.
- **Bounded memory:** must use `load_pcm_streaming`, not `load_pcm`, for library
  analysis (AGENTS.md §11).
- **Visual regression:** the three screens are validated. Integration must not
  change shot-mode output. Mitigation: shot mode keeps the deterministic
  fallback queue/dots; real data is used only in interactive mode.
- **Windows/Linux/macOS builds:** engine adds `symphonia` (pure Rust), `lofty`,
  `rusqlite` (bundled C SQLite — already a production build requirement), and
  (Tier 2) `cpal` for audio. Documented as runtime/build requirements.
- **Channel-count semantics:** the engine emits binary membership; the UI's
  "empty channel" path (dimmed, unselectable) becomes real once counts are wired.

## 11. Application state + event contracts (target)

State (app layer):
- `LibrarySnapshot { tracks: Vec<ClassifiedTrack>, counts per Entry }`
- `ClassifiedTrack { id, path, title, artist, album, duration_ms, modified_epoch,
  channels: [bool; 13] }`
- `NowPlayingQueue { channel: Entry, tracks: Vec<TrackMeta> }`
- `Settings { show_clock, show_captions, dynamic_normalizer, all_day_channels,
  music_dir, favourites: Vec<TrackId> }` (persisted JSON in the user-data dir)
- `EngineStatus { Idle | Scanning | Analyzing{done,total,current} | Ready | Error }`

Commands (UI → worker): `ScanAndAnalyze`, `Rebuild`, `DeleteAll`, `Shutdown`.
Events (worker → UI): `Status(EngineStatus)`, `Snapshot(LibrarySnapshot)`,
`Error(String)`. All typed enums/structs — no stringly-typed protocol.

## 12. Do-not list (hard boundaries carried into implementation)

- No modification of the production or frozen repos.
- No path dependency outside the PoC; no symlinks/submodules.
- No new DB schema (preserve v1); any app-level persistence is separate JSON.
- No second classifier / channel engine in Macroquad.
- No fabricated metadata or classification.
- No redesign of the three screens.
- No commits/pushes.
