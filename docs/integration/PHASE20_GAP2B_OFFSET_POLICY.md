# Phase 20 — Stage A: GAP-2b Analysis-Window Offset Policy

Date: 2026-12-08
Mode: **investigation + policy only** — no production code, tests, CI, goldens,
Git history, or frozen-repo files were modified. Only this document was created.
Baseline: `6e0869a` (== `origin/main`); frozen baseline verification
(`phase15/verify_frozen_baseline.py`) → **PASS** (16/16); the five vendored
SHA-256 pins re-verified byte-identical via
`cargo test --manifest-path crates/sensme-orig/Cargo.toml` (6/6 pass); full
`cargo test --workspace` green pre-change.

Evidence labels (as in Phase 17B): **[CAP]** native PPSSPP capture evidence
(frozen repo corpus), **[VF]** verified fact (direct inspection), **[TR]**
test/command executed here, **[IN]** inference.

---

## 1. Evidence summary and provenance

### 1.1 Native behavior (frozen repo, read-only)

Source: `docs/reverse-engineering/SENSME_GAP2B_WINDOW_OFFSET_REPORT.md`
(Phase 18B), `phase18b/gap2b_results.json`, `SENSME_GAP2A_FIRING_CAPTURE_REPORT.md`
(Phase 18A), Phase 19 audit §9.1 (WI-1).

**[CAP]** The native PSP SensMe analysis does **not** start at sample 0. For
every verified source it seeks the raw decoder stream and analyzes a
contiguous window of **969 × 2048 frames** starting at:

| Model | Raw decoder sample | MPEG frame | Time |
|---|---|---|---|
| 9/10 sources | **661,248** | **574** | 14.994286 s |
| Trust (exception) | **660,096** | **573** | 14.968163 s |

Seek-target model: the last MPEG-1 Layer III frame boundary at or before
exactly 15.000 s: `floor(15.0 × rate / 1152)` frames. Fits 9/10 sources
exactly; NCC 1.0, within-1-LSB fraction 1.000, `max_abs_diff` ≤ 1 at the
aligned lag. **[CAP]** The native decoder performs **no gapless trim**: the
captured `pcm_in.bin` streams are raw decoder coordinates (frame-aligned,
encoder delay included). Phase 18C confirmed the offset is channel- and
rate-independent in time (≈15 s at every supported rate).

### 1.2 Provenance verification performed here

**[TR]** Re-verified against the frozen repo on disk (read-only):

- All **30 capture files** referenced by `phase18b/gap2b_results.json`
  re-hashed: **30/30 SHA-256 match** the recorded `capture_sha256`.
- All **10 source MP3s** are present on disk; spot-checked `04 Trust.mp3`
  (`8ea2078a…c485`) and `04 Brains.mp3` (`2546a2a9…4853`) — both match the
  recorded `src_sha256`.
- Per-source alignment table reproduced from `gap2b_results.json`: every
  source aligns at 661,248 (frame 574) except Trust at 660,096 (frame 573).
  The larger lags in the `a-1`/join-analysis captures are
  `native_start + k × 2048` (documented in 18B §"join analysis"), not
  separate seeks.

### 1.3 Host-decoder coordinate system (measured here)

**[TR]** Empirical probe (standalone crate, symphonia **0.6.1** exactly as
pinned in `Cargo.lock`) on the repo fixture
`fixtures/formats/03 Ghost Of Days Gone By.mp3` (MPEG-1 L3, 44 100 Hz stereo,
Xing 10 166 frames, LAME tag present):

| Decode mode | Samples/channel | Notes |
|---|---|---|
| `gapless = true` (symphonia default; **current app behavior**) | 11 710 020 | trim_start **1 105**, trim_end **107** |
| `gapless = false` | 11 711 232 | = Xing 10 166 × 1152 — **raw decoder coordinates** |

- The gapless-trimmed stream is **exactly** the raw stream minus the trim:
  `gapless1[i] == gapless0[i + 1105]` over the full overlap, bit-exact
  (not a tolerance). **[TR]**
- Mechanism located in the pinned sources: `symphonia-bundle-mp3-0.6.1/src/
  decoder.rs:130` applies `packet.trim_start/trim_end` only when
  `opts.gapless` is true; `symphonia-core-0.6.1/src/codecs/audio.rs:225`
  defaults `gapless: true`. The trim values come from Xing/LAME
  (`demuxer.rs:435, 848–855`). `AudioCodecParameters` in 0.6.1 does **not**
  expose `delay`/`padding` publicly, so the app cannot currently read the
  start-skip to compensate for it. **[VF]**
- The measured skip (1 105) is one of the exact per-file skips 18B observed
  for ffmpeg/LAME (0 / 1 105 / 2 257). **[CAP]**

**Consequence:** the app's decoded PCM today is in *gapless-trimmed*
coordinates, while the native window position is defined in *raw decoder*
coordinates. A fixed 661 248-sample offset into gapless-trimmed PCM lands
`trim_start` samples (0–2 257 observed, ≈ 0–2 MPEG frames) **late** relative
to the native window — outside the ±1-frame tolerance the evidence supports.

---

## 2. Current pipeline trace (exact files/functions)

Production analysis path (browser):

1. **Decode** — `crates/moodwave-audio/src/audio.rs`:
   `load_pcm_streaming` → `decode_core(label, reader, hint, streaming=true)`
   (audio.rs:168). Symphonia probe + decoder with
   `AudioDecoderOptions::default()` (audio.rs:203–205) → **gapless trim
   applied** (§1.3). Per-packet f32 → pinned `f32_to_i16` (audio.rs:324,
   D-12); i16 retained only up to `analysis_prefix_frames(rate)`
   (audio.rs:211–215, 259–265); loudness accumulated over the **whole track**
   (audio.rs:266–277); `DecodeReport` counts decoded/skipped packets
   (audio.rs:243, 282).
2. **Prefix bound** — `crates/moodwave-psp-orig/src/lib.rs`:
   `analysis_prefix_frames(rate)` (lib.rs:84): 22 050 → 992 256;
   32 000 → 1 439 934; 44 100 → 1 984 512; 48 000 → 2 159 901 frames.
3. **Adapter** — `PspStream::new(pcm)` (lib.rs:227) gates rate/channels, then
   `NativeChain::new(&pcm.samples, …)` (frozen `sensme-orig` lib.rs:1639)
   builds the chain over the **entire given slice, starting at sample 0**.
   `push`/`finish` feed ≤ 969 chunks (lib.rs:248–313). `analyze_pcm`
   (lib.rs:319) is the whole-track convenience wrapper.
4. **WASM** — `crates/moodwave-wasm/src/lib.rs`: `psp_analyze_and_classify`
   calls `load_pcm_streaming` then `analyze_pcm`; `psp_feature_vector`
   (lib.rs:121, v2, 28 values) + `psp_classification` (lib.rs:141);
   `contract_meta()` (lib.rs:171) publishes
   `{pspAlgorithmVersion, pcmConversionVersion, loudnessVersion, channels}`.
5. **Worker/browser** — `apps/web/src/engine/worker.ts` → `engine.ts` →
   `importer.ts` (`importFiles`, `rebuildLibrary`); records persisted by
   `library.ts` (IndexedDB v2, `meta` store holds the engine fingerprint).
6. **Fingerprint** — `apps/web/src/engine/types.ts:21`
   `engineFingerprint(m) = ${pspAlgorithmVersion}|${pcmConversionVersion}|loud${loudnessVersion}`
   (current value `psp-orig-0.1.0-frozen|f32i16-1|loud2`).
7. **Migration** — `apps/web/src/App.tsx:168–194`: on boot, stored fp ≠
   current fp → rebuild prompt; fp committed **only** after
   `res.done && res.errors === 0` (clean complete rebuild; Phase 17A H-1
   guarantees, gated by `apps/web/scripts/migration-h1.mjs`).
8. **Other shells** — CLI `psp-analyze` (`crates/moodwave-cli/src/main.rs:58`)
   and FFI (`crates/moodwave-ffi/src/lib.rs:56`) use `load_pcm` (full-track
   retention) then `analyze_pcm`. Playback does **not** use the Rust decode
   path (`apps/web/src/engine/player.ts` uses `HTMLAudioElement`).

**Divergence point [VF]:** nothing between the decoder and `NativeChain`
applies any seek — the chain always starts at decoded sample 0. The offset
must be introduced in the **adapter** (window selection) and the **audio
layer** (retention cap + decode coordinates), never in the frozen engine.

---

## 3. Proposed offset algorithm

### 3.1 Decode coordinates

Set `AudioDecoderOptions::default().gapless(false)` in `decode_core`
(audio.rs:203–205), for **all** decode entry points (single decode loop, no
second path). Rationale:

- The native captures are raw decoder coordinates (no gapless trim) —
  `gapless(false)` puts the app's PCM in **the same coordinate system**, so
  the frame-574 constant from the evidence applies directly.
- Sample values are unchanged where they overlap (§1.3, bit-exact); only the
  trim is disabled. No re-decoding, no extra copies.
- The start-skip is not readable from symphonia 0.6.1's public API
  (§1.3), so compensating while keeping `gapless(true)` would require
  parsing Xing/LAME in the app — a second source of truth, rejected.

### 3.2 Offset formula

In `moodwave-psp-orig` (adapter — single source of truth for all shells):

```
ANALYSIS_WINDOW_VERSION = "seek15-1"

analysis_window_offset_frames(rate) -> Option<usize>:
    rate supported?  yes -> Some((15 * rate / 1152) * 1152)   // integer floor
                     no  -> None
```

| Rate | Offset frames | Time | MPEG-frame alignment |
|---|---|---|---|
| 22 050 | 330 624 | 14.994286 s | 574 × 576 (MPEG-2 L3: 576 divides 1152, boundary exact) |
| 32 000 | 479 232 | 14.976000 s | 416 × 1152 (MPEG-1 L3) |
| 44 100 | 661 248 | 14.994286 s | **574 × 1152 — the native constant** |
| 48 000 | 720 000 | 15.000000 s | 625 × 1152 (MPEG-1 L3) |

- The formula is the 18B seek-target model verbatim: floor to a 1152-sample
  boundary at/below 15.0 s. At every supported rate this is also aligned to
  the actual MPEG frame size (1152 for MPEG-1 L3; 576 divides 1152 for
  MPEG-2 L3 at 22 050), so the window always starts on a frame boundary.
- The offset is in **frames** (per-channel sample positions), identical for
  mono and stereo — matching 18C's channel-independence evidence.
- The window length is unchanged: `analysis_prefix_frames(rate)` (969 ×
  2048 output frames). The adapter feeds
  `pcm.samples[offset·ch .. (offset + prefix)·ch]` to `NativeChain::new` —
  a subslice of the existing buffer, no copy.
- `analysis_retention_frames(rate) = offset + prefix` is the new streaming
  retention cap used by `decode_core` (replacing `analysis_prefix_frames`
  at audio.rs:212). Unsupported rates keep full retention (unchanged
  rejection path).
- `PspOutcome` gains `window_start_ms: u64` (= offset·1000/rate) for
  provenance; `window_ms` semantics unchanged.

### 3.3 Coordinate-system scope

The offset is a **time-based policy applied to raw decode coordinates for
every supported container** (MP3, and by extrapolation AAC/M4A, FLAC, OGG,
WAV at supported rates). Native evidence exists only for MP3/AAC (the PSP
formats); applying the same 15 s rule to other containers is a documented
extrapolation for app-internal consistency, not a native-fidelity claim.
`gapless(false)` likewise applies to all formats (for lossless containers it
disables metadata-driven trim only; sample values are unchanged).

### 4. Trust exception analysis and disposition

**[CAP]** Trust (`04 Trust.mp3`, sha256 `8ea2078a…c485`, verified present)
aligns at raw sample 660 096 = frame **573** = 14.968163 s — exactly one
MPEG frame (1 152 samples, 26.1 ms) **earlier** than the model. 18B §: no
tested delay/padding/byte-seek model explains it; the only observed
container difference is Xing+LAME inside frame 0. The mechanism is
**unresolved** and remains an open research observation (Phase 19 §9.4).

**Disposition:**

- Implement the frame-574 model (9/10 exact). The accepted fidelity bound is
  **±1 MPEG frame (26.1 ms)** — the evidence supports no tighter universal
  rule and no per-file rule.
- **No per-track heuristics** of any kind (no container-tag inspection, no
  content, duration, filename, or genre dependence). One universal
  deterministic formula.
- Trust's one-frame deviation is preserved here and in the implementation
  report as an **unresolved observation**, not normalized away. A future
  capture campaign (frozen-repo phase) is the only path to explain it; it
  does not block this policy.

---

## 5. Short-file and degraded-decode behavior

### 5.1 Files shorter than the window

Let `len` = decoded frames (raw coordinates). Deterministic clamp, applied
in the adapter:

| Condition | Behavior |
|---|---|
| `len ≤ offset` | **offset := 0** — analyze from sample 0 (today's behavior). Native behavior for <15 s tracks is unevidenced; this is the conservative deterministic fallback and keeps every short fixture (e.g. `tone.mp3`, 3 s) behaviorally identical. |
| `offset < len < offset + prefix` | Feed `[offset, len)` — the existing tail-drop semantics (partial trailing chunk dropped, A8/A10) apply unchanged. |
| `len ≥ offset + prefix` | Full 969-chunk window at the offset. |

The clamp is a pure function of `(rate, len)` — deterministic, no heuristics.

### 5.2 Degraded / truncated decode

Unchanged contract (Phase 17D M-6): recoverable packet errors are counted in
`DecodeReport` and flagged; fatal errors produce no record. The offset
applies to whatever PCM was actually decoded; if corruption shortens the
output, §5.1 clamps handle it. `skipped_packets` counting is at the packet
level and is unaffected by window selection. Truncated tails remain
non-degraded (A8).

### 5.3 Loudness consequence

Loudness (ADR-018, playback feature) is accumulated in `decode_core` over
the whole decoded stream; with `gapless(false)` it now includes the encoder
delay/padding (≤ ~2 300 samples observed). The measurement **formula and
version (`LOUDNESS_VERSION = 2`) are unchanged**; input values shift
negligibly (peak unaffected; RMS diluted by < 0.02 % on album-length
tracks). This is covered by the fingerprint-driven rebuild (§7) and recorded
as an accepted side effect. Playback itself is unaffected (HTMLAudioElement).

---

## 6. Streaming / memory implications

- Retention cap grows by exactly the offset: worst case 48 000 Hz →
  720 000 + 2 159 901 = 2 879 901 frames ≈ **11.5 MB** stereo i16 (was
  8.6 MB). Extend-to-cap semantics unchanged (audio.rs:259–265).
- WASM working set for the `memory-bound.mjs` gate (10-min 48 kHz stereo,
  measured 37.5 MB ≤ 100 MB) rises by ≈ 2.9 MB → ≈ 40.4 MB. Well inside the
  gate; the gate's analysis assertions (969 chunks, clean report, loudness
  present) still hold.
- No double decoding, no additional PCM copies: the adapter slices the
  existing retained buffer; `NativeChain::new` receives a subslice.
- Streaming vs whole-track parity is preserved by construction: both paths
  produce the same raw-coordinate PCM and the adapter applies the same
  window. The `streaming_parity.rs` oracle (full-track path vs streaming)
  compares identical code paths and remains bit-exact.
- CLI/FFI (`load_pcm`, full retention) automatically get the same window via
  the adapter — CLI memory actually improves (chain built over the slice,
  not the whole track).

---

## 7. Fingerprint and migration design

**Why the old fingerprint cannot remain valid:** the offset changes the
classifier's input window, therefore pair scores, masks, and channel
assignments on long tracks. Records stored under
`psp-orig-0.1.0-frozen|f32i16-1|loud2` encode the *old* window and would be
silently stale.

**Design (additive, no frozen-engine version change):**

- `moodwave-psp-orig`: `pub const ANALYSIS_WINDOW_VERSION: &str = "seek15-1";`
  (window policy lives in the adapter, not the frozen engine —
  `PSP_ENGINE_VERSION = "psp-orig-0.1.0-frozen"` stays byte-true).
- `moodwave-wasm` `ContractMeta` gains `analysisWindowVersion: &'static str`.
- `apps/web/src/engine/types.ts`:
  `engineFingerprint(m) = ${m.pspAlgorithmVersion}|${m.pcmConversionVersion}|loud${m.loudnessVersion}|win-${m.analysisWindowVersion}`
  → new value `psp-orig-0.1.0-frozen|f32i16-1|loud2|win-seek15-1`.
- **Stale detection:** unchanged App.tsx boot logic — stored fp ≠ current fp
  → rebuild prompt → `rebuildLibrary` re-decodes/re-analyzes every record
  in place (records, audio blobs, tags, artwork, favourites, decode reports
  preserved per existing importer semantics).
- **Commit rule unchanged:** fp written **only** after
  `res.done && res.errors === 0` (H-1). Cancellation, per-track failure, and
  persistence failure leave the fp stale; retry completes — all six
  `migration-h1.mjs` scenarios must still pass.
- **Gate scripts:** `migration.mjs:56` and `migration-h1.mjs:127` hardcode
  the fingerprint formula and must be updated in lockstep with `types.ts`
  (they read `engine.contract()` live, so adding the field is compatible).
- **Degraded reports:** `decodeReport` persistence and `isDegradedAnalysis`
  are untouched; rebuild regenerates them per track as today.
- No IndexedDB schema version bump is required: the fingerprint lives in the
  existing `meta` store and the record shape gains only optional fields.

---

## 8. Compatibility and regression risks

| Risk | Assessment |
|---|---|
| Masks change on long tracks | **Intended** (fidelity fix); forced rebuild migrates every record. Short tracks (<15 s) unchanged by the §5.1 clamp. |
| `gapless(false)` changes decoded lengths | Existing tests use relative comparisons, not absolute lengths **[VF]** (grep of `crates/moodwave-audio/tests/*`); loudness values shift negligibly (§5.3). |
| Frozen pins | Untouched — offset lives entirely in `moodwave-psp-orig` (adapter) and `moodwave-audio` (decode options/retention). Five SHA-256 pins + `verify_frozen_baseline.py` must stay green. |
| `analysis_prefix_frames` consumers | `streaming_parity.rs` uses it as the retention oracle; it must be updated to the new retention formula in lockstep (test-side, not behavior). |
| memory-bound gate | +≈2.9 MB worst case; margin preserved (§6). |
| decode-degraded gates | Packet-level counting unaffected. |
| CLI/FFI parity | Adapter-level application guarantees identical windows. |
| Trust-class files | Land 1 frame (26 ms) later than native — accepted ±1-frame fidelity bound, documented, not hidden. |
| Old goldens/manifests | Preserved; no historical golden is rewritten. New offset-specific goldens are additive. |

---

## 9. Test plan (Stage B)

Rust unit/integration:

1. `offset_exact_at_all_rates` — `analysis_window_offset_frames` returns
   330 624 / 479 232 / 661 248 / 720 000; `None` for unsupported rates.
2. `offset_frame_boundary_rounding` — floor-to-1152 semantics; 15.0 s exact
   at 48 000; never exceeds 15.0 s.
3. `window_length_unchanged` — fed chunks still ≤ 969; `window_ms`
   unchanged; `window_start_ms` = offset·1000/rate.
4. `window_extraction_matches_slice` — adapter outcome on a long synthetic
   track == `analyze_pcm` on the hand-sliced `[offset, offset+prefix]`
   (bit-for-bit, 4 rates × mono/stereo).
5. `short_file_clamp` — `len ≤ offset` → identical outcome to today's
   from-zero analysis; `offset < len < offset+prefix` → tail-drop parity.
6. `offset_independent_of_channels` — mono vs duplicated-stereo at the
   offset agree (18C semantics).
7. `streaming_parity` updated: retention = offset + prefix; streaming ==
   whole-track bit-identical at all rates, including chunk boundaries that
   straddle the offset boundary and partial final chunks.
8. `decode_degraded` additions: corrupted fixture with offset active keeps
   `DecodeReport` counts identical to the no-offset decode of the same
   bytes; clamped short output stays non-degraded.
9. `determinism` — repeated analyses bit-identical.
10. Native anchor **[CAP-derived]**: a differential test replaying the
    Phase-18B `a27_chunk0000_pcm_in.bin`-style window semantics is **not**
    reproducible from repo fixtures (18B sources are outside the repo);
    instead, a fixture-derived golden: decode the repo 44 100 fixture with
    `gapless(false)`, assert sample index 661 248 is the window start and
    the 969-chunk window is fed contiguously. (No fabricated captures.)
11. CLI/WASM parity: same file through `psp-analyze` and the wasm entry
    yields identical masks/pairs.

Web/e2e (Playwright, additive or updated in place):

12. `migration.mjs` + `migration-h1.mjs`: fingerprint formula updated; all
    six H-1 scenarios (success, failure, retry, cancel, persistence error)
    still pass with the new fp value.
13. `memory-bound.mjs`: unchanged thresholds; must stay green.
14. `decode-degraded.mjs`: unchanged assertions; must stay green.
15. New: boot with a library seeded under the **old** fingerprint triggers
    rebuild and lands the new fp only after a clean pass.

Regression suite (unchanged commands): full `cargo test --workspace`,
frozen crate tests (pins), fmt/clippy with vendored exclusions, WASM build,
frontend build/typecheck, all existing Playwright gates,
`phase15/verify_frozen_baseline.py`.

---

## 10. Implementation acceptance criteria

Stage B is accepted only if **all** of the following hold:

1. `analysis_window_offset_frames` implements
   `floor(15·rate/1152)·1152` for the four supported rates; single universal
   formula; no per-track heuristics.
2. The offset is applied by PCM slicing in `moodwave-psp-orig` (adapter) +
   retention cap in `moodwave-audio`; the five frozen files are byte-for-byte
   unchanged (`integrity.rs` pins + `verify_frozen_baseline.py` PASS).
3. Window length remains 969 × 2048 frames at every rate.
4. `gapless(false)` is set in the single shared decode loop; no second decode
   path, no double decoding, no extra PCM copies.
5. Short-file clamp (§5.1) implemented exactly; short fixtures' behavior and
   existing goldens unchanged.
6. Mono support, rate gating, fatal/degraded error taxonomy, and
   `DecodeReport` contract unchanged.
7. Streaming retention cap = offset + prefix; `memory-bound.mjs` green.
8. CLI, FFI, WASM, worker, and browser produce identical windows (parity
   tests green).
9. Fingerprint gains the `win-seek15-1` component; `PSP_ENGINE_VERSION`
   unchanged; fp committed only after a clean complete rebuild; all H-1
   scenarios green; both migration gate scripts updated in lockstep.
10. All §9 tests added and passing; the entire pre-existing regression suite
    passes with no golden/manifest rewritten.
11. `window_start_ms` recorded in `PspOutcome` (provenance), exposed through
    the analysis result as an optional additive field.
12. Trust ±1-frame limitation documented in code comments and the
    implementation report; no claim of exact native parity for Trust.

---

## Recommendation

**POLICY_APPROVED_FOR_IMPLEMENTATION**

The native offset is confirmed by SHA-256-verified capture evidence (9/10 at
raw frame 574; Trust at 573 preserved as an unresolved observation). The
host-decoder coordinate mismatch is closed deterministically by decoding in
raw coordinates (`gapless(false)`, measured bit-exact against the current
path), after which the native constant applies directly with a documented
±1-frame fidelity bound. All changes are confined to the adapter and audio
layers; the frozen engine, memory bounds, error contracts, and migration
architecture are preserved.
