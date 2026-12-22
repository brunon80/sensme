# Dynamic Normalizer — native Rust app (ADR-018)

Date: 2026-12-21
Scope: wire the recovered Dynamic Normalizer contract (ADR-018,
`docs/RE_DYNAMIC_NORMALIZER.md`) into the native app end to end —
measurement → persistence → playback gain → live toggle. The Sound
Settings toggle already existed (Phase 7 menu row, persisted in
`settings.json`, default ON) but was a pure UI state: nothing measured
loudness into the library and nothing applied a gain at playback.

## 1. What already existed vs. what this change adds

| Piece | Before | After |
|---|---|---|
| Loudness measurement | `load_pcm_streaming` already accumulates whole-track peak+RMS on the measurement-only mono downmix (`moodwave-audio::loudness`, v2) — the engine discarded it | persisted per track at analysis time |
| Gain mapping | `normalizer_gain(Loudness)` pure function (target RMS 0.10, bounds 0.2–3.0, peak ceiling 0.99, silence guard) — unused natively | computed once at analysis, stored beside the loudness |
| Library storage | core schema v2 (no loudness) | schema v3: `loudness` table + `store_loudness`/`loudness_for`/`all_loudness` |
| Playback gain | rodio `play_once` at unity, always | per-sample f32 gain filter with the PSP ramp |
| Toggle | UI state only | live: re-applies the gain to the playing track |

## 2. Changes

### Core (`crates/moodwave-core`) — additive only

- `models::LoudnessRecord` — the storage-side twin of
  `moodwave_audio::loudness::Loudness` + gain: `loudness_version`, `peak`
  (0.0–1.0), `rms` (0.0–1.0), `normalizer_gain` (1.0 = unity). No ts-rs
  export: it is a storage record, not an FFI/wasm contract shape.
- Schema v3 migration: `CREATE TABLE loudness (track_id PK REFERENCES
  tracks(id) ON DELETE CASCADE, loudness_version, peak, rms,
  normalizer_gain)` — numbered, additive, cascades like `analyses`/
  `classifications`; `clear_all` deletes it too.
- `store_loudness` (upsert), `loudness_for` (`Ok(None)` for pre-feature
  tracks — a state, never an error), `all_loudness` (one whole-library
  query, the `all_classifications` pattern).

### Engine worker (`appcore/engine.rs`)

- `analyze_one` stores the loudness record + gain right after the feature
  vector (same streaming decode — no second decode, no re-measure at
  playback; AGENTS §2).
- `needs_analysis` additionally fires when the stored loudness is missing
  or older than `LOUDNESS_VERSION`: a pre-feature library backfills its
  gains on the next scan (one-time re-decode; deterministic — the
  backfill test asserts bit-identical results, then a settled third scan).
  This is the one deliberate deviation from the web shell, which keeps
  `null` gains until "Clear and Rebuild".
- `publish_snapshot` delivers each track's stored gain in ONE
  `all_loudness` query (metadata-only snapshot discipline unchanged); a
  failed query degrades to "no gain" (unity) with an explicit error event —
  never a fabricated gain.

### Playback (`appcore/playback.rs`)

- `GainSource<S>` — per-sample f32 gain filter wrapping the decoded stream
  (`rodio::Decoder` → `convert_samples::<f32>()` → gain → sink). The f32
  domain matches the web `GainNode` (the Decoder yields i16; converting
  before the gain avoids quantizing at i16).
- `GainSignal` — atomic UI→audio retarget channel (target bits +
  generation counter). The audio thread picks a retarget up on its next
  sample; no lock is ever taken on the audio thread.
- Ramp: every gain change glides linearly over exactly **3136 samples** —
  the PSP ramp engine's 0x70 chunks × 28 samples (RE report §5), ≈71 ms
  @44.1 kHz. Sample-driven like the original's chunk counter (the web ramp
  is time-based over the same 3136/44100 s interval).
- `play(path, gain)` starts the new track's gain from the previous
  playback's level (`last_gain`) and ramps in — a track switch glides
  instead of jumping (web parity: `setGain` ramps from the current value).
  `set_gain(gain)` retargets a live sink; with nothing playing it is
  remembered for the next track. `stop()` drops the signal.
- Feature-disabled build keeps the identical API (honest error, no fake
  success).

### Shell wiring (`main.rs`)

- `normalizer_gain_for(entry, settings)` — the web `normalizerGainFor`
  rule: stored gain when the Sound Settings toggle is ON, unity otherwise
  or when the record predates the feature (never fabricate a gain).
- `try_start_playback` passes it to `playback.play`.
- `apply_action`: toggling the Normalizer setting re-applies the gain live
  (`playback.set_gain`), web parity (App.tsx re-runs `setGain` on every
  settings change).
- The stderr status line (`normalizer=…`) is unchanged — the input probes
  keep working.

## 3. Contract mapping (PSP original ↔ web ↔ native)

| Contract element | PSP original (recovered) | Web shell | Native app |
|---|---|---|---|
| Per-track scalar | `pcsd` (analysis-side; DB stores presence flag) | `loudness` + `normalizerGain` on the IndexedDB record | `loudness` table row (schema v3) |
| Gain mapping | closed firmware codec (not recoverable) | clean-room (`moodwave-audio::loudness`) | same crate, same function |
| Application point | firmware codec init (hypothesis) | Web Audio `GainNode` before the `<audio>` element | per-sample f32 `GainSource` before the rodio sink |
| Ramp | 0x70 chunks × 28 samples (chunk counter) | linear, 3136/44100 s (time-based) | linear, 3136 samples (sample-driven) |
| Toggle | ON/OFF in property.xml, default ON | localStorage, `setGain` live | `settings.json`, `set_gain` live |
| Pre-feature records | n/a | `null` → unity until rebuild | `None` → unity; backfilled on next scan |

## 4. Gates

- `crates/moodwave-core`: loudness roundtrip (bit-exact, incl. decimal-
  inexact f32 values), `all_loudness` parity, v2→v3 additive migration,
  replace-on-reanalysis, clear/delete cascades.
- `apps/macroquad` engine: fixtures store loudness at `LOUDNESS_VERSION`
  with gain == the deterministic mapping recomputed from the stored
  values; snapshot carries the gain; `needs_analysis` backfill matrix
  (missing / stale / current × fresh / stale weights); end-to-end pre-
  feature backfill → bit-identical results → settled third scan.
- `apps/macroquad` playback (`gain_tests`, no audio device): unity
  pass-through exact, track-switch glide linear over exactly 3136 samples
  with exact landing, live retarget restarts the ramp from the mid-glide
  level, zero gain mutes.
- Unchanged: `moodwave-audio::loudness` unit tests, web `normalizer.mjs`
  gate, `sensme-orig` integrity pins (the analysis path is untouched —
  loudness rides the existing streaming decode).
- Standing gates green: `cargo check/test --workspace`, fmt (per-member),
  clippy `-D warnings`, `--no-default-features` build.

## 5. Manual verification notes

- Import/scan a library after this change: the first scan re-analyzes
  every track once (visible in the update progress), after which scans
  skip everything (current classification + current loudness).
- Playing a quiet track with the toggle ON lifts it toward the target
  RMS; toggling the setting mid-playback glides the level over ~71 ms
  instead of jumping.
- Headless/CI builds without ALSA headers: `--no-default-features` still
  compiles; playback reports the honest "built without audio support".
