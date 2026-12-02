# SensMe Integration — Test Plan (Phase 15)

Design only. No tests were implemented. The frozen repo's existing tests and
golden vectors remain the authoritative engine-level regression and are **not
moved or modified**.

---

## 1. Layered strategy

```
L1 Engine-level (frozen repo)      — existing, authoritative, unchanged
L2 Vendored-integrity (app repo)   — new, cheap
L3 Adapter/boundary unit tests     — new
L4 Decoder tests                   — new
L5 Pipeline integration tests      — new (worker + IndexedDB, Playwright)
L6 Differential end-to-end         — new, bridges L1 corpus to app contract
```

## 2. L1 — Engine regression (stays in the frozen repo)

- `cargo test` in `sensme-orig`: `tests/native_dsp.rs`, `tests/selection.rs`,
  `tests/query_gate.rs` (19 tests, Phase 14 reproducibility: 19 passed).
- 219 golden vectors + native differential corpus (`phase9/`, `phase12c/`)
  stay in the frozen repo. CI option: a job that checks out the frozen repo
  path and runs its suite — reference artifacts never enter the app repo.
- App CI must **not** re-implement these; it consumes the engine as a
  black box from L3 up.

## 3. L2 — Vendored baseline integrity (app repo)

- Unit test hashing the vendored `crates/sensme-orig` files against the Phase
  14 sha256 pins (`2145292f…`, `f6a23351…`, `fc65f4c2…`, `d22993b0…`,
  `ecbb549a…`). Any drift fails the build → proves the app's engine is the
  frozen baseline.
- Test that the vendored crate exposes the expected public surface (compile-time
  API check) so accidental edits are caught.

## 4. L3 — Adapter / WASM boundary unit tests (Rust, host + wasm target)

PCM conversion & contract:
- Rate gate: 22 050/32 000/44 100/48 000 accepted; 8 000/16 000/24 000/
  88 200/96 000 → `UnsupportedRate`.
- Channel gate: 1/2 accepted; 0/3/5.1 → `UnsupportedChannels`.
- Mono input flagged (GAP-6 marker) but processed.
- Buffer length: <1 full chunk → `TooShort`; exact-multiple and
  non-multiple-of-1024-word tails → tail dropped, no padding (assert
  `chunks == floor(words/1024)`).
- Interleaving: stereo L/R order preserved into `native_downmix` math.
- i16 range: f32→i16 conversion clamps at ±full-scale; pinned rounding rule.

Session lifecycle:
- `PspStream` new → push batches (any split) → finish equals whole-track
  `analyze_pcm` result **bit-for-bit** (streaming/whole-track determinism
  property from the frozen contract §10).
- Two streams interleaved (A chunks, B chunks, A chunks…) → same results as
  sequential (state isolation).
- Cancel/drop mid-stream → no leak, no poisoned registry (handle reuse test).

Output mapping:
- `record_query` category IDs → `channel_scores` via `PSP_TO_CORE`
  (permutation test exists today in `moodwave-wasm`; extend to assert
  **DB-bit mask → same scores** path, locking the §4.3 bug fix).
- Feature-vector v2 layout: 23 values, order pairs/mask/runs/chunks.
- Error surface: every `PspError` variant maps to a distinct `JsError`
  message; mask-0-with-chunks>0 (gate-blocked) is distinguishable from
  `TooShort`.

## 5. L4 — Decoder tests (extend `moodwave-audio/tests/formats.rs` pattern)

- New PCM-preserving entry: for each fixture in `fixtures/formats/`
  (tone.wav/mp3/flac/ogg/m4a + real MP3s), assert returned
  `sample_rate`/`channels` equal the file's true values (no resample,
  no downmix) — contrast with `load_mono_bytes` behavior.
- 24 kHz and 96 kHz synthetic fixtures → decoder succeeds, adapter rejects
  (rate gate), error message names the rate.
- Mono fixture → `analysisChannels == 1` + GAP-6 flag.
- Corrupt/truncated files (truncated MP3, zero-byte, garbage) → typed decode
  errors, no panics.
- Large file (≥10 min synthetic) → memory high-water recorded (budget gate,
  threshold set in Phase 16 after measurement).
- Metadata extraction unchanged (`music-metadata` on main thread — existing
  behavior, smoke test only).

## 6. L5 — Pipeline integration tests (Playwright, existing gate pattern)

Following `apps/web/scripts/*.mjs` conventions with `public/tone.mp3`:
- Import → analyze → record persisted with new version pin + metadata fields.
- Decode → PCM → WASM → classification appears in `memberChannels`; channel
  tiles and now-playing dots update (UI untouched assertions).
- Cancellation mid-analysis → no record; re-import analyzes cleanly.
- Recovery: reload page mid-import → no partial records; completed tracks
  persist (IndexedDB).
- Re-analysis: bump version pin → `rebuildLibrary()` re-classifies all
  records; scores change only per expectation.
- Progress messages observed (done/total monotonic).
- Duplicate import skipped (dedup key).

## 7. L6 — Differential end-to-end (bridge to native evidence)

- **Engine-level differential stays in the frozen repo** (L1). The app-level
  differential is narrower: for the app's real MP3 fixtures, run
  (a) frozen `analyze_native` on PCM extracted by the frozen repo's harness
  and (b) the app pipeline on the same file; assert identical masks. This
  tests the *plumbing* (decode→i16→adapter→mask) without moving captures.
- MUSICDB.DAT ground truth (237 physical-PSP classifications): usable only
  for **final-classification comparison** on the tracks present on the
  original memory stick (two of them are in the workspace: the same MP3s in
  `~/projects/` root). Comparison must be reported as directional evidence —
  host decoder ≠ PSP hardware decoder (provenance rule). Never a bit-exact
  claim.
- Explicit non-goal: no test may assert host/PSP decoder equivalence; test
  names and reports must phrase results as "engine output on host-decoded
  PCM".

## 8. Regression gates for the swap

Phase 16 acceptance must include:
1. L2 hash test green (vendored == frozen).
2. Frozen repo `cargo test` green at the pinned hashes.
3. L3 streaming == whole-track determinism test green.
4. Existing app gates (`fourc-firefox.mjs`, `normalizer.mjs`, `mediasession.mjs`,
   `mobile.mjs`) still green — proves UI/playback untouched.
5. New mask-mapping test green (bug §4.3 fixed).
6. Golden-vector wasm CI gate (Phase 4d open item) may reuse the frozen
   suite instead of re-deriving vectors.
