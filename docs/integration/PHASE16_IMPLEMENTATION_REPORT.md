# Phase 16 — Implementation Report

## Complete replacement of the legacy SensMe classifier

**Status: COMPLETE.** The frozen, reverse-engineered PSP SensMe classification
engine (`sensme-orig`) is now the **only** production classification engine in
Moodwave. The legacy FFT-512/FFT-1024 PSP classifier (`moodwave-psp`) and the
v1 tone-axis pipeline (`moodwave-classify` + feature DSP) have been removed.

All work was done in the application repository `/home/bruno/projects/sensme`.
The frozen reconstruction repository `/home/bruno/projects/decomps/sensme_channels`
was treated as strictly read-only (vendoring only, verified by hash).

Decisions and their rationale are in `PHASE16_IMPLEMENTATION_DECISIONS.md`
(written before any production change). This report records what was built and
the verification evidence.

---

## 1. What shipped

### 1.1 Vendored frozen engine — `crates/sensme-orig` (Gate A)

The five production files of release `sensme-orig-0.1.0-phase14-frozen` were
vendored byte-for-byte:

| File | SHA-256 (pin) |
|---|---|
| `Cargo.toml` | `d22993b07220c07b99b70340851c07f32f887b84281b215eb3d7e04af32880c4` |
| `Cargo.lock` | `ecbb549a9d4396057d7aac2add0363ba2468626a2413a13d7168a55c795f4f5a` |
| `src/lib.rs` | `2145292f9f49e2ac0d4ffe33b1cf3fd78c70e66cc63efff461b67d312c52599a` |
| `src/tables.rs` | `f6a23351f895df4efcef8d4865d6e7645894cd3058ef136dd079362c586e49d6` |
| `src/tables_resample.rs` | `fc65f4c26a659c7a78fe883e9973fe09c874ca699c8720fe24240afac6f5326d` |

`tests/integrity.rs` re-hashes every vendored file against these pins on each
test run, self-validates its own SHA-256 against NIST vectors, and enforces a
compile-time public-surface gate (the frozen API the adapter depends on must
remain present). Research tools, Python harnesses, and capture corpora were **not**
vendored. `VENDORED.md` records the release id, the freeze rule, the hash table,
the not-vendored list, and the GAP-2 / GAP-6 / decoder caveats.

### 1.2 Adapter — `crates/moodwave-psp-orig` (Gates B/C)

A pure-Rust adapter (no wasm dependencies) around the frozen engine. It owns:

- **PCM contract** (`Pcm`): interleaved i16 at the original decoded rate and
  channel count. No downmix, no resample, no normalization before the engine
  (D-3). The engine's native input chain does the PSP-faithful downmix + resample.
- **Input gates**: sample rate outside {22050, 32000, 44100, 48000} →
  `PspError::UnsupportedRate` (no silent resample, D-10); channels other than
  1/2 → `PspError::UnsupportedChannels`.
- **Analysis window** (D-8): drives `NativeChain` + `Session` directly, feeding
  at most **969 output chunks** (the PSP analysis window observed in every
  capture), then `record_open_backfill` + `channel_mask`. Whole-track
  (`analyze_pcm`) and chunk-batched streaming (`PspStream`) are bit-identical.
- **Mask mapping** (D-5, the latent-bug fix): the final mask is read as
  **DB-column bits** and mapped to the 13 core channels via `PSP_TO_CORE`.
  This replaces the legacy `mask >> cat & 1` category-ID-bit mis-mapping.
- **Gate-block fallback** (D-9): when the faithful engine mask is empty, a
  product heuristic picks the arg-min pair slot and emits a **DB-column bit**
  (via `CATEGORY_TO_BIT`), flagged `fallback_applied`. It is disclosed as a
  non-native product behavior, never a native one.

### 1.3 Decode entry — `moodwave-audio` (Gate D)

`load_pcm` / `load_pcm_bytes` decode to original-rate interleaved i16 PCM via
symphonia, converting the decoder's normalized f32 with the pinned formula
(D-12): `clamp(round_half_away_from_zero(f × 32767))`, NaN→0, ±Inf→±32767/−32768.
Conversion version pin `f32i16-1`. Loudness (ADR-018) is measured on a
measurement-only mono downmix of that PCM (never fed to the engine);
`LOUDNESS_VERSION` bumped to 2.

### 1.4 WASM bridge — `moodwave-wasm`

`psp_analyze_and_classify` is the only analyzer export. It decodes PCM, runs the
adapter, measures loudness + normalizer gain, and returns the contract-shaped
`AnalysisResult`. Feature-vector layout **v2** (28 values): 20 pair accumulators,
final mask, run count, session chunk count, output chunks fed, faithful engine
mask, fallback-applied flag, analysis channel count, mono-unverified flag.
`contract_meta()` now carries only the engine pins
(`pspAlgorithmVersion`, `pcmConversionVersion`, `loudnessVersion`) and channel ids.

### 1.5 Persistence migration — IndexedDB v1 → v2 (Gate E)

Additive, versioned, no data loss:

- `DB_VERSION` 1 → 2. A new `meta` object store is created on upgrade (the v1
  `tracks`/`audio` stores are untouched).
- The `meta` store holds one row: the **engine fingerprint**
  `pspAlgorithmVersion | pcmConversionVersion | loud<version>`
  (currently `psp-orig-0.1.0-frozen|f32i16-1|loud2`).
- On boot, the app compares the stored fingerprint to the live engine's. A
  mismatch (or a missing row, i.e. a pre-v2 library) triggers `rebuildLibrary()`
  — re-analysis of every stored track from its stored audio bytes with the
  frozen engine — reusing the existing PSP rebuild progress card. The
  fingerprint is then stored. A matching fingerprint does **not** reprocess.
- A manual Options → Database rebuild also refreshes the fingerprint.

### 1.6 Legacy removal (Gate F)

Removed entirely:

- `crates/moodwave-psp/` — the FFT-512/FFT-1024 PSP classifier.
- `crates/moodwave-classify/` — the v1 12-tone-axis classifier.
- `crates/moodwave-bench/` — the v1 classifier bench/calibration (depended on
  `moodwave-classify`; the frozen engine needs no weight tuning).
- `moodwave-audio` v1 DSP: `features.rs`, `chroma.rs`, `mfcc.rs`, `onset.rs`,
  `spectral.rs`, `stft.rs`, `tempo.rs`, `hpss.rs`; `load_mono`,
  `load_mono_bytes`, `downmix_mono`, `resample` (rubato), the `Audio` struct,
  `analyze_file`/`analyze_audio`/`analyze_bytes`, and the v1 version pins.
  rubato + rustfft dropped from the workspace.
- `moodwave-wasm`: `analyze_bytes`, `classify_features`, `analyze_and_classify`,
  `classify_vector`, and the v1 `contract_meta` fields.
- Worker `psp === false` legacy branch; `engine.analyze` `psp` parameter.
- CLI v1 commands `Analyze`, `Classify`, `Bench`, `Generate`, `Tune`.

Rewired to the new engine: `moodwave-cli` (`psp-analyze`), `moodwave-ffi`
(`analyze_and_classify` only), `moodwave-wasm`, the web worker.

Preserved (shared): `moodwave-core` Channel model + SQLite storage + lofty scan
+ the `TONE_AXES`/`Classification.axes` contract shape (filled empty by the PSP
engine — UI-inert, the UI reads channel scores); the symphonia decode core and
`loudness`; all UI, playback, PWA, Media Session, and Three.js rendering.

---

## 2. Verification

### 2.1 Rust (native) — `cargo test --workspace`

All green (16 test binaries, 0 failures):

| Crate | Tests |
|---|---|
| `sensme-orig` | 3 lib + 3 integrity (hash pins, NIST self-check, public-surface gate) |
| `moodwave-psp-orig` | 12 (rate/channel gates, 969-chunk cap, streaming==whole, short-clip parity with `analyze_native`, exhaustive DB-bit→core mapping, fallback emits DB bit) |
| `moodwave-audio` | 13 lib + 2 formats (PCM rate/channel preservation, f32→i16 vectors, every-format decode, bytes==file) |
| `moodwave-wasm` | 4 (mask→core mapping, feature-vector v2 layout, `PSP_TO_CORE` permutation, measurement downmix) |
| `moodwave-ffi` | 2 (PSP round-trip, missing-file error) |
| `moodwave-core` | 26 (unchanged) |

The full chain (frozen engine + adapter + audio + bridge) also compiles to the
`wasm32-unknown-unknown` target.

### 2.2 Web end-to-end (Playwright, Chromium + Firefox)

All gates green against `pnpm preview`:

- `grid`, `normalizer`, `mediasession`, `mobile`, `marquee`, `mouse`, `metadata`
  — PSP UI/UX regression, unchanged.
- `fourc-firefox` — cross-browser.
- `migration` (new) — seeds a stale legacy-engine record + stale fingerprint,
  reloads, and asserts boot reprocessed it to `psp-orig-0.1.0-frozen` (scores
  replaced, fingerprint updated) and does **not** reprocess again on a matching
  fingerprint.

Live classification smoke (tone fixture): engine `psp-orig-0.1.0-frozen`,
feature-vector v2 (28 values), mask `0x0090` (DB bits midnight+sad) → core
channels **midnight + emotional**, no fallback, 64 chunks fed. The corrected
DB-bit→core mapping is confirmed end-to-end in the browser.

### 2.3 CLI

`moodwave psp-analyze fixtures/formats/tone.wav` →
`algorithm: psp-orig-0.1.0-frozen`, `mask=0x0090`, `channels: emotional, midnight`,
`kind2: [1]`, `kind3: [10]` — consistent with the browser. `scan` and `export`
(core storage) still work.

---

## 3. Fidelity gaps and disclosures (unchanged from the frozen baseline)

- **GAP-2 — seek offset.** The frozen crate has no seek; the 969-chunk window is
  taken from the track start. A PSP seek into a long track is not reproduced.
- **GAP-6 — mono unverified.** The mono input path is implemented but was not
  exercised against a native capture; mono results are flagged
  `mono_unverified` in the feature vector.
- **Decoder provenance.** Moodwave decodes with symphonia, not Sony's firmware
  codec. The engine is validated against native captures of decoded PCM; a
  different decoder can feed slightly different PCM at the edges.
- **Gate-block fallback is a product heuristic.** The real PSP leaves a
  gate-blocked track with no channel; Moodwave assigns one best-matching channel
  (DB-bit layout) and flags `fallback_applied`. Disclosed, not presented as native.

---

## 4. Contract / version pins

- Engine: `psp-orig-0.1.0-frozen` (recorded as `algorithm_version` and
  `weights_version` on every analysis).
- PCM conversion: `f32i16-1`.
- Loudness: v2.
- Feature-vector layout: v2 (28 values).
- IndexedDB: v2 (additive `meta` store).
- Engine fingerprint: `psp-orig-0.1.0-frozen|f32i16-1|loud2`.

No commits were made (per the mission). Phase 17 was not started.
