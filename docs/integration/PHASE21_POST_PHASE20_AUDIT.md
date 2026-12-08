# Phase 21 — Post-Phase-20 Integration Audit

Date: 2026-12-08
Mode: **read-only audit** (this report + `PHASE21_POST_PHASE20_AUDIT.json` are the
only files created; no production source, test, fixture, golden, schema, CI, or
config file was modified; nothing committed or pushed).
Machine-readable companion: `docs/integration/PHASE21_POST_PHASE20_AUDIT.json`.

---

## 1. Executive summary

The Phase 20 GAP-2b implementation (native PSP ≈15 s analysis-window seek) is
**correctly and consistently integrated across every production execution path**
found by source inspection and live probes:

- Offset formula `floor(15·rate/1152)·1152` verified arithmetically and in
  source (`analysis_window_offset_frames`, `crates/moodwave-psp-orig/src/lib.rs:141-144`);
  offsets 330 624 / 479 232 / 661 248 / 720 000 frames at 22 050 / 32 000 /
  44 100 / 48 000 Hz — exactly the audit's expected table.
- `gapless(false)` is applied **exactly once**, in the single shared decode
  loop (`decode_core`, `crates/moodwave-audio/src/audio.rs:204-208`); no other
  crate decodes PCM (`moodwave-core/src/scan.rs` only mentions symphonia in a
  comment; it uses lofty for tags).
- The offset is applied **exactly once** in every path (adapter
  `PspStream::new` → `resolve_window`); the streaming decoder retains
  `[0, offset+prefix)` without slicing, the adapter slices
  `[offset, offset+prefix)`.
- Window length unchanged: `MAX_CHUNKS = 969` × 2048 input frames
  (`lib.rs:36`, `analysis_prefix_frames` at `lib.rs:95-113`).
- All regression gates re-executed in this audit pass (workspace 94 tests,
  frozen 6/6 incl. SHA pins, fmt/clippy clean, WASM + TS + Vite builds, all 13
  Playwright gates, memory-bound 55.1 MB ≤ 100 MB).
- Frozen baseline intact: 5 vendored SHA-256 pins match the frozen repo
  byte-for-byte; `verify_frozen_baseline.py` frozen side 16/16 matched; no
  frozen-repo file modified today; no git repo in the frozen tree.
- Classification differential (10 real sources + 8 synthetic + repo
  fixtures): 9/10 real-music engine masks changed — **expected**, the window
  intentionally moved; stationary-signal fixtures unchanged; short fixtures
  provably unchanged (clamp). No unexpected differences found.

No defect requiring a remediation phase was found. Findings are LOW/INFO only
(§11). The remaining fidelity gaps (Trust frame-573, decoder provenance,
non-MP3 extrapolation) are unchanged from Phase 20 and remain open by design.

---

## 2. Repository baseline and integrity — VERIFIED

Observed (not assumed from prior reports):

| Item | Value |
|---|---|
| Moodwave HEAD | `6e0869a` (`main`, == `origin/main`) |
| Phase 20 changes | **still uncommitted** — 10 tracked files modified (`git status --porcelain`) |
| Untracked docs | 5: `PHASE17B_REMAINING_FINDINGS_ASSESSMENT.md`, `PHASE19_CONSOLIDATION_MATRIX.json`, `PHASE19_RECONSTRUCTION_CONSOLIDATION_AUDIT.md` (pre-existing), `PHASE20_GAP2B_OFFSET_POLICY.md`, `PHASE20_GAP2B_IMPLEMENTATION_REPORT.md` |
| Diffstat | matches the Phase 20 change set exactly (audio.rs +27, psp-orig lib.rs, wasm lib.rs, cli main.rs, streaming_parity.rs +74, types.ts, importer.ts, Options.tsx, migration.mjs, migration-h1.mjs) |

Five frozen pins — direct `sha256sum` of frozen repo vs vendored copies, all
equal, and equal to the `integrity.rs` expectations asserted by
`vendored_files_match_phase14_pins` (passes):

```
2145292f…  sensme-orig/src/lib.rs
f6a23351…  sensme-orig/src/tables.rs
fc65f4c2…  sensme-orig/src/tables_resample.rs
d22993b0…  sensme-orig/Cargo.toml
ecbb549a…  sensme-orig/Cargo.lock
```

`phase15/verify_frozen_baseline.py`: `files_checked: 16, files_matched: 16,
failures: []`. The script's overall `verdict: FAIL` is **only** the app-tree-
dirty guard (`app_modified_tracked_files` = exactly the 10 Phase 20 files) —
expected working-tree dirtiness, **not** a frozen-baseline violation.

Frozen repo: `find -newermt "2026-12-08 00:00"` → **no files modified today**.
The Dec-07 files (`phase18c/*`, GAP-6 docs) are pre-existing Phase 18C
evidence, untouched by Phase 20. No `.git` in the frozen tree.

---

## 3. Offset implementation audit — VERIFIED

Source: `crates/moodwave-psp-orig/src/lib.rs`.

- Formula (`:141-144`): `Some((15_usize.saturating_mul(rate as usize) / 1152) * 1152)`,
  gated by `sensme_orig::native_rate_index(rate)?` (supported rates only).
  Independently recomputed: 22 050→330 624 (287 frames), 32 000→479 232 (416),
  44 100→661 248 (574), 48 000→720 000 (625). All `%1152 == 0`, all
  `≤ 15·rate` and `> 15·rate − 1152` (floored, never past 15 s). No overflow:
  max intermediate 720 000 (fits u32/wasm32).
- Raw coordinates: `gapless(false)` at `audio.rs:207` — the only gapless
  reference in production code (grep over `crates/*/src` excluding the
  vendored crate: one call site + doc comments). No downstream trim: the
  decode loop copies decoded packets verbatim through the pinned
  `f32_to_i16` (`audio.rs:337-349`, unchanged).
- Slicing (`PspStream::new`, `lib.rs:299-329`): `start = offset·ch`,
  `end = min(start + prefix·ch, len)` — frame-aligned, channel-correct,
  subslice (no copy). `window_len` uses `saturating_mul`/`saturating_add` —
  no wraparound.
- Window length: `MAX_CHUNKS = 969` (`:36`); prefix per rate from
  `RS_IN_FRAMES`/FIR-tail derivation (`:95-113`) — unchanged from Phase 17E.
- Short-file clamp (`resolve_window`, `:161-166`): `frames > off` → offset;
  else `(0, 0)`. Boundary semantics: `len == offset` → clamp (analyzed from
  0); `len == offset+1` → window `[offset, len)` (tail-drop). Empty input:
  production decode rejects `Empty` before the adapter (`audio.rs:317-319`);
  a directly-constructed empty `Pcm` yields `fed=0` (defensive, unreachable
  in production — finding INFO-4).
- No double application: `resolve_window` is called only in `PspStream::new`
  (grep of call sites); `analyze_pcm` (`:403-407`) constructs one stream;
  the streaming decoder never slices at the offset (retains `[0, retention)`).
- Retention bound: `analysis_retention_frames = offset + prefix`
  (`:149-153`, `checked_add`); decode cap `pf·channels` with extend-never-
  exceed semantics (`audio.rs:272-278`) — allocation stays bounded.
  Worst case 48 000 Hz: 2 879 901 frames ≈ 11.5 MB stereo i16.
- Unsupported rates: `analysis_retention_frames → None` → full retention;
  adapter rejects with `PspError::UnsupportedRate` before any slicing
  (`lib.rs:300-302`); fatal taxonomy/check order unchanged
  (`audio.rs:309-319`). Test `unsupported_rate_keeps_full_retention_and_same_error`
  passes.

Off-by-one review: MPEG frame alignment holds at every rate (MPEG-2 LSF 576
divides 1152 at 22 050); `window_start_ms = off·1000/rate` integer division
yields 14 994 / 14 976 / 14 994 / 15 000 ms — matches live CLI/WASM output.

---

## 4. Production execution-path matrix — VERIFIED

Every entry point enumerated by export scan (`#[wasm_bindgen]`,
`#[uniffi::export]`, CLI `enum Command`, web call graph):

| # | Path | Decode site | Raw coords? | Offset applied | Classifier input | Window metadata | Errors/cancel |
|---|---|---|---|---|---|---|---|
| 1 | CLI `psp-analyze` (`main.rs:57-59`) | `load_pcm` → `decode_core(streaming=false)` | yes | `analyze_pcm` → `PspStream::new` | full decoded PCM sliced once | printed (`window_start_ms`, `seek15-1`) | `?` propagation |
| 2 | FFI `analyze_and_classify` (`moodwave-ffi/src/lib.rs:55-60`) | `load_pcm` | yes | same as #1 | identical to #1 | **not exposed** (finding LOW-1) | `FfiError::Analysis` |
| 3 | WASM `psp_analyze_and_classify` (`moodwave-wasm/src/lib.rs:69-106`) | `load_pcm_streaming` → `decode_core(streaming=true)` | yes | same | retention-capped PCM `[0, off+prefix)` → adapter slices `[off, off+prefix)` — bit-identical to full track (tests) | `analysisWindowStartMs` in result | `JsError`; panic caught |
| 4 | Browser worker (`worker.ts`) | (inside WASM #3) | n/a | n/a | passes `result` object whole through `postMessage` | survives structured clone (probe) | `{type:"error"}` message |
| 5 | Importer (`importer.ts:96-134`) | via `engine.analyze` (#3/#4) | yes | yes | destructures result; stores `analysisWindowStartMs ?? null` | persisted in same `putRecord` as classification | per-file try/catch, `errors` counter |
| 6 | Rebuild/migration (`importer.ts:195-206`, `App.tsx:168-192`) | via #3 | yes | yes | `updateRecord(next)` keeps tags/artwork/favourite/loudness/gain | persisted | cancel flag; `res.done && res.errors===0` gate |
| 7 | CLI `scan` / `export` (`main.rs:95-115`) | **no PCM decode** (lofty tags / stored rows) | n/a | n/a | n/a | n/a (core rows carry feature vectors only — LOW-1) | `CoreError` |

Parity was **not** assumed from shared helpers — it was observed live:
CLI vs WASM/worker on identical bytes produce identical results
(mask `0x0021`, fed 969, `window_start_ms` 14 994 — Phase 20 ad-hoc parity
probe, re-confirmed this audit via the persistence probe below).

---

## 5. Metadata propagation audit — VERIFIED

Chain, each link inspected and the end-to-end link probed live:

1. `PspOutcome.window_start_ms` (`lib.rs:235`, set at `:308/:327`).
2. WASM `AnalysisResult.analysis_window_start_ms` (`moodwave-wasm/src/lib.rs:43`,
   filled `:91`), serialized `#[serde(rename_all="camelCase")]` →
   `analysisWindowStartMs` (string table in built `moodwave_wasm_bg.wasm`
   contains `analysisWindowStartMs`).
3. Worker → main thread: whole `result` object posted (`worker.ts`), typed
   `AnalysisResult.analysisWindowStartMs?` (`types.ts`).
4. IndexedDB: `putRecord`/`updateRecord` store the whole record object
   (`library.ts:84-104`, spread — no field whitelist), so the field persists
   and restores via structured clone; `LibraryRecord.analysisWindowStartMs?`
   is additive (no schema/version bump).
5. UI: no consumption beyond the Options about-line diagnostics
   (`Options.tsx:101-102` shows `window seek15-1`); no behavioral/visual
   change elsewhere.

Live probe (transient script, deleted after run; ephemeral browser profile):
imported the 44.1 k fixture → record `analysisWindowStartMs = 14994`,
mask `0x0021`, fed 969; **after page reload** the restored record still
carries `analysisWindowStartMs = 14994`; contract reports
`analysisWindowVersion = "seek15-1"`. → **PERSISTENCE PROBE OK**.

Consistency with the actual PCM window: `window_start_ms` is computed from
the same `resolve_window` result that selects the slice (`lib.rs:308`) —
cannot disagree.

---

## 6. Fingerprint and migration audit — VERIFIED

- Fingerprint (observed live in the migration gate):
  `psp-orig-0.1.0-frozen|f32i16-1|loud2|win-seek15-1`.
- `PSP_ENGINE_VERSION = "psp-orig-0.1.0-frozen"` unchanged (`lib.rs:22`);
  `PCM_CONVERSION_VERSION = "f32i16-1"` (`audio.rs:17`);
  `LOUDNESS_VERSION = 2` (`loudness.rs:17`);
  `ANALYSIS_WINDOW_VERSION = "seek15-1"` (`lib.rs:31`) appears **exactly once**
  in the formula (`types.ts:27`) and in lockstep in both gate scripts
  (`migration.mjs:56`, `migration-h1.mjs:127` — string-identical formulas).
- H-1 architecture preserved (`App.tsx:168-192`): rebuild runs only when
  `stored !== fp`; fingerprint written **only** when `res.done && res.errors === 0`;
  empty library writes fp without rebuild; otherwise warn + retry next boot.
- migration-h1 gate re-run this audit: all six scenarios green (empty lib,
  success, track failure keeps fp stale, retry completes, cancellation keeps
  fp stale, cancellation retry, persistence failure keeps fp stale,
  persistence retry).
- migration gate re-run: stale seeded library reprocessed, fp updated,
  **no reprocess on second boot** (idempotence).
- Missing-scenario review (not added, per scope): (a) app **downgrade**
  (new→old build) — old build computes the old fp, mismatch triggers a
  from-scratch rebuild: safe by construction, untested; (b) two tabs booting
  concurrently during migration — untested; (c) storage-quota failure
  mid-rebuild is covered in spirit by the persistence-failure scenario.

---

## 7. Audio and loudness audit — VERIFIED

- Single decode loop; `gapless(false)` once (§3). No second decode path, no
  resampling or channel conversion before the engine (`Pcm` contract,
  `lib.rs:168-178`).
- `f32_to_i16` pinned (D-12) and unchanged (`audio.rs:337-349`); its unit
  tests pass.
- Loudness: accumulated over the **whole** decoded stream inside the decode
  loop from `sv` (packet + carry), independent of the retention cap
  (`audio.rs:279-290`); carry semantics reproduce the whole-track
  `chunks(ch)` downmix exactly; trailing partial frame handled (`:305-307`).
  `LOUDNESS_VERSION = 2` unchanged. The documented shift (values now measured
  over the raw untrimmed stream, ≤ ~2 300 samples of delay/padding) is
  accurately characterized: it is a coordinate change, not a formula change,
  and is covered by the forced fingerprint rebuild.
- Mono: `mono_unverified` flag preserved (`lib.rs:326`); mono parity tests at
  all four rates pass; synthetic mono differential (§8) behaves identically
  to stereo.
- WP-3 degraded reporting: packet counting untouched (`audio.rs:292-298`);
  decode-degraded gate PASS (6 assertions).
- WP-4 bounded memory: retention cap now offset+prefix; memory-bound gate
  PASS — wasm heap delta 55.1 MB ≤ 100 MB on a 10-min 48 kHz stereo MP3,
  969 chunks, clean report, loudness present.

---

## 8. Classification differential study — VERIFIED (study executed this audit)

Method (read-only, no repo fixtures touched): a throwaway harness
(`/tmp/opencode/diff`, path-deps on the app crates) computed, per file:
**OLD** = frozen engine on `[0, prefix)` from sample 0
(`sensme_orig::analyze_native`, the Phase 16 oracle form) vs
**NEW** = production `analyze_pcm` on the full decoded track.
JSON lines: `/tmp/opencode/diff/real.jsonl`, `/tmp/opencode/diff/synth.jsonl`.

Real sources (the 10 Phase-18B GAP-2b sources, all 44 100 Hz stereo, all
`fed=969`, `window_start_ms=14994`):

| Source | old mask (from 0) | new engine mask | changed |
|---|---|---|---|
| Brains | 0x000e | 0x0926 | yes |
| Grenade | 0x0602 | 0x0006 | yes |
| Matchbox3AM | 0x0600 | 0x0102 | yes |
| Methadone | 0x0021 | 0x09a1 | yes |
| PrayerOfTheRefugee | 0x0021 | 0x0023 | yes |
| R01_WhenImGone | 0x0054 | 0x020c | yes |
| SuddenLife | 0x09a2 | 0x1925 | yes |
| TimesLikeThese | 0x0926 | 0x0021 | yes |
| Trust | 0x0420 | 0x0925 | yes |
| WONDERWALL | 0x0022 | 0x0022 | **no** |

Synthetic stationary fixtures (70 s pink noise, seed 42, `/tmp/opencode/diff-fixtures`,
all `fed=969`): masks **unchanged** at 22 050 / 32 000 / 44 100 / 48 000 Hz,
mono and stereo (0x0101 throughout) — expected: statistically identical
window content; `window_start_ms` correct per rate (14 994 / 14 976 /
14 994 / 15 000).

Repo fixtures: `03 Ghost Of Days Gone By.mp3` (44.1 k stereo, 265 s):
0x0022 → 0x0021 (changed, expected). Short tones (`tone.mp3/wav/flac/m4a/ogg`,
≤ 3 s): masks unchanged, `window_start_ms = 0` — clamp provably preserves
pre-Phase-20 behavior.

Classification of differences:
- **Expected**: all 9 real-music mask changes and the Ghost change — the
  analyzed window intentionally moved 15 s into the track.
- **Unexpected**: none observed.
- **Evidence insufficient**: the frozen 18B evidence captures native *PCM-in*
  alignment (`frac_within_1lsb = 1.0` across all 30 pair records) but **no
  native final classification masks** for these sources, so end-to-end native
  classification parity is not directly provable from existing captures —
  the strongest available evidence remains PCM-in alignment at the offset.
- `1-04 Worthless Words.mp3` (untracked local fixture): undecodable by both
  ffprobe (`sample_rate 0`) and the app (`NoAudioTrack` at probe stage) —
  pre-existing, unrelated to Phase 20 (probe path untouched by the diff);
  finding LOW-2.

---

## 9. Remaining fidelity limitations — status reconciled

| Limitation | Status | Evidence |
|---|---|---|
| Trust frame-573 exception | **unresolved observation**, preserved; no per-track heuristic | `gap2b_results.json` (`raw_lag_frames 660 096` for Trust vs 661 248 for 9 others); doc comment `lib.rs:138-140` |
| ±1 MPEG-frame fidelity bound | accepted, documented | policy §; `lib.rs:139-140` |
| PPSSPP-HLE vs Sony hardware decoder provenance | unestablished (unchanged boundary) | Phase 19 §9.4 |
| Exact native seek API (sceMp3Lib vs byte seek) | unknown; only resulting sample position implemented | 18B report |
| 15 s offset on non-MP3 containers | documented extrapolation (WAV/FLAC/OGG/M4A analyzed with the same offset for app-internal consistency) | policy §; differential §8 short-tone fixtures show clamp only |
| Raw-stream loudness shift | documented, negligible, v2 formula unchanged | §7 |

No historical finding IDs or reports were rewritten.

---

## 10. PSP UI/UX and product integrity — VERIFIED

- No UI redesign: the only UI diff is the Options about-line gaining
  `window seek15-1` diagnostics text (`Options.tsx:101-102`) — additive,
  PSP-styled text line.
- All UI gates re-passed this audit: grid (incl. time-of-day rollover
  selection), marquee, mouse, mobile (tile tap → channel → play),
  mediasession (full transport matrix), normalizer (toggle + persistence),
  metadata (enrichment + artwork), db-blocked, fourc-firefox (import →
  channel → playing). Playback uses HTMLAudioElement — unaffected by the
  decode-side gapless flag.
- Import/rebuild progress flows unchanged (migration gate drives the same
  rebuild card).

---

## 11. Findings by severity

**HIGH / MEDIUM: none.**

| ID | Severity | Finding | Evidence / recommendation |
|---|---|---|---|
| LOW-1 | LOW | Window provenance (`window_start_ms`) is not exposed on the FFI surface or in core storage — feature-vector v2 carries no window field; FFI shells cannot see the seek. | `moodwave-ffi/src/lib.rs:62-79`, `moodwave-core` storage. Not a defect (no current consumer); if a shell needs provenance, add an explicit v3 vector or record field in a scoped phase. |
| LOW-2 | LOW | `fixtures/formats/1-04 Worthless Words.mp3` is undecodable (probe stage) by app and ffprobe; untracked, unreferenced by tests. Pre-existing. | §8. Housekeeping only; do not use as a decode fixture. |
| LOW-3 | LOW | Loudness values shifted by the raw-coordinate change (≤ ~2 300 samples of delay/padding), version kept at 2. | Documented in policy §; accepted; rebuild forced by fp change. |
| INFO-1 | INFO | Trust frame-573 mechanism unresolved; ±1-frame bound accepted. | §9. |
| INFO-2 | INFO | Native final-mask ground truth absent for the 10 sources; classification parity rests on PCM-in alignment. | §8. |
| INFO-3 | INFO | Untested migration edges: app downgrade, concurrent-tab boot. | §6. Safe by construction; optional hardening. |
| INFO-4 | INFO | `PspStream::new` on a directly-constructed empty `Pcm` yields `fed=0` instead of an error; unreachable in production (decode rejects `Empty`). | `audio.rs:317-319`. Defensive note only. |

---

## 12. Recommended next phase

**Phase 22 — Commit & release-harden Phase 20** (subject to authorization):

Scope:
1. Commit the 10 modified files + 2 Phase 20 docs (and decide the fate of the
   3 pre-existing untracked Phase 17B/19 docs) on `main`.
2. Re-run the CI-equivalent gate set on the committed tree (CI runs Rust
   gates; Playwright gates operator-run) and confirm
   `verify_frozen_baseline.py` returns PASS once the tree is clean.
3. Optional, explicitly bounded additions (only if authorized): LOW-1
   provenance exposure decision; INFO-3 migration-edge tests.

Out of scope (do **not** open): Trust frame-573 investigation (needs a new
frozen-repo capture campaign — separate RE phase), decoder-provenance work,
non-MP3 native evidence, any UI change, any fingerprint/version change.

---

## Appendix — commands executed this audit (all non-mutating)

```
git rev-parse/branch/status/diff            # §2
python3 phase15/verify_frozen_baseline.py   # §2 (16/16 frozen matched)
sha256sum (frozen vs vendored, 5 files)     # §2
find frozen -newermt 2026-12-08             # §2 (none)
cargo test --workspace                      # 94 passed, 0 failed
cargo test --manifest-path crates/sensme-orig/Cargo.toml   # 6/6 (pins, surface, NIST)
cargo fmt --check (per-member list)         # clean
cargo clippy --workspace --all-targets -- -D warnings      # 0 errors (pre-existing vendored warnings only)
pnpm wasm && pnpm build                     # wasm-pack + tsc -b + vite OK
node scripts/migration.mjs                  # OK (new fp observed live)
node scripts/migration-h1.mjs               # OK (all scenarios)
node scripts/decode-degraded.mjs            # PASS
MOODWAVE_LONG_MP3=… node scripts/memory-bound.mjs          # PASS (55.1 MB ≤ 100 MB)
node scripts/{normalizer,metadata,db-blocked,grid,marquee,mouse,mediasession,mobile,fourc-firefox}.mjs  # all OK
/tmp/opencode/diff (differential harness)   # §8
transient IndexedDB persistence probe (deleted after run)  # §5 OK
```
