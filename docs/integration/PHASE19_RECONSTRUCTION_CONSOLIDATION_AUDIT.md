# Phase 19 — SensMe Reconstruction Consolidation Audit

**Date:** 2026-12-08
**Mode:** Audit and consolidation only. No production code, tests, configuration,
database schema, golden artifacts, or Git state were modified in either repository.
**Companion matrix:** `docs/integration/PHASE19_CONSOLIDATION_MATRIX.json`

---

## 1. Executive summary

Moodwave's classification path is now the frozen, reverse-engineered PSP SensMe
Channels engine (`sensme-orig`, release `sensme-orig-0.1.0-phase14-frozen`), vendored
byte-for-byte into `crates/sensme-orig/` and consumed through the thin adapter
`crates/moodwave-psp-orig`. The legacy classifier and the v1 DSP pipeline were removed
in Phase 16. This audit inspected both repositories directly and cross-referenced every
phase report through Phase 18C.

**Overall conformance assessment: HIGH, with one confirmed fidelity gap.**

- The frozen engine reproduces the PSP pipeline **bit-exactly** for the captured corpus
  (44 100 Hz stereo end-to-end; 32 000 / 48 000 resamplers; 22 050 stereo verbatim; the
  `query_gate` blocking branch; the sad→twilight rule; and — as of Phase 18A — the
  rock→active firing path). The five pinned production files are byte-identical across
  the frozen repo, the vendored copy, and the release manifest.
- The adapter correctly maps PSP **DB-column bits** to the 13 core/UI channels
  (`PSP_TO_CORE`), fixing the latent mask-layout bug (F-1), and drives the 969-chunk
  analysis window with bit-identical streaming/whole-track parity and bounded memory.
- Storage/lifecycle (IndexedDB v2, engine fingerprint, stale-library rebuild,
  clean-rebuild-only fingerprint recording, upgrade-blocking, degraded-decode metadata)
  is implemented and gated by Playwright scenarios.
- The PSP-faithful UI/UX (channel carousel, time-of-day channels, Three.js water +
  3D cards, playback, mobile/desktop input, Firefox validation) is preserved.

**The single most important remaining fidelity gap is GAP-2b**: Phase 18B *confirmed*
that the native analysis window begins ≈15.0 s into the track (raw decoder sample
661,248 = MPEG frame 574), but the app still analyzes the **first** 45 s from the track
start (no seek anywhere in the adapter/audio/WASM layers). For long tracks this is the
one place the app demonstrably diverges from the physical-PSP `MUSICDB.DAT` ground truth.

**Two Phase-18 findings change the disposition of previously-open items:**

- **GAP-2a (rock→active firing)** is now **CLOSED_WITH_EVIDENCE** (Phase 18A captured
  the firing path bit-exactly and it matches `MUSICDB.DAT`). The engine already
  implements it; no app change is required.
- **GAP-6 (mono)** is now **CLOSED_WITH_EVIDENCE** at the native level (Phase 18C
  **refutes** the Phase-12C claim that "the game ignores mono MP3s"). The native decoder
  normalizes mono to duplicated-channel stereo (`L == R`), which is mathematically
  identical to the engine's `s << 14` mono path. The app's mono handling is therefore
  behaviorally correct, but its `mono_unverified` flag and the surrounding documentation
  still carry the superseded premise and should be corrected.

No production implementation was changed by this audit.

---

## 2. Repository baseline and integrity checks

### 2.1 Moodwave (`/home/bruno/projects/sensme`)

| Item | Value |
|---|---|
| Branch | `main` |
| HEAD | `6e0869ac61cbe536c786e3ae0aabc3411f39969f` |
| `origin/main` | `6e0869ac61cbe536c786e3ae0aabc3411f39969f` (HEAD == origin/main, 0 ahead) |
| Working tree | Clean **except one untracked file**: `docs/integration/PHASE17B_REMAINING_FINDINGS_ASSESSMENT.md` (present on disk, never committed) |

Recent history (newest first) confirms the phase progression:

```
6e0869a perf: bound memory usage during audio analysis            (Phase 17E / M-5)
a12a0c3 fix: report degraded audio decoding explicitly            (Phase 17D / M-6)
ee57f44 test: expand PSP adapter parity across sample rates       (Phase 17C / M-4)
ee9ce1e ci: correct aarch64 determinism coverage labeling         (Phase 17C / M-2)
0a4a239 fix: address Phase 17 integration audit findings          (Phase 17A / C-1,H-1,M-3)
8cce13a feat(sensme): replace legacy classifier with frozen PSP engine (Phase 16)
```

> **Note:** the Phase 17B report is untracked. It exists on disk but is not in Git. This
> is a working-tree state fact, not a defect; it is preserved untouched by this audit.

### 2.2 Frozen reverse-engineering repo (`/home/bruno/projects/decomps/sensme_channels`)

- **Not a Git repository** (research workspace; no `.git`). No Git was initialized.
- Expected frozen release confirmed: `release/release_manifest.json` →
  `release_id: "sensme-orig-0.1.0-phase14-frozen"`, `status: "FROZEN"`.
- Historical artifacts **not modified**: the release deliverable hashes
  (`SENSME_RELEASE_SPEC.md`, `SENSME_RELEASE_COMPATIBILITY.md`, `SENSME_RUST_API_CONTRACT.md`,
  `SENSME_WASM_READINESS.md`, `release/production_inventory.json`,
  `release/reproducibility_results.json`, `release/wasm_readiness.json`) all re-hash to
  the values recorded in `release_manifest.json`. The Phase-18 research reports
  (`SENSME_GAP2A_*`, `SENSME_GAP2B_*`, `SENSME_GAP6_*`, and the cross-referenced
  `SENSME_NATIVE_GAP_CLOSURE_REPORT.md`) carry later mtimes because they were authored/
  updated during Phases 18A–18C; these are research documents, not pinned production
  files, and the release integrity file already records the closure-report hash drift as
  an *inherited, documented* condition.

### 2.3 Frozen-engine pin verification (the five pinned production files)

Recomputed SHA-256 on 2026-12-08. All five match the release manifest, the vendored
Moodwave copy, and the pins hard-coded in `crates/sensme-orig/tests/integrity.rs`:

| File | SHA-256 | RE repo | Vendored | Manifest |
|---|---|:---:|:---:|:---:|
| `src/lib.rs` | `2145292f9f49e2ac…599a` | ✅ | ✅ | ✅ |
| `src/tables.rs` | `f6a23351f895df4e…49d6` | ✅ | ✅ | ✅ |
| `src/tables_resample.rs` | `fc65f4c26a659c7a…326d` | ✅ | ✅ | ✅ |
| `Cargo.toml` | `d22993b07220c07b…80c4` | ✅ | ✅ | ✅ |
| `Cargo.lock` | `ecbb549a9d439605…4f5a` | ✅ | ✅ | ✅ |

`integrity.rs` enforces these at test time with a pure-`std` SHA-256 (self-validated
against NIST vectors) plus a public-surface gate, so the frozen `Cargo.toml` stays
byte-identical (no external hash dependency).

---

## 3. Authoritative evidence inventory

### 3.1 Frozen repo — reverse-engineering / phase reports

| Document | Role |
|---|---|
| `SENSME_RECONSTRUCTION_MASTER_SPEC.md` | Consolidated pipeline spec (Phases 1–11); category model; `CATEGORY_TO_BIT`; validation status table |
| `SENSME_RUST_API_CONTRACT.md` | Frozen public API + PCM contract (i16, interleaved, original rate/channels, 1024-word chunks, no error type) |
| `SENSME_RELEASE_SPEC.md` / `SENSME_RELEASE_COMPATIBILITY.md` | Phase-14 release baseline; validated vs. unexercised paths; decoder provenance boundary |
| `SENSME_GAP_CLOSURE_PLAN.md` | Phase-12B plan defining GAP-1…GAP-7 |
| `SENSME_NATIVE_GAP_CLOSURE_REPORT.md` | Phase-12C consolidated results (now carries 18A + 18C supersession cross-refs) |
| `SENSME_QUERY_GATE_FIX_REPORT.md`, `SENSME_POLYPHASE_RESAMPLER_REPORT.md`, `SENSME_FULL_REGRESSION_REPORT.md` | Supporting DSP/gate/resampler evidence |
| **`SENSME_GAP2A_FIRING_CAPTURE_REPORT.md`** | **Phase 18A** — GAP-2a rock→active firing |
| **`SENSME_GAP2B_WINDOW_OFFSET_REPORT.md`** | **Phase 18B** — GAP-2b analysis-window offset |
| **`SENSME_GAP6_MONO_AUDIO_REPORT.md`** | **Phase 18C** — GAP-6 native mono |
| `phase18a/`, `phase18b/`, `phase18c/` | Raw capture/result artifacts for the above |

### 3.2 Moodwave repo — integration reports

| Document | Role |
|---|---|
| `PHASE16_IMPLEMENTATION_REPORT.md` / `_DECISIONS.md` | Engine swap; Gates A–F; decisions D-1…D-15 |
| `PHASE17_POST_INTEGRATION_AUDIT.md` | Findings C-1, H-1, M-2…M-6, L-1…L-6 |
| `PHASE17A_REMEDIATION_REPORT.md` | C-1, H-1, M-3 remediated |
| `PHASE17B_REMAINING_FINDINGS_ASSESSMENT.md` | Re-assessment; **splits GAP-2 → GAP-2a / GAP-2b** (untracked file) |
| `PHASE17C_WP1_M2_REPORT.md` | M-2 (CI label) |
| `PHASE17C_WP2_M4_REPORT.md` | M-4 (multi-rate parity tests) |
| `PHASE17D_WP3_M6_REPORT.md` | M-6 (degraded decode) |
| `PHASE17E_WP4_M5_REPORT.md` | M-5 (bounded memory) |
| `SENSME_*_ARCHITECTURE.md`, `SENSME_INTEGRATION_DISCOVERY.md`, `SENSME_CLASSIFICATION_PIPELINE.md` | Phase-15 design docs (pre-18C framing) |

### 3.3 Explicit correction to the Phase-12C mono claim

The Phase-12C report (`SENSME_NATIVE_GAP_CLOSURE_REPORT.md` §3.3) stated:

> "A valid MPEG-2 Layer III 22050 Hz mono MP3 … was **not analyzed by the game** … the
> game appears to ignore mono files."

**This claim is refuted by Phase 18C** (`SENSME_GAP6_MONO_AUDIO_REPORT.md`):

> "**That claim is incorrect.** … `cap1_run2` contains nine analyses, two of them at
> 22 050 Hz (a4, a5) … The chunk-0 PCM fingerprint `74ea14b8…` identifies the **mono**
> file in cap1_run2 a4, cap1_run3 a1, cap2_run2b a11, gap6_run1 a4 and gap6_run2 a4 —
> five boots, byte-identical PCM, 969 chunks each, `record_open` fired, mask computed.
> The 12C assessment conflated 'classified into no channel (mask `0x0`)' with 'not
> analyzed'."

Phase 18C verdict: **`NATIVE_MONO_SUPPORTED`** — mono MP3s are discovered, registered,
fully analyzed (969 chunks), and classified at all four supported rates, with results
bit-identical to same-content stereo controls. The native decoder normalizes mono to
**duplicated-channel stereo** (`L == R`, session `channels = 2`); the `record_add`
`s << 14` mono branch is unreachable from MP3 input but mathematically equivalent
(`(L+R)<<13 = (2s)<<13 = s<<14`). The historical 12C text is left unchanged in the frozen
repo; an additive cross-reference note was added. This audit adopts the 18C finding as
current fact and flags the app-side docs/flag as stale (see §8, §9).

---

## 4. Behavior-to-implementation matrix

Status categories: **VERIFIED**, **IMPLEMENTED_UNVERIFIED**, **PARTIALLY_IMPLEMENTED**,
**NOT_IMPLEMENTED**, **NOT_APPLICABLE**, **BLOCKED**. The full machine-readable matrix
(46 rows) is in `PHASE19_CONSOLIDATION_MATRIX.json`. Summary by area:

### A. Audio decoding and PCM contract

| # | Behavior | Status | Key reference |
|---|---|---|---|
| A1 | Rates {22050,32000,44100,48000}; others rejected | VERIFIED | `psp-orig/src/lib.rs:229`; `rate_gate_rejects_unsupported` |
| A2 | Mono handling + native duplicated-stereo | IMPLEMENTED_UNVERIFIED | `audio.rs:245` (channels preserved); `psp-orig:242` (`mono_unverified`); 18C |
| A3 | Interleaved i16 at original rate/channels | VERIFIED | `load_pcm_bytes_stereo_is_interleaved` |
| A4 | f32→i16 conversion + rounding (pin `f32i16-1`) | VERIFIED | `audio.rs:324`; `f32_to_i16_pinned_vectors` |
| A5 | ±1 LSB vs PSP hardware decoder | BLOCKED | provenance boundary (RELEASE_COMPATIBILITY §5) |
| A6 | Decoder error reporting + degraded audio | VERIFIED | `audio.rs:64,282`; `decode_degraded.rs` (8) |
| A7 | Fatal decoding conditions | VERIFIED | `audio.rs:192-200,300-306` |
| A8 | Truncation (tail drop, not degraded) | VERIFIED | `truncated_tail_is_not_degraded` |
| A9 | Original sample-rate preservation | VERIFIED | `load_pcm_bytes_preserves_rate_and_channels` |
| A10 | Streaming vs whole-track parity | VERIFIED | `streaming_parity.rs` (5); `streaming_equals_whole_track` |
| A11 | Bounded-memory analysis | VERIFIED | `psp-orig:84` prefix bounds; `memory-bound.mjs` |
| A12 | Cancellation | PARTIALLY_IMPLEMENTED | import/rebuild-level only; no worker per-track cancel |

### B. Analysis window and streaming

| # | Behavior | Status | Key reference |
|---|---|---|---|
| B1 | 969 analysis chunks | VERIFIED | `psp-orig:27` `MAX_CHUNKS=969` |
| B2 | 2048 frames/chunk; 45 s prefix | VERIFIED | `window_ms`; `prefix_bound_is_tight` |
| **B3** | **GAP-2b native ~15 s / 574th-frame offset** | **NOT_IMPLEMENTED** | no seek in adapter/audio/wasm; 18B |
| B4 | Trust one-frame edge case | NOT_APPLICABLE | research edge case (18B) |
| B5 | Streaming boundaries + trailing-frame drop | VERIFIED | `parity_short_*_all_rates` |
| B6 | Loudness accumulation + versioning (v2) | VERIFIED | `loudness.rs`; accumulator parity tests |
| B7 | Mono/stereo parity | IMPLEMENTED_UNVERIFIED | differential-only tests; 18C native equivalence |

### C. Frozen classifier and channel behavior

| # | Behavior | Status | Key reference |
|---|---|---|---|
| C1 | Frozen source integrity | VERIFIED | `integrity.rs` pins |
| C2 | Feature-vector v2 (28 values) | VERIFIED | `wasm/src/lib.rs:121`; `psp_feature_vector_layout_v2` |
| C3 | Classifier invocation | VERIFIED | `psp-orig:319`; frozen engine suite |
| C4 | Channel-mask mapping (DB column bits) | VERIFIED | `psp-orig:202`; `channel_scores_reads_db_column_bits` |
| C5 | DB-bit → core-channel (`PSP_TO_CORE`) | VERIFIED | `psp-orig:46`; `every_single_db_bit_maps_to_its_core_channel` |
| C6 | DB-bit gate-block fallback | VERIFIED (product heuristic) | `psp-orig:182`; `fallback_emits_db_bit_not_category_bit` |
| **C7** | **Rock→active firing (GAP-2a)** | **VERIFIED** | engine `emit_categories` `lib.rs:1072`; 18A |
| C8 | Guard + confidence threshold (~0.978) | VERIFIED | engine guard; 18A exact constant `0x7d2f1aa0` |
| C9 | Channel assignment / output semantics | VERIFIED | `channel_scores_empty_mask_is_all_zero` |
| C10 | Original runtime vs frozen engine difference | BLOCKED | decoder provenance |

### D. Storage and application lifecycle

| # | Behavior | Status | Key reference |
|---|---|---|---|
| D1 | IndexedDB v2 + additive `meta` migration | VERIFIED | `library.ts:15,31-45`; `migration.mjs` |
| D2 | Engine fingerprint persistence | VERIFIED | `types.ts:21`; `library.ts:128-143` |
| D3 | Stale-library rebuild on mismatch | VERIFIED | `App.tsx:168-194`; `migration.mjs` |
| D4 | Fingerprint only after clean rebuild | VERIFIED | `App.tsx:181-190,381-388`; `migration-h1.mjs` |
| D5 | DB upgrade blocking | VERIFIED | `library.ts:59-66`; `db-blocked.mjs` |
| D6 | Degraded decode metadata persistence | VERIFIED | `importer.ts:134`; `types.ts:52`; `decode-degraded.mjs` |
| D7 | Reprocessing / incremental analysis | VERIFIED | `scan.rs:90-94`; `rebuildLibrary` |
| D8 | Worker lifecycle + protocol | IMPLEMENTED_UNVERIFIED | `worker.ts:6-35`; no isolated test |
| D9 | CLI / FFI / WASM entry points | PARTIALLY_IMPLEMENTED | CLI untested; FFI/WASM verified |

### E. UI/UX and platform

| # | Behavior | Status | Key reference |
|---|---|---|---|
| E1 | PSP UI/UX (channels, grid, TOD) | VERIFIED | `channels.ts:17-49`; `grid.mjs` |
| E2 | Three.js presentation | IMPLEMENTED_UNVERIFIED | `scene3d.ts`/`cards3d.ts`; Playwright snapshots only |
| E3 | Playback + browsing | VERIFIED | `player.ts`; `fourc-firefox.mjs` |
| E4 | Progress + error reporting | VERIFIED | `App.tsx:810-834` |
| E5 | Mobile + desktop behavior | VERIFIED | `touch.ts`/`mouse.ts`/`controls.ts`; `mobile.mjs` |
| E6 | Browser-specific validation (Firefox) | VERIFIED | `fourc-firefox.mjs` |
| E7 | Channel ID mapping (PSP DB bits → UI) | VERIFIED | `PSP_TO_CORE` → `Channel::ALL` |
| E8 | Tone axes always zero | NOT_APPLICABLE | v1 classifier removed (Phase 16) |

---

## 5. Source and test references (highlights)

**Frozen engine (vendored, immutable):** `crates/sensme-orig/src/lib.rs` —
`emit_categories` @1072 (rock→active guard+firing), `emit_categories2` @1114
(sad→twilight), `native_downmix` @1456 (stereo `(L+R)<<13`, mono `s<<14` @1462),
`CATEGORY_TO_BIT` @1145, `NCHUNK=1024` @37, `NativeChain::next_chunk` @1654.
Integrity: `crates/sensme-orig/tests/integrity.rs` (pins + NIST self-test +
public-surface gate).

**Adapter:** `crates/moodwave-psp-orig/src/lib.rs` — `MAX_CHUNKS=969` @27,
`PSP_TO_CORE` @46, `analysis_prefix_frames` @84, `UnsupportedRate` @229,
`fallback_mask_db` @182, `channel_scores` @202, `PspStream`/`analyze_pcm` @227/319,
`mono_unverified = channels==1` @242. 19 tests (rate/channel gates, 969-cap,
streaming==whole, exhaustive DB-bit mapping, all-rate mono/stereo parity, prefix
tightness/bit-identity, state isolation).

**Audio:** `crates/moodwave-audio/src/audio.rs` — `load_pcm_streaming` @139,
`decode_core` @168 (channels preserved @245, prefix cap @260, `DecodeError(_)→skipped`
@282, fatal taxonomy @192-200/300-306), `f32_to_i16` @324; `loudness.rs`
(`LoudnessAccumulator`, `mono_frame` @104, `LOUDNESS_VERSION=2`). 32 tests
(`decode_degraded.rs` 8, `streaming_parity.rs` 5, `formats.rs` 2, lib 17).

**WASM:** `crates/moodwave-wasm/src/lib.rs` — `psp_analyze_and_classify` @64
(`load_pcm_streaming`→`analyze_pcm`), `psp_feature_vector` @121, `contract_meta` @170.
4 tests. **Core:** `models.rs` (`Channel::ALL` @95, `algorithm_version`/`weights_version`),
`storage.rs` (SQLite `SCHEMA_VERSION=1`), `scan.rs` (incremental). 21 tests.
**FFI:** `analyze_and_classify` (whole-file `load_pcm`); 2 tests. **CLI:** `psp-analyze`
(no tests).

**Web:** `library.ts` (`DB_VERSION=2` @15, `onblocked` @59, fingerprint @128-143),
`importer.ts` (`rebuildLibrary` @177, `RebuildResult` @166, `decodeReport` @134),
`types.ts` (`engineFingerprint` @21, `isDegradedAnalysis` @80), `App.tsx` (boot
fingerprint @168-194, clean-rebuild guard @181-190), `worker.ts`/`engine.ts` (protocol),
`channels.ts` (grid/TOD), `scene3d.ts`/`cards3d.ts`/`Scene.tsx` (Three.js + fallback),
`player.ts`, `touch.ts`/`mouse.ts`/`controls.ts`. Playwright gates: `grid`, `normalizer`,
`mediasession`, `mobile`, `marquee`, `mouse`, `metadata`, `fourc-firefox`, `migration`,
`migration-h1`, `db-blocked`, `decode-degraded`, `memory-bound` (13).

---

## 6. Original PSP conformance assessment

**Bit-exact (given captured PCM), engine-validated:**
44 100 Hz stereo full end-to-end; 32 000 / 48 000 polyphase resamplers; 22 050 stereo
verbatim; `query_gate` blocking branch (156/156); sad→twilight rule; rock→active guard
**and firing** (18A); category-ID→bit mapping.

**Adapter conformance:** DB-column-bit mask read + `PSP_TO_CORE` mapping is correct and
exhaustively tested; 969-chunk window, tail-drop, streaming/whole parity, and bounded
prefix are bit-identical to the engine's own behavior.

**Confirmed divergence from native (fidelity gap):**
- **GAP-2b** — native analyzes ≈15 s in (frame 574); app analyzes from 0 s. This is the
  one place the app's *windowed* classification can differ from the physical-PSP
  `MUSICDB.DAT` outcome on long tracks.

**Provenance boundary (not a code defect):**
- All captures are PPSSPP HLE; Sony hardware decoder equivalence is not established.
  The engine is bit-exact *given* PCM; host-decoded PCM ≠ PSP-hardware PCM in general.

---

## 7. Product-level differences and improvements (not conformance defects)

These are deliberate Moodwave choices, distinct from PSP fidelity requirements:

1. **Gate-block fallback** (D-9): when the faithful engine mask is 0, the app supplies a
   channel via argmin over real-category slots (corrected DB-bit layout). The real PSP
   leaves a gate-blocked track with **no** channel. Disclosed via `fallback_applied`.
   → **ACCEPTED_PRODUCT_DIFFERENCE.**
2. **Tone axes zero-filled** (Phase 16): the v1 tone-axis classifier was removed; the
   12-axis contract shape is retained but UI-inert. Not a PSP concept.
3. **Full-track loudness / Dynamic Normalizer** (ADR-018): a playback feature measured on
   a measurement-only mono downmix, never fed to the engine. `LOUDNESS_VERSION=2`.
4. **Bounded-memory streaming decode** (M-5): a product improvement beyond the PSP; the
   frozen engine is untouched, bounding is adapter-side prefix slicing.
5. **Degraded-decode disclosure** (M-6): a product robustness feature; the PSP had no
   equivalent reporting.
6. **Whole-file decode for CLI/FFI vs streaming for WASM**: platform-appropriate; the
   analysis result is bit-identical across paths.

---

## 8. Remaining findings and dispositions

Historical identifiers are preserved even where disposition changed.

| ID | Title | Disposition | Basis | App work required |
|---|---|---|---|---|
| **GAP-2a** | rock→active firing | **CLOSED_WITH_EVIDENCE** | 18A: firing captured bit-exact (margins 0.987/0.981/0.997 > 0.977) + `MUSICDB.DAT` match; engine implements it | None |
| **GAP-2b** | native analysis-window offset | **OPEN** | 18B *confirmed* ≈15 s / frame 574; app analyzes from track start | **Yes — fidelity fix** |
| **GAP-6** | native mono MP3 support | **CLOSED_WITH_EVIDENCE** (native) | 18C refutes 12C; native mono == duplicated stereo == engine `s<<14` | Docs/flag only; optional differential test |
| M-2 | aarch64 determinism labeling | CLOSED_WITH_EVIDENCE | 17C WP-1 label rename; commands unchanged | None |
| M-4 | multi-sample-rate parity | CLOSED_WITH_EVIDENCE | 17C WP-2: 5 differential parity tests, all 4 rates + 969 straddle | None |
| M-5 | bounded-memory streaming | CLOSED_WITH_EVIDENCE | 17E WP-4: 37.5 MB ≤ 100 MB gate; bit-identical | None |
| M-6 | degraded decode handling | CLOSED_WITH_EVIDENCE (mechanism) | 17D WP-3: flag-only + 8 Rust + 6 Playwright tests | Threshold policy = open **product decision** |
| L-1 | FeatureVector docstring + i64→f32 precision | DEFERRED | 17B: docs-only; precision fix forces v3 + re-migration | Documentation only |
| L-2 | orphan `fixtures/golden_v1.json` + stale README | OPEN | 17B: deferred cleanup pass | Documentation/cleanup |
| L-3 | dead non-native analyzer path in pinned crate | NOT_REPRODUCIBLE | 17B: unremovable without breaking pins | None (standing doc) |
| L-4 | no per-track retry | DEFERRED | 17B: softened by H-1 (library-granularity retry) | None |
| L-5 | concurrent multi-tab rebuilds | DEFERRED | 17B: deterministic/idempotent; lock adds failure modes | None |
| L-6 | `putRecord` two transactions | DEFERRED | 17B: fold into next `library.ts` change | Fold-in |
| PPSSPP-HLE | decoder provenance | NOT_REPRODUCIBLE | standing boundary | None (not fixable in app) |
| FALLBACK-DISCLOSURE | gate-block fallback disclosure | ACCEPTED_PRODUCT_DIFFERENCE | standing; native leaves empty | Optional UI surfacing |

**Investigation-closure vs production-closure distinction:** GAP-2a and GAP-6 are
*investigation-closed* by 18A/18C. GAP-2a needs no production change (engine already
implements firing). GAP-6 needs only documentation/flag correction (the app's mono path is
already behaviorally correct). GAP-2b is *investigation-closed* (18B) but **production-
open** — the confirmed native offset is not implemented.

---

## 9. Remaining integration work

### 9.1 Required fidelity fixes

**WI-1 — GAP-2b analysis-window offset (highest priority).**
- *Observable defect:* app analyzes the first 45 s; native analyzes ≈15–60 s. Long-track
  classifications can differ from `MUSICDB.DAT`.
- *Evidence:* 18B (frame 574 / 661,248 samples; NCC 1.0; within-1LSB 1.000); 18C (offset
  is channel- and rate-independent).
- *Repo/files:* Moodwave only — `crates/moodwave-audio/src/audio.rs` (decode/retention)
  and/or `crates/moodwave-psp-orig/src/lib.rs` (window selection). **Frozen engine
  unchanged** (it analyzes whatever PCM it is given).
- *Layer:* audio/adapter (slice PCM before the adapter; the engine has no seek).
- *Regression tests:* window-start parity vs a reference; long-track differential;
  mono/stereo offset independence; `window_ms`/`analysisWindow.startMs` recording.
- *Risks:* changes the analyzed window → changes feature vectors/masks → **requires an
  engine/window version bump and forced re-migration** (fingerprint change). Mapping
  "MPEG frame 574" to a symphonia-decoded sample position is non-trivial (symphonia is
  not the PSP MPEG demuxer); a ±1-frame tolerance is warranted (Trust case).
- *Dependencies:* a product decision on the exact offset policy (15.0 s floored to frame
  boundary; how to locate the frame boundary from host-decoded PCM).
- *Independence:* independent of other items, but its version bump interacts with storage.

### 9.2 Product-level improvements

**WI-2 — M-6 degraded-decode threshold policy.** Decide flag-only (current) vs
abort-past-ratio vs hybrid. Product decision; mechanism already implemented. Files:
`audio.rs` (policy), `importer.ts`/`App.tsx` (surfacing). Independent.

**WI-3 — Per-track worker cancellation.** D-7 design specified a per-track generation
token + `{type:'cancel'}` worker message; the shipped worker protocol has none (cancel is
import/rebuild-loop granularity). Optional robustness improvement. Files: `worker.ts`,
`engine.ts`, `importer.ts`. Independent.

**WI-4 — GAP-6 mono flag/semantics + optional differential test.** Update the
`mono_unverified` flag semantics now that native mono is proven supported and the app path
is equivalent; optionally wire an app differential test replaying a Phase-18C mono capture
(frozen-repo fixture) to close the app-level verification gap. Files: `psp-orig/src/lib.rs`
(flag), `moodwave-wasm` (feature vector), tests. Low risk. Independent.

### 9.3 Documentation-only corrections

**WI-5 — Correct stale pre-18C framing in app docs.** `VENDORED.md`,
`SENSME_AUDIO_DECODING_ARCHITECTURE.md`, `SENSME_CLASSIFICATION_PIPELINE.md`,
`SENSME_INTEGRATION_DISCOVERY.md`, and `SENSME_PERSISTENCE_ARCHITECTURE.md` still describe
GAP-6 mono as "NOT_EXERCISED / game ignores mono" and GAP-2b as "premise unsupported /
window start unknown." These are superseded by 18A/18B/18C and should be updated to
reference the frozen-repo findings (without rewriting the frozen repo itself).

**WI-6 — L-2 cleanup.** Remove orphan `fixtures/golden_v1.json` and the stale
`fixtures/README.md` section (documents deleted `tests/golden.rs`).

**WI-7 — L-1 docstring.** Correct the `FeatureVector` docstring in `models.rs:37`
(v2 raw layout, not "0.0–1.0 normalized").

### 9.4 Research limitations (not fixable in application code)

- **Decoder provenance:** PPSSPP HLE vs Sony hardware decoder equivalence unestablished.
- **Trust one-frame edge case:** mechanism unresolved; only a ±1-frame tolerance is
  actionable.
- **Exact native seek API:** only the resulting sample position is known, not the
  `sceMp3Lib` vs byte-offset seek call.

### 9.5 Accepted differences from the original PSP

- Gate-block fallback (app supplies a channel; PSP leaves empty).
- Tone axes zero-filled (v1 classifier removed).
- Full-track loudness / normalizer (playback feature).
- Bounded-memory streaming and degraded-decode disclosure (product robustness).

---

## 10. Risk and dependency analysis

| Item | Risk to existing behavior | Dependencies | Independent? |
|---|---|---|---|
| WI-1 (GAP-2b) | **High** — changes analyzed window → masks → forced re-migration (fingerprint/version bump); MPEG-frame→sample mapping is subtle | Product decision on offset policy; storage version bump | Yes (but interacts with storage) |
| WI-2 (M-6 threshold) | Low–Med — could reject previously-accepted files | None | Yes |
| WI-3 (worker cancel) | Low — additive protocol message | None | Yes |
| WI-4 (GAP-6 flag) | Low — flag semantics only; optional test | None | Yes |
| WI-5/6/7 (docs) | None | None | Yes |

**Frozen-engine constraint (applies to all items):** none of the work items may edit the
five pinned files. Any change that would is automatically out of scope and requires a new
reverse-engineering phase in the frozen repo followed by a re-vendor. WI-1 in particular
must be implemented entirely in the adapter/audio layer via PCM slicing, not by adding a
seek to the engine.

**Versioning coupling:** WI-1 changes analysis semantics and therefore must bump the
engine/window version and force re-analysis (fingerprint `psp-orig-0.1.0-frozen|…`). This
is the main cross-cutting dependency and the reason WI-1 should be scoped and reviewed
carefully before any other behavior change lands.

---

## 11. Recommended execution roadmap (not started)

Each phase is narrow, independently authorized, and sequenced by fidelity value and risk.

**Phase 20 — GAP-2b analysis-window offset (WI-1).** *Do first.*
- Objective: reproduce the native ≈15 s (frame-574) analysis window in the app.
- Depends on: an operator decision on the offset policy (15.0 s floored to MPEG frame
  boundary; ±1-frame tolerance; how to locate the boundary from host-decoded PCM).
- Scope: `moodwave-audio` decode/retention + `moodwave-psp-orig` window selection; record
  `analysisWindow.startMs`; version bump + re-migration. **Frozen engine unchanged.**
- Acceptance: long-track classification moves toward `MUSICDB.DAT`; window-start parity
  tests; mono/stereo offset independence; streaming==whole preserved; bounded memory
  preserved; all existing gates green.
- Why first: it is the only confirmed native behavior the app demonstrably diverges from,
  and it drives a version bump that should be planned deliberately.

**Phase 21 — GAP-6 mono semantics + optional differential test (WI-4) and doc corrections
(WI-5).**
- Objective: align the `mono_unverified` flag and app docs with 18C; optionally replay a
  Phase-18C mono capture as an app differential test.
- Acceptance: flag reflects "native mono supported; app path equivalent"; docs cite 18C;
  optional differential test green.
- Why second: low risk, closes the last GAP-6 loose end, and refreshes docs that currently
  mislead.

**Phase 22 — M-6 threshold policy (WI-2).**
- Objective: implement the chosen degraded-decode policy (flag-only vs abort-past-ratio).
- Acceptance: policy + tests + surfacing consistent; H-1 retry semantics preserved.
- Why third: product decision, isolated, no version-bump interaction.

**Phase 23 — Deferred cleanups + worker cancellation (WI-3, WI-6, WI-7, L-6).**
- Objective: bundle low-risk hygiene and the per-track cancel feature.
- Acceptance: orphan fixtures removed, docstrings corrected, single-transaction
  `putRecord`, worker cancel message + test.
- Why last: opportunistic; L-6 explicitly "fold into the next `library.ts` change."

No phase above has been started. The user must explicitly authorize the next step.

---

## 12. Files created or modified by this audit

**Created (deliverables only):**
- `docs/integration/PHASE19_RECONSTRUCTION_CONSOLIDATION_AUDIT.md` (this report)
- `docs/integration/PHASE19_CONSOLIDATION_MATRIX.json` (companion matrix)

**Modified:** none.
**Deleted:** none.
**Production code / tests / config / DB schema / golden artifacts:** unchanged.
**Git state (both repos):** unchanged (no commits, no pushes, no init in the frozen repo).
**Frozen pinned files:** re-verified byte-identical; not touched.

---

## 13. Limitations and unresolved questions

1. **GAP-2b offset mapping is under-specified for host decoding.** 18B pins the offset in
   the *raw MPEG decoder frame* domain (frame 574). The app decodes via symphonia, not the
   PSP MPEG demuxer, so translating "frame 574" to a symphonia sample index needs a
   defined method (Xing/Info frame count, or a fixed 15.0 s sample offset with ±1-frame
   tolerance). This must be decided before Phase 20.
2. **No app-level differential test replays a native mono capture.** GAP-6 native
   equivalence is proven in the frozen repo (18C); the app's mono path is equivalent by
   construction but not exercised against a native mono capture in the app test suite.
3. **Three.js shader math and the worker protocol are validated only indirectly**
   (Playwright snapshots / end-to-end gates), not by unit tests.
4. **CLI (`moodwave-cli`) has no tests.** `psp-analyze`/`scan`/`export` are unverified.
5. **Native SQLite schema is pinned to v1** (`SCHEMA_VERSION=1`); the fingerprint/migration
   story is web-only. Phase 5 native shells will need the equivalent migration.
6. **Decoder provenance remains an open research boundary** (PPSSPP HLE vs Sony hardware);
   end-to-end equivalence to a physical PSP for arbitrary host-decoded MP3s is not claimed.
7. **The Phase-12C internal "70 vs 71 complete analyses" and the 12B plan's `frac`
   constant annotation (`>>31` ≈0.489 vs 18A's `>>32`·2 ≈0.978075)** are minor internal
   inconsistencies in the frozen-repo reports; 18A's exact constant is authoritative. They
   do not affect the app.

---

*End of Phase 19 audit. No follow-up phase has been started.*
