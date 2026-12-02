# Phase 17D — WP-3 (M-6): explicit degraded-decode reporting

Date: 2026-12-02
Baseline: `ee57f44` (Phase 17C WP-2). Scope: M-6 only (per Phase 17B
assessment §4.4 / §8 WP-3). WP-4 (M-5) deliberately not started — this
work package lands first so the skip-counting loop survives any later
windowing restructure.

## 1. Original M-6 finding

`decode_interleaved_f32` (`crates/moodwave-audio/src/audio.rs`) handled a
recoverable per-packet decoder error with
`Err(Error::DecodeError(_)) => continue` — corrupt packets were skipped
silently: not counted, not flagged. A heavily damaged file could therefore
produce a "successful" classification from surviving fragments,
indistinguishable from a clean file. Same entry point for wasm, CLI, FFI.

## 2. Decoder error behavior before remediation (traced)

Path: file bytes → symphonia probe → `next_packet()` → `decoder.decode()`
→ f32→i16 (`f32_to_i16`, pinned) → `PspStream`/`analyze_pcm` → worker
`analyzed` message → `putRecord`/`updateRecord` (IndexedDB) → UI.

Before:
- probe failure / no audio track / non-audio codec → `NoAudioTrack` (fatal)
- `next_packet`: `Ok(None)` and `ResetRequired` → normal end; any other
  error (including demux-layer `DecodeError`) → `Decode` (fatal)
- `decode()`: `DecodeError(_)` → **silent skip** (the finding); any other
  error → `Decode` (fatal)
- zero decoded samples → `Empty` (fatal)

Empirical probe (symphonia 0.6.1, pinned in Cargo.lock, run during this
phase on `fixtures/formats/tone.mp3`):
- byte-corruption inside MP3 frame bitstreams surfaces as `decode()` →
  `DecodeError(_)` (countable, exactly once per packet);
- some corruption is absorbed **inside symphonia's format reader** (frame
  resync) and never reaches the decoder — packet counts drop with **no**
  error observable at any layer;
- truncation ends the packet stream cleanly (`Ok(None)`) — not corruption;
- garbage bytes fail the probe (`NoAudioTrack`);
- a WAV with a zero-length data chunk probes but yields zero samples
  (`Empty`).

## 3. Error taxonomy (implemented)

| Class | Trigger | Outcome |
|---|---|---|
| Fatal | probe failure, no audio track, decoder-create failure, `next_packet` errors (incl. demux-layer `DecodeError` — kept fatal, not reclassified), non-`DecodeError` decoder errors, unknown rate, zero samples (`Empty`) | `Err(AudioError)` → no PCM → no classification (unchanged) |
| Normal | `Ok(None)` / `ResetRequired` stream end (incl. truncation) | success, `skipped_packets == 0` |
| **Degraded** (new) | `decode()` → `DecodeError(_)` | packet skipped **and counted**; success with `skipped_packets > 0` |
| Unobservable | format-reader internal resync past corrupt frames | **not counted** (no reliable evidence) — documented limitation |
| Cancellation | importer loop `shouldCancel` (TS) | orthogonal; never an error, never a decode outcome |

## 4. Recoverable vs fatal semantics

Recoverable = per-packet `DecodeError` from the decoder only. Everything
that was fatal before stays fatal — no fatal condition was downgraded to
"degraded", so no silent fallback converts fatal decode errors into
successful classifications. Fatal failures still reject the wasm call and
are counted as import/rebuild errors (record not stored).

## 5. Packet accounting

`moodwave-audio::DecodeReport { decoded_packets, skipped_packets }` (+
`degraded()` helper). Counting happens at exactly one site — the
`decode()` error arm — the only layer that sees those packets, so
double-counting across layers is impossible. End-of-stream,
`ResetRequired`, truncation, and other-track packets are never counted.
Counts are deterministic for the same input + symphonia version (pinned
by Cargo.lock; asserted by tests).

New entry points: `load_pcm_with_report` / `load_pcm_bytes_with_report`
return `(Pcm, DecodeReport)`. The existing `load_pcm` / `load_pcm_bytes`
are thin wrappers (CLI/FFI unchanged; asserted PCM-identical by test).

## 6. Threshold status — unresolved product decision

Per the Phase 17B assessment the abort threshold is a product decision.
**No threshold was invented.** Policy implemented: **flag-only** —
degraded tracks are analyzed, stored, and disclosed; nothing aborts on a
corruption ratio. The counts are exposed end-to-end so a future decision
(flag-only vs abort-past-ratio vs hybrid) needs no further plumbing.
This remains an open decision for the operator.

## 7. Worker / persistence changes

- `moodwave-wasm::AnalysisResult` gains `decodeReport: {decodedPackets,
  skippedPackets}` (always present on success). Worker protocol shape
  otherwise unchanged; cancellation and progress reporting untouched.
- `LibraryRecord` gains the **additive** optional field
  `decodeReport?: DecodeReport | null` — no IndexedDB schema change, no
  DB version bump, no migration (records analyzed before this change
  simply have no report and are treated as clean).
- Consistency: the report is written **inside the same record put** as
  the classification (`putRecord` / `updateRecord`), so a stored
  classification can never disagree with its decode status; verified
  across reload by the Playwright gate.
- Importer/rebuild: `ImportProgress.degraded`, `RebuildProgress.degraded`
  and `RebuildResult.degraded` count tracks analyzed from incomplete
  audio. Degradation does **not** invalidate the engine fingerprint
  (it is a property of the stored audio, not a migration failure —
  re-running cannot fix it); only `errors`/`cancelled` keep the H-1
  stale-fingerprint retry semantics.

## 8. UI disclosure

No redesign. The existing status surfaces (first-run/update card and the
top-left status line) already show `(N failed)`; degraded tracks are now
disclosed with the same convention: `(N decoded with errors)`. The
per-record report is data-level (like `fallbackApplied`/`monoUnverified`
flags) — surfacing it on the now-playing card was not requested and is
left as a future UX item.

## 9. Tests and results

Rust (`crates/moodwave-audio/tests/decode_degraded.rs`, deterministic
byte-edits of the repo's own `tone.mp3` fixture — no network):
1. clean MP3 → `skipped_packets == 0`, not degraded;
2. one corrupt frame (XOR @3000) → exactly **1** skip, degraded;
3. two corrupt frames (@60, @3000) → exactly **2** skips;
4. decoding continues after corruption (≥ decoded−2 packets, PCM > half
   the clean length) and counts/PCM are identical across runs;
5. garbage bytes → fatal `NoAudioTrack`, no PCM;
6. zero-length WAV data chunk → fatal `Empty` (no usable PCM can never
   classify);
7. truncated tail → **not** degraded (clean stream end);
8. report-free wrappers return PCM byte-identical to the report entries.

Playwright gate `apps/web/scripts/decode-degraded.mjs` (new, 6
assertions): clean import report persisted with zero skips; degraded
import → `progress.degraded == 1`, persisted `skippedPackets == 1`,
classification intact (degraded ≠ fatal); worker propagation
`engine.analyze` → `skippedPackets == 2`; garbage → rejected, no record;
cancellation after one file → degraded file counted, cancelled file
absent, `errors == 0`; reload → report + classification consistent.

Results (this session):
- `cargo test -p moodwave-audio`: 13 lib + **8 new** + 2 formats, all pass.
- `cargo test -p moodwave-psp-orig`: 17/17 (WP-2 four-rate parity matrix
  unchanged and green — all four rates retain parity).
- `cargo test --workspace`: exit 0. Scoped `cargo fmt --check`: exit 0.
  `cargo clippy --workspace --all-targets -- -D warnings`: exit 0.
- `cargo test --manifest-path crates/sensme-orig/Cargo.toml`: exit 0
  (vendored standalone procedure; `target/` removed afterwards).
- `pnpm --dir apps/web wasm` / `build`: exit 0.
- Playwright gates: **12/12** (11 pre-existing + decode-degraded).

## 10. Compatibility verification

- Clean-track classification outputs unchanged: the decode loop's PCM
  output for clean files is bit-identical (wrappers asserted equal);
  the frozen engine, adapter, feature-vector layout v2, masks, and
  IndexedDB migration behavior were not touched.
- No frozen source changed: five vendored SHA-256 pins byte-identical
  (`d22993b0…`, `ecbb549a…`, `2145292f…`, `f6a23351…`, `fc65f4c2…`);
  `phase15/verify_frozen_baseline.py` 16/16 matched (verdict returns to
  PASS once committed — its guard flags the uncommitted tree).
- No old classifier reintroduced; no new silent fallback: fatal decode
  errors still reject; degraded results carry explicit counts.
- CLI (`moodwave-cli`) and FFI (`moodwave-ffi`) keep the wrapper API —
  behavior unchanged (they can adopt the report later).

## 11. Limitations and future work

1. **Undercount by design:** corruption absorbed by symphonia's format
   reader resync is invisible at every layer and is not counted;
   `skipped_packets` is a lower bound on damage, never an upper bound.
   (Observed empirically in the Phase 17D probe.)
2. Exact skip counts in tests are symphonia-version dependent (pinned
   0.6.1 in Cargo.lock); a symphonia upgrade may change them — the
   tests will fail loudly, not silently.
3. Threshold policy (abort-past-ratio) remains an open product decision;
   all accounting is in place for it.
4. CLI/FFI do not yet surface the report (web path only, per scope).
5. Per-record UI surfacing (now-playing disclosure) intentionally not
   added (no UI redesign in scope).
6. Interaction with WP-4 (M-5): when windowed decode lands, the skip
   counters must keep counting over the **decoded prefix**; the counting
   site is a single arm in the loop to make that restructure safe.
