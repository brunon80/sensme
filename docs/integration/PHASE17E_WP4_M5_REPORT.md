# Phase 17E — WP-4: M-5 Bounded-Memory Audio Streaming

Report date: 2026-12-03
Baseline: `a12a0c3` (post-WP-3). Change under report: this commit
(`perf: bound memory usage during audio analysis`).

## 1. Original M-5 finding

(Phase 17B assessment, §4.3.) The decode/analysis pipeline retained memory
proportional to full track length: whole-track f32 + i16 PCM coexisting after
conversion, a whole-track f32 measurement-mono copy for loudness, and — inside
the frozen input chain — whole-track Q14 downmix and resampled streams, even
though the engine consumes at most 969 chunks (~45 s). Estimated ~240 MB wasm
heap for a 5-min 44.1 kHz stereo track; unbounded in length; consistent with
the audit's tab-OOM reliability finding (mobile/PWA worst case).

## 2. Memory profile before the change (measured, not estimated)

The pre-M-5 pipeline (built from baseline `a12a0c3` in a throwaway worktree)
vs the new pipeline, one run per process, peak RSS via `VmHWM`
(`crates/moodwave-audio/examples/membench.rs`):

| Track (WAV input) | Input | Old (HEAD) | New (streaming) | Reduction |
|---|---|---|---|---|
| 1 min 44.1 kHz stereo | 10.1 MB | 49.5 MB | 33.0 MB | −33% |
| 10 min 48 kHz stereo | 109.9 MB | 494.0 MB | 231.8 MB | −53% |
| 30 min 44.1 kHz stereo | 302.8 MB | 1366.9 MB | 617.2 MB | −55% |
| 10 min 22.05 kHz mono | 25.2 MB | 155.3 MB | 56.5 MB | −64% |

The native RSS still scales with the **input bytes** because the bench input
is uncompressed PCM WAV; the *audio working buffers* are bounded (§3, §9).
Production inputs are lossy-compressed, so the production picture is the wasm
gate in §9.2: **618.7 MB → 37.5 MB** peak wasm heap on a 10-min 48 kHz stereo
MP3 (16.5×).

## 3. Implemented architecture

One shared decode loop — no second decoder. `decode_core(streaming: bool)`
in `crates/moodwave-audio/src/audio.rs`:

* Per packet: decode → pinned f32→i16 (`f32_to_i16`, D-12, unchanged) →
  the f32 buffer is dropped immediately (no whole-track f32 retention).
* Loudness: `loudness::LoudnessAccumulator` folds each mono frame as it is
  produced (§5); O(1) memory.
* Retention: the i16 PCM is kept only up to the rate's analysis-window
  prefix (§4); the buffer never grows past the cap (extend-to-cap, not
  truncate-after).
* Entry points: `load_pcm_streaming` (new, used by wasm) returns
  `{ pcm (prefix), report, loudness (full track) }`. The pre-existing
  `load_pcm*` / `load_pcm*_with_report` wrappers keep full-track retention
  unchanged — CLI and FFI behavior and the test oracle are untouched.
* Unsupported rates keep full retention so the adapter's rejection path
  (and its error kind) is unchanged.
* wasm `psp_analyze_and_classify` now calls `load_pcm_streaming` and feeds
  `analyze_pcm` the bounded prefix; loudness/gain come from the accumulator.

The frozen crate is untouched; bounding happens entirely in the adapter
input (prefix slicing) and the decode loop, as the 17B assessment proposed.

## 4. Analysis-window prefix bound (from the frozen contract)

`moodwave_psp_orig::analysis_prefix_frames(rate)` derives the minimum input
frames that provably produce the full 969-chunk window, from the vendored
constants themselves:

| Rate | Prefix frames | ≈ seconds | Basis |
|---|---|---|---|
| 22 050 | 992 256 | 45.0 | verbatim: 969 × 1024 Q14 words |
| 32 000 | 1 439 934 | 45.0 | 969 × `RS_IN_FRAMES[1]` (chunk-synchronous polyphase) |
| 44 100 | 1 984 512 | 45.0 | FIR word `g` reads `dm[2g−37+j]`; last non-zero tap |
| 48 000 | 2 159 901 | 45.0 | 969 × `RS_IN_FRAMES[3]` |

Correction to the 17B estimate: §4.3 listed 1 984 513 frames for 44 100
(naive `2×words + 1` FIR lookahead). The frozen `FIR_44100` table's final
tap is 0, so the effective forward reach is one sample shorter; the bound is
**1 984 512**. The adapter test `prefix_bound_is_tight` asserts minimality
(one frame less changes the outcome at every rate), and
`prefix_slice_is_bit_identical_at_every_rate` asserts sufficiency
(prefix-sliced outcome == full-track outcome, bit-for-bit, 4 rates ×
mono/stereo, tracks past the 969-chunk cap).

## 5. Bit-identical loudness (no LOUDNESS_VERSION change)

`loudness::measure` was refactored onto `LoudnessAccumulator` — same f32
peak compare, same f64 `sum_sq` accumulation in sample order, same
finalization — so the streaming path and the whole-track oracle share one
code path by construction. `loudness::mono_frame` reproduces the Phase 16
wasm `measurement_mono` formula per frame (mono divisor `1 · 32768.0` is
exact); the decode loop carries sub-frame remainders across packet
boundaries so frame boundaries match the whole-track `chunks(ch)` semantics
exactly, including the short trailing frame on malformed streams.

`LOUDNESS_VERSION` stays **2**. No fingerprint change. No re-migration.

Parity tests (`to_bits`, never tolerance): every chunking of the same order
(1…44 101 samples), empty/single input, a 10-minute stream vs the whole-slice
oracle, and `mono_frame` vs the literal Phase 16 formula.

## 6. WP-3 (M-6) accounting preserved

The single counting site (`Err(Error::DecodeError(_)) => skipped_packets += 1`)
is unchanged inside the shared loop; `decoded_packets` counting unchanged.
Regression: all 8 `decode_degraded.rs` tests green; new streaming-path
regression asserts `skipped_packets == 2` on the two-frame corruption
fixture; the decode-degraded Playwright gate (12 checks incl. worker →
importer → IndexedDB propagation) green.

## 7. Cancellation, worker protocol, persistence — unchanged

* Worker protocol: `psp_analyze_and_classify(label, bytes)` signature and
  `AnalysisResult` shape untouched; `decodeReport` propagates as before.
* Cancellation granularity: per-file, as before (mid-file cancellation was
  never in the protocol). The analysis phase is now bounded by the prefix;
  the decode pass still walks the whole file because bit-identical full-track
  loudness requires every packet — documented, not a regression (decode is
  streaming, not accumulating).
* Persistence: no IndexedDB schema change, no `LibraryRecord` change, no
  migration. Engine fingerprint `psp-orig-0.1.0-frozen|f32i16-1|loud2`
  unchanged.

## 8. Tests and results

Rust (all green):

* `moodwave-audio` unit: 17 (4 new loudness-parity tests).
* `moodwave-audio/tests/streaming_parity.rs` (new, 5 tests): full old-vs-new
  differential at 4 rates × short/long × mono/stereo — retained PCM ==
  full-track prefix (exact sample equality), loudness bit-identical to the
  literal Phase 16 oracle, `PspOutcome` field-for-field equal (mask, pairs,
  runs, chunks, fed_chunks, window_ms, …), reports equal; MP3 fixture
  parity; corrupted-MP3 parity incl. report; unsupported-rate retention +
  identical error; fatal-error parity.
* `moodwave-audio/tests/decode_degraded.rs`: 8 (WP-3, unchanged, green).
* `moodwave-psp-orig`: 19 (2 new: prefix bit-identity + tightness).
* `moodwave-wasm`: 4; workspace build incl. CLI/FFI wrappers green; clippy
  clean for all touched crates (remaining warnings are pre-existing in the
  frozen `sensme-orig`).

Web gates (Playwright, against `pnpm preview`): 13/13 green — the 12
pre-existing gates plus the new `memory-bound` gate (§9.2). (`tmp-cap.mjs`
is a one-off UI-caption script, not an analysis gate; it fails at baseline
too — it imports `esbuild`, which is not a dependency of `apps/web`.)

## 9. Memory measurements

### 9.1 Native RSS matrix

See §2 table. Method: `examples/membench.rs`, one pipeline run per process,
`VmHWM` at exit; old binary built from baseline `a12a0c3` in a throwaway
worktree (deleted). Limits: native x86-64 release build, not the wasm
allocator; the WAV input bytes dominate the new mode's RSS (uncompressed
input); allocator overhead included. The boundedness claim is about the
audio working buffers: retained frames cap exactly at the §4 prefix in every
run (1 984 512 / 2 159 901 / 992 256 observed).

### 9.2 wasm heap gate (`apps/web/scripts/memory-bound.mjs`)

Serves the production wasm package into the page (route interception,
service worker blocked at context level), instantiates the module, and reads
exported `WebAssembly.Memory` byteLength before/after one
`psp_analyze_and_classify` call — wasm memory never shrinks, so post-call
size bounds the peak. Fixture: 10-min 48 kHz stereo MP3 (ffmpeg-generated
at gate time, 9.2 MB; not committed).

* New pipeline: base 1.3 MB → peak 38.8 MB (**delta 37.5 MB** ≤ 100 MB
  acceptance limit), with integrity asserted: `fedChunks == 969`,
  `skippedPackets == 0`, `decodedPackets > 0`, loudness present.
* Old pipeline (same probe, pkg built from `a12a0c3`): **delta 618.7 MB** —
  confirms the OOM exposure (near Chrome's ~1 GB wasm limit).

Limits: measures the wasm linear-memory surface of one analyze call in the
page context (same binary the worker runs); JS-side structured-clone copies
and the app worker's own instance are excluded from the delta.

## 10. Compatibility verification

* Frozen crate untouched: five SHA-256 pins byte-identical
  (`d22993b0…` Cargo.toml, `ecbb549a…` Cargo.lock, `2145292f…` lib.rs,
  `f6a23351…` tables.rs, `fc65f4c2…` tables_resample.rs);
  `phase15/verify_frozen_baseline.py` PASS after commit.
* Engine fingerprint unchanged; `LOUDNESS_VERSION = 2`;
  `PCM_CONVERSION_VERSION = "f32i16-1"`; feature vector v2 layout unchanged.
* CLI (`moodwave-cli`) and FFI (`moodwave-ffi`) keep the full-track wrapper
  API — compile and tests green, behavior unchanged.
* No IndexedDB schema/migration change.

## 11. Limitations and future work

* Decode still walks every packet (full-track loudness is a product
  requirement, ADR-018); per-file cancellation granularity unchanged.
* The wasm gate fixture is generated at gate time (ffmpeg); CI must have
  ffmpeg or `MOODWAVE_LONG_MP3` set — otherwise the gate fails loudly.
* Native RSS includes input bytes; for uncompressed inputs (WAV import)
  peak memory still scales with file size — inherent to holding the file
  bytes, not to the audio working set.
* Mono parity remains differential-only (GAP-6 open); `mono_unverified`
  flag unchanged.
* `tmp-cap.mjs`'s missing `esbuild` dependency is a pre-existing repo
  hygiene issue, untouched here.

## 12. Acceptance criteria traceability

17B §4.3 criteria:

1. ≤ 100 MB peak for 10-min 48 kHz stereo: **PASS** — 37.5 MB (§9.2),
   measured via `WebAssembly.Memory` growth as the criterion prescribed.
2. Bit-identical `PspOutcome` + loudness/gain before vs after, all four
   rates, incl. tracks longer than the prefix: **PASS** (§4, §5, §8 —
   bit-for-bit compares, never tolerance).
3. `LOUDNESS_VERSION` unchanged (v2): **PASS** (§5).
4. No frozen-crate edit; hashes unchanged: **PASS** (§10).

WP-4 mission criteria: bounded audio working buffers (§3, §9); bit-identical
results (§4, §5, §8); WP-3 counting preserved (§6); measured memory
reduction with documented method and limits (§2, §9); no new
decoder/resampler, no loudness bump, no DB migration (§7, §10).
