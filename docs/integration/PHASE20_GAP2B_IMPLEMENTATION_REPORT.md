# Phase 20 — GAP-2b Implementation Report

Date: 2026-12-08
Scope: Phase 20 only (GAP-2b analysis-window offset, WI-1). Stage A policy:
`docs/integration/PHASE20_GAP2B_OFFSET_POLICY.md` (disposition
**POLICY_APPROVED_FOR_IMPLEMENTATION**); Stage B executed under that approval.
No commits were made (no authorization); all changes are working-tree only.

---

## 1. Stage A evidence and policy decisions (summary)

Full detail in `PHASE20_GAP2B_OFFSET_POLICY.md`. Key points:

- **Native evidence re-verified read-only** in the frozen repo: all 30
  capture files in `phase18b/gap2b_results.json` re-hashed (30/30 SHA-256
  match); all 10 source MP3s present (spot-checked Trust/Brains hashes).
  9/10 sources align at raw decoder sample 661 248 = MPEG frame 574 =
  14.994286 s; Trust at 660 096 (frame 573) — preserved as an unresolved
  observation.
- **Host-decoder coordinate study** (standalone probe, symphonia 0.6.1 as
  pinned): the app's decode was gapless-trimmed (trim_start 1 105 /
  trim_end 107 on the repo 44.1 k fixture); `gapless(false)` reproduces the
  raw decoder stream (Xing × 1152 samples) bit-exactly over the overlap.
  The native decoder performs no gapless trim, so the app now decodes in
  raw coordinates and applies the native frame-574 constant directly.
- **Policy**: offset = `floor(15 × rate / 1152) × 1152` frames, applied by
  PCM slicing in the adapter; short-file clamp (len ≤ offset → offset 0);
  ±1-frame fidelity bound; no per-track heuristics; window length unchanged
  (969 × 2048 frames).

## 2. Stage B implementation changes

### Offset + window selection (adapter)

`crates/moodwave-psp-orig/src/lib.rs`

- `ANALYSIS_WINDOW_VERSION = "seek15-1"` (adapter policy version;
  `PSP_ENGINE_VERSION` unchanged — the frozen engine is untouched).
- `analysis_window_offset_frames(rate)`: `floor(15·rate/1152)·1152` →
  330 624 / 479 232 / 661 248 / 720 000 frames at 22 050 / 32 000 /
  44 100 / 48 000 Hz; `None` for unsupported rates.
- `analysis_retention_frames(rate)` = offset + prefix (new bounded-decode
  cap): 1 322 880 / 1 919 166 / 2 645 760 / 2 879 901 frames.
- `resolve_window(rate, frames)` — deterministic short-file clamp
  (`frames ≤ offset → offset 0`), pure function of `(rate, frames)`.
- `PspStream::new` now feeds `NativeChain` the slice
  `[offset, offset + prefix]` (subslice of the caller's buffer — no copy).
  The frozen engine has no seek and none was added.
- `PspOutcome` gains `window_start_ms` (offset·1000/rate, or 0 when clamped).

### Decode coordinates + retention (audio layer)

`crates/moodwave-audio/src/audio.rs`

- `decode_core` builds the decoder with
  `AudioDecoderOptions::default().gapless(false)` — raw decoder coordinates
  for every entry point (single decode loop; no second path).
- Streaming retention cap switched from `analysis_prefix_frames` to
  `analysis_retention_frames` (offset + prefix). Extend-to-cap semantics,
  loudness accumulation, and `DecodeReport` counting unchanged.

### WASM surface

`crates/moodwave-wasm/src/lib.rs`

- `contract_meta()` gains `analysisWindowVersion` (`"seek15-1"`).
- `AnalysisResult` gains `analysisWindowStartMs` (from
  `PspOutcome.window_start_ms`). Feature-vector layout v2 unchanged.

### Web shell

- `apps/web/src/engine/types.ts`: `ContractMeta.analysisWindowVersion`;
  `engineFingerprint` now
  `${pspAlgorithmVersion}|${pcmConversionVersion}|loud${loudnessVersion}|win-${analysisWindowVersion}`;
  `AnalysisResult.analysisWindowStartMs?`; `LibraryRecord.analysisWindowStartMs?`
  (additive optional — no IndexedDB schema bump).
- `apps/web/src/engine/importer.ts`: import and rebuild paths persist
  `analysisWindowStartMs` alongside `decodeReport`.
- `apps/web/src/ui/Options.tsx`: about-line now also shows
  `window seek15-1` (diagnostics line only; no UI/UX redesign).
- `apps/web/scripts/migration.mjs`, `apps/web/scripts/migration-h1.mjs`:
  fingerprint formula updated in lockstep with `types.ts`.

### CLI

`crates/moodwave-cli/src/main.rs`: `psp-analyze` prints
`window_start_ms` + window-policy version (provenance).

## 3. Exact offset behavior implemented

| Rate | Offset (frames) | Time | Retention cap (frames) |
|---|---|---|---|
| 22 050 | 330 624 | 14.994286 s | 1 322 880 |
| 32 000 | 479 232 | 14.976000 s | 1 919 166 |
| 44 100 | 661 248 | 14.994286 s (native frame 574) | 2 645 760 |
| 48 000 | 720 000 | 15.000000 s | 2 879 901 |

- Tracks with `len ≤ offset` analyze from sample 0 (`window_start_ms = 0`).
- `offset < len < offset + prefix`: window `[offset, len)` (tail-drop).
- Mono and stereo identical (offset is in frames).
- End-to-end proof (CLI, repo 44.1 k fixture): `fed=969 …
  window_start_ms=14994 (window seek15-1)`; `tone.mp3` (3 s):
  `window_start_ms=0`.

## 4. Trust exception treatment

Implemented exactly as the policy: the frame-574 model for all tracks;
Trust's frame-573 capture remains an **unresolved observation** (documented
in `analysis_window_offset_frames` doc comment and the policy doc). No
per-track heuristic; accepted fidelity bound ±1 MPEG frame (26.1 ms). No
claim of exact native parity for Trust-class files.

## 5. Fingerprint and migration outcome

- New fingerprint: `psp-orig-0.1.0-frozen|f32i16-1|loud2|win-seek15-1`
  (observed live in the migration gate output).
- Old records (any prior fingerprint) are detected stale on boot and
  reprocessed through the existing Phase 17A rebuild architecture; the
  fingerprint is committed **only** after a clean complete rebuild
  (`res.done && res.errors === 0`). All six H-1 scenarios verified green
  (success, track failure, retry, cancellation, cancellation retry,
  persistence failure, persistence retry).
- `decodeReport` and all existing record fields (tags, artwork, favourite,
  loudness, gain) are preserved across rebuild; `analysisWindowStartMs` is
  additive.

## 6. Tests and exact results

New tests (11):

- `moodwave-psp-orig` (19 → 28 inline tests):
  `offset_exact_at_all_rates`,
  `offset_is_frame_boundary_floored_and_never_exceeds_15s`,
  `retention_is_offset_plus_prefix`,
  `window_start_recorded_at_offset_for_long_tracks`,
  `short_file_clamp_analyzes_from_zero`,
  `partial_window_above_offset_uses_tail_drop`,
  `offset_window_equals_frozen_engine_on_hand_sliced_window`,
  `window_moved_relative_to_track_start`,
  `offset_deterministic_across_repeats`.
  (Existing `parity_long_*` fixtures moved 50 s → 60 s because the offset
  consumes 15 s of the fixture; prefix-slicing tests re-based on the
  retention bound — semantics unchanged, bounds updated.)
- `moodwave-audio/tests/streaming_parity.rs` (5 → 7):
  `streaming_retention_covers_the_offset_window`,
  `streaming_decode_boundaries_straddle_the_offset` (offset-boundary
  straddles: off−1 / off / off+1 / off+1024).

Regression results (all executed here):

| Gate | Result |
|---|---|
| `cargo test --workspace` | **94 passed, 0 failed** |
| `cargo test --manifest-path crates/sensme-orig/Cargo.toml` | **6/6 passed** (incl. `vendored_files_match_phase14_pins`) |
| `cargo fmt --check` (per-member list, vendored excluded) | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `pnpm wasm` (wasm-pack release build) | ok; `seek15-1` + `analysisWindowStartMs` present in pkg |
| `pnpm build` (`tsc -b` + vite) | ok |
| `migration.mjs` | **OK** (new fp detected, rebuilt, committed, no reprocess on 2nd boot) |
| `migration-h1.mjs` | **OK** (all 6 safety scenarios) |
| `decode-degraded.mjs` | **PASS** (6 assertions) |
| `memory-bound.mjs` (10-min 48 k stereo) | **PASS** — wasm delta 55.1 MB ≤ 100 MB, 969 chunks, clean report, loudness present |
| `normalizer.mjs` / `metadata.mjs` / `db-blocked.mjs` | OK |
| `mediasession.mjs` / `grid.mjs` / `marquee.mjs` / `mouse.mjs` | OK |
| `mobile.mjs` / `fourc-firefox.mjs` | OK |
| CLI↔WASM parity (ad-hoc, same fixture bytes) | identical: mask 0x0021, fed 969, window_start 14 994 ms |

No existing test, golden, or manifest was rewritten to conceal a
discrepancy; the two fixture-size/bound updates in pre-existing tests are
semantic consequences of the offset (documented above).

## 7. Frozen-source integrity verification

- Five SHA-256 pins (`integrity.rs`): **pass** (2145292f…, f6a23351…,
  fc65f4c2…, d22993b0…, ecbb549a…).
- `phase15/verify_frozen_baseline.py`: frozen-repo side **16/16 files
  matched, 0 failures**. The script's overall verdict is FAIL solely
  because it also asserts a clean *app* working tree, which is dirty by
  design mid-implementation (the modified files are exactly this phase's
  changes). The frozen repo itself was not modified and no git repo was
  initialized there.

## 8. Remaining limitations and uncertainty

- **Trust frame-573**: unexplained; ±1-frame (26.1 ms) fidelity bound
  accepted. A future frozen-repo capture campaign is the only path to
  resolve it.
- **Decoder provenance**: PPSSPP HLE vs Sony hardware decoder equivalence
  remains unestablished (unchanged provenance boundary, Phase 19 §9.4).
- **Loudness inputs**: measured over the raw (untrimmed) stream now;
  values shift by ≤ ~2 300 samples of delay/padding (negligible; formula
  and `LOUDNESS_VERSION = 2` unchanged). Covered by the forced rebuild.
- **Non-MP3 containers**: the 15 s offset is a documented extrapolation
  beyond the native MP3/AAC evidence, applied for app-internal consistency.
- **Exact native seek API** (sceMp3Lib vs byte-offset seek): still unknown;
  only the resulting sample position is implemented.

## 9. Exact changed files

Modified (10):

```
apps/web/scripts/migration-h1.mjs
apps/web/scripts/migration.mjs
apps/web/src/engine/importer.ts
apps/web/src/engine/types.ts
apps/web/src/ui/Options.tsx
crates/moodwave-audio/src/audio.rs
crates/moodwave-audio/tests/streaming_parity.rs
crates/moodwave-cli/src/main.rs
crates/moodwave-psp-orig/src/lib.rs
crates/moodwave-wasm/src/lib.rs
```

Added (2):

```
docs/integration/PHASE20_GAP2B_OFFSET_POLICY.md
docs/integration/PHASE20_GAP2B_IMPLEMENTATION_REPORT.md
```

(`crates/moodwave-wasm/pkg/` rebuilt but gitignored.)

## 10. Git status

- HEAD: `6e0869a` (unchanged; == `origin/main`). **No commits or pushes
  were made** — no authorization.
- Working tree: the 10 modified + 2 new files above, plus 3 pre-existing
  untracked Phase 17B/19 docs (untouched).
