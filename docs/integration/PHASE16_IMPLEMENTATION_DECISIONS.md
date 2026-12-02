# Phase 16 — Implementation Decisions

**Status:** all decisions resolved. D-8, D-9 and the legacy-scope question were
confirmed by the operator on 2026-12-02 (see §14, §15). No open blockers remain;
implementation may proceed through the checkpoint sequence in §16.

**Method:** every decision below is grounded in direct inspection of the frozen
engine source (`/home/bruno/projects/decomps/sensme_channels/sensme-orig`), the
Phase 14 release manifest, the Phase 15 deliverables, and the current
application source (`/home/bruno/projects/sensme`). No decision is asserted
without a cited source. Provenance tags follow the frozen API contract:
**[N]** native-proven, **[V]** validated vs captures, **[I]** inferred from
source, **[U]** unvalidated.

---

## 0. Frozen baseline verification (Gate A precursor)

Recomputed 2026-12-02 against `release/release_manifest.json` +
`release/production_inventory.json`:

| File | sha256 | Match |
|---|---|---|
| `sensme-orig/src/lib.rs` | `2145292f9f49e2ac0d4ffe33b1cf3fd78c70e66cc63efff461b67d312c52599a` | ✅ |
| `sensme-orig/src/tables.rs` | `f6a23351f895df4efcef8d4865d6e7645894cd3058ef136dd079362c586e49d6` | ✅ |
| `sensme-orig/src/tables_resample.rs` | `fc65f4c26a659c7a78fe883e9973fe09c874ca699c8720fe24240afac6f5326d` | ✅ |
| `sensme-orig/Cargo.toml` | `d22993b07220c07b99b70340851c07f32f887b84281b215eb3d7e04af32880c4` | ✅ |
| `sensme-orig/Cargo.lock` | `ecbb549a9d4396057d7aac2add0363ba2468626a2413a13d7168a55c795f4f5a` | ✅ |

The five files above are the **complete production inventory** (the only
consumable surface). Tests, examples, captures, Python oracles, EBOOT binaries
are research material and are **not** vendored.

Self-contained engine suite re-run from a throwaway copy (frozen repo left
untouched): **19/19 tests pass** (3 lib + 11 native_dsp + 2 query_gate +
3 selection), matching the Phase 14 baseline. The 219 golden vectors and 96
capture fingerprints are corpus-level validators that live in the frozen repo
(`release/run_release.py` against `phase12/baseline_manifest.json` +
`phase9/capture_manifest.json`) and stay there (L1 regression).

Toolchain confirmed: `rustc 1.100.0`, `wasm32-unknown-unknown` installed,
`wasm-pack 0.15.1`, node 26, pnpm 9.15.9.

---

## 1. D-1 — Vendor the frozen production inventory (RESOLVED)

Copy the five files verbatim into `crates/sensme-orig/` (workspace member via
`crates/*`). Add:
- `crates/sensme-orig/VENDORED.md` — release ID, source path, freeze rule.
- An integrity test (`crates/sensme-orig/tests/integrity.rs`) that re-hashes
  the five vendored files against the Phase 14 pins above and fails on drift.
- A compile-time public-surface check so accidental edits are caught.

The vendored `Cargo.toml`/`Cargo.lock` are kept byte-identical (freeze). The
`libm` dependency (declared, unused in `src/`) and the `std::env::var` debug
logging are left verbatim — changing them violates the freeze (F-7).

No cross-repo `path =` dependency (frozen repo is not a git repo; breaks CI).

## 2. D-2 — WASM boundary: wasm-bindgen + thin adapter crate (RESOLVED)

New pure-Rust adapter crate `crates/moodwave-psp-orig` (no wasm deps) holds all
integration logic. `moodwave-wasm` re-exposes `psp_analyze_and_classify(label,
bytes)` with an **unchanged JS signature** so `worker.ts`/`engine.ts`/UI are
untouched. `Session.mem`, `debug_*`, `set_*`, and table internals never cross
the boundary. Panics are contained with the existing `catch_unwind` +
`console_error_panic_hook` pattern.

## 3. D-3 — PCM contract: original-rate interleaved i16, no pre-processing (RESOLVED)

New decode entry `moodwave_audio::load_pcm_bytes(label, bytes) -> Pcm {
sample_rate, channels, samples: Vec<i16> }`:
- symphonia decode → interleaved i16 at the **original** decoded rate and
  channel count. **No downmix, no resample, no normalization.**
- Codecs emitting native S16 (FLAC-16, WAV-S16): samples taken bit-exact from
  `SampleBuffer::samples::<i16>()`. Codecs emitting f32 (MP3, AAC, Vorbis):
  the pinned f32→i16 conversion (§7) applies.
- The old `load_mono_bytes` (mono downmix + rubato 44.1k) is removed from the
  analysis path; double-resampling becomes structurally impossible.

## 4. D-4 — Streaming exposure: whole-track default + chunk-batched streaming (RESOLVED)

Adapter exposes `analyze_pcm(&Pcm) -> Result<PspOutcome, PspError>` (whole
track) and `PspStream` (opaque handle retaining `Session` + `NativeChain`;
`push_chunks(n)`, `finish()`). Streaming and whole-track results are
bit-identical because the frozen path is pure integer arithmetic (API contract
§10) and the same `Session`/`NativeChain` pair is used. Decode is always
whole-track (NativeChain needs full PCM); only Session feeding is chunked.
**L3 test:** streaming-with-any-split == whole-track, bit-for-bit.

## 5. D-5 — Mask mapping: category IDs via record_query, DB-bit mask stored verbatim (RESOLVED — fixes the latent bug)

The frozen `channel_mask()` returns **PSP DB-column bits** (`CATEGORY_TO_BIT`:
bit0 morning, bit1 daytime, bit2 twilight, bit3 night, bit4 midnight, bit5
active, bit6 slow, bit7 sad, bit8 happy, bit9 ballad, bit10 jazz, bit11 dance,
bit12 rock). The current `moodwave-wasm::psp_classification` reads
`mask >> cat & 1` with `cat` in `CATEGORY_NAMES` order (category-ID bits) —
**mis-maps native masks** (F-1).

Fix by construction:
- Store the frozen DB-bit mask **verbatim** in the v2 feature vector
  (`values[20]`).
- Derive app channel scores from `record_query(2)` (IDs 0–4) +
  `record_query(3)` (IDs 5–12) category IDs via `PSP_TO_CORE`.

Authoritative mapping (verified against `moodwave-core::Channel::ALL` and the
frozen `CATEGORY_TO_BIT`):

| PSP category (CATEGORY_NAMES order) | DB bit | core channel (PSP_TO_CORE) |
|---|---|---|
| 0 jazz | 10 | lounge (4) |
| 1 midnight | 4 | midnight (12) |
| 2 morning | 0 | morning (8) |
| 3 night | 3 | night (11) |
| 4 daytime | 1 | daytime (9) |
| 5 active | 5 | energetic (0) |
| 6 slow | 6 | relax (1) |
| 7 happy | 8 | upbeat (2) |
| 8 rock | 12 | extreme (7) |
| 9 twilight | 2 | evening (10) |
| 10 sad | 7 | emotional (5) |
| 11 ballad | 9 | mellow (3) |
| 12 dance | 11 | dance (6) |

`PSP_TO_CORE = [4,12,8,11,9,0,1,2,7,10,5,3,6]` (unchanged). Exhaustive tests:
every individual DB bit, every core channel, multi-bit masks, empty mask,
unknown bits, and category-ID→score round-trip.

## 6. D-6 — Version pin and re-analysis (RESOLVED)

- `algorithm_version` / `weights_version` pin → **`psp-orig-0.1.0-frozen`**
  (was `psp-1.0.0`).
- Boot compares the pin to each record's `classification.channels.weights_version`;
  old `psp-1.0.0` records are **re-analyzed** (old vectors are not re-mappable:
  different DSP). `rebuildLibrary()` is the migration vehicle.
- IndexedDB bumped **version 1 → 2**, additive optional fields only; **no new
  store/database**. Old records keep working with `undefined` new fields until
  re-analyzed.

## 7. D-12 — f32 → i16 conversion (RESOLVED, pinned)

Pinned formula (recorded as `PCM_CONVERSION_VERSION = "f32i16-1"`):

```
i16 = clamp(round_ties_away(f * 32767.0), -32768, 32767)
```

- **Scale:** ×32767 (maps [-1,1] → [-32767,32767]; never reaches -32768).
- **Rounding:** round half away from zero (`f32::round`), NOT ties-to-even.
- **Clamping:** to i16 range after rounding.
- **Full-scale:** f=+1.0 → +32767; f=-1.0 → -32767.
- **NaN → 0; +Inf → +32767; -Inf → -32767** (explicit, not a language cast).
- Native-S16 codecs bypass this path (bit-exact i16 read).
- Deterministic test vectors pin every case above. Never changed silently
  (version bump required).

Decoder provenance caveat retained: host-decoded PCM ≠ PSP-hardware PCM
(COMPATIBILITY §5); the engine is bit-exact *given* the PCM.

## 8. D-13 — Loudness / metadata versioning (RESOLVED)

- Loudness measured on the **new interleaved PCM** with a measurement-only
  downmix (mean L/R) — never fed to the engine.
- `LOUDNESS_VERSION` bumped (measurement input changed). Playback normalizer
  gain remains a pure function of loudness.
- Old loudness values are not mixed with new; the version pin + re-analysis
  handles the transition.

## 9. D-10 — Unsupported sample rates (RESOLVED)

Frozen `native_rate_index` accepts only {22050, 32000, 44100, 48000}; others →
`None` → `analyze_native` returns 0 **[N][V]**.

Production policy: **reject with typed error `UnsupportedRate(rate)`** for
16000, 24000, 96000, 8000, 88200, etc. No silent resampling (would break the
bit-exact claim). The error names the offending rate and surfaces as a
per-track error state. Host-resample-to-supported-rate is documented and
**rejected for v1**.

## 10. D-11 — Mono input (RESOLVED as experimental/unverified)

Frozen mono path (`s<<14`) is implemented but **GAP-6 NOT_EXERCISED** (the
game ignores mono MP3s; no native capture) **[U]**.

Production policy: **accept mono through the engine but label it
`analysisChannels == 1` + a GAP-6 `monoUnverified` flag** in the record and
reports. No claim of native mono parity. Stereo is the validated path.

## 11. D-7 — Worker model (RESOLVED)

Keep the existing single module worker. Add `progress` and `cancel` messages;
cancellation via a per-track generation token checked between chunk batches
(no SharedArrayBuffer, no wasm-thread termination). One track at a time in v1.
No duplicate decode (bytes stored once; analysis once per (track, engine
version)).

## 12. D-14 — Legacy retirement (RESOLVED — full removal)

Per the Phase 16 mission, `moodwave-psp` and every exclusively-legacy component
are **removed** after Gates A–E pass (not kept behind a flag). See §15 for the
removal inventory and the shared-code carve-outs.

## 13. D-15 — Decoder provenance disclosure (RESOLVED)

Every PSP-faithfulness claim (UI/reports) is scoped to "engine bit-exact on
host-decoded PCM." PPSSPP HLE capture provenance and the absence of Sony
hardware decoder equivalence are stated wherever PSP comparison appears.

---

## 14. PRODUCT DECISIONS (operator-confirmed 2026-12-02)

### D-8 — Analysis-window policy — RESOLVED: 969-chunk window from track start

**Evidence (source-verified):**
- Every native capture is exactly **969 chunks** (18/18 `phase9/prepared_*`
  metas read: `nchunks 969`; 32k/48k/22k-stereo captures likewise 969). The
  native app analyzed a fixed ~45 s window (969 × 1024 words @ 22050 Hz).
- The frozen crate analyzes **all PCM it is given** (`analyze_native` feeds
  every full 1024-word chunk; `NativeChain::next_chunk` stops at a partial
  tail). It does **not** implement the native seek.
- The number of chunks fed **materially changes the mask**: pair accumulators
  grow per chunk, `runs` increments per classifier run, and `query_gate` /
  `slot_gate` / `emit_categories*` all divide by `n = runs − 4`. Whole-track
  (e.g. ~3876 chunks for 3 min) yields a very different `runs` than the native
  969, so whole-track ≠ native-window behavior.

**Decision (Option B):**
- The adapter drives `NativeChain` + `Session` itself (it does **not** call
  `analyze_native`, which has no cap) and feeds at most **969 output chunks**
  via `next_chunk()`, then `record_open_backfill` + `channel_mask`. For tracks
  shorter than the window, feed all available full chunks (native parity).
- The adapter does **not** replicate the legacy `first_content_chunk`
  leading-silence skip: the frozen crate has no seek, so feeding starts at the
  track start (faithful to the frozen engine).
- To bound memory on long tracks, slice the **input** PCM to a prefix that
  provably yields ≥969 output chunks before `NativeChain::new`; the resampler
  is causal and chunk-synchronous, so the first 969 output chunks are identical
  to running on the full track. **L3 test:** prefix-sliced feeding == full-chain
  feeding for the first 969 chunks, bit-for-bit.
- Record `analysisWindow = { chunks: <fed>, lengthMs }` per analysis.

**Known limitation (stated, not claimed away):** the native app used a **stored
seek position** the frozen crate does not implement. Option B reproduces the
native **window size** (the dimension that drives runs/gates) but **not the seek
offset**. Neither whole-track nor first-969-chunks is guaranteed to match the
MUSICDB physical-PSP ground truth on every track; the seek is a genuine fidelity
gap. A leading-silence seek heuristic is **rejected** as inventing native
behavior.

### D-9 — Gate-block fallback — RESOLVED: keep a fallback, corrected DB-bit layout

**Evidence:** when the query gate blocks, `record_query` returns empty and
`channel_mask()` returns **0** (native leaves the mask empty) **[N][V]**. The
current app forces ≥1 channel via `moodwave_psp::fallback_mask` (a product
heuristic that emits **category-ID bits** `1 << cat`).

**Decision:** keep a fallback (operator choice), but **fix the bit layout**.
- The adapter reimplements the fallback from frozen primitives: argmin over the
  20 pair accumulators (`Session::debug_pairs()`) restricted to slots with
  `SLOT_CAT[s] >= 0`, then map the winning category to a **DB-column bit** via
  `CATEGORY_TO_BIT[cat]` (not `1 << cat`). This is the same selection heuristic
  as the legacy `fallback_mask`, corrected to the DB-bit layout the rest of the
  pipeline now uses.
- Applied **only** when the faithful engine mask is 0. The result is recorded
  with a `fallbackApplied: true` flag in the v2 feature vector so the product
  heuristic is distinguishable from a native channel assignment.
- **Disclosure:** this is a **product heuristic, not native behavior** — the real
  PSP leaves gate-blocked tracks with no channel. The faithful-empty alternative
  was considered and rejected by the operator; the flag + docs preserve honesty
  about the divergence.

---

## 15. Legacy removal inventory (operator-confirmed scope: PSP **and** v1 pipeline)

The operator confirmed Phase 16 removes **both** the PSP classifier
(`moodwave-psp`) **and** the v1 tone-axis pipeline (`moodwave-classify` +
`analyze_and_classify`/`analyze_bytes`/`classify_features` + `load_mono*` + the
v1 feature DSP). All four `moodwave-psp` consumers (`moodwave-wasm`,
`moodwave-cli`, `moodwave-ffi`, `moodwave-bench`) are rewired to the new engine.
Removal is executed **only after Gates A–E pass**; until then the legacy code
stays so the workspace builds green during the additive phase.

Remove (exclusively legacy):
- `crates/moodwave-psp/` — entire crate (FFT-512 `model.rs` + FFT-1024
  `model2.rs`, `analyze_f32`/`analyze_f32_v2`, `fallback_mask`, `channel_mask`,
  `CATEGORY_TO_BIT`, `resample_to_22050`, `analyze_full`).
- `crates/moodwave-classify/` — entire crate (12 tone-axis v1 classifier).
- `moodwave-wasm`: `analyze_bytes`, `classify_features`, `analyze_and_classify`
  exports; the old `psp_classification` `mask >> cat & 1` logic + `fallback_mask`
  usage; `PSP_ALGORITHM_VERSION` (`psp-1.0.0`); v1 fields in `contract_meta`
  (`algorithmVersion`, `featureVectorVersion`, `axisWeightsVersion`,
  `channelWeightsVersion`, `featureNames`, `toneAxes`).
- `moodwave-audio`: `load_mono`, `load_mono_bytes`, `downmix_mono`, `resample`
  (rubato), and the v1 feature DSP (`features.rs`, `chroma.rs`, `mfcc.rs`,
  `onset*.rs`, `hpss.rs`) once no consumer remains.
- Worker `psp === false` legacy branch (the `analyze_and_classify` path).
- Legacy classifier-specific tests/fixtures tied to `moodwave-psp` /
  `moodwave-classify` / the v1 feature path.

Rewire to the new engine (`moodwave-psp-orig` + `load_pcm_bytes`):
- `moodwave-cli` `psp-analyze` command (was `moodwave_psp::analyze_f32`).
- `moodwave-ffi` (UniFFI) analysis surface — expose the PSP engine only.
- `moodwave-bench` — drop v1 feature/classify metrics; bench the PSP engine.

Preserve (shared, refactor not delete):
- `moodwave-core` Channel model, SQLite storage, lofty scan, `TONE_AXES` type
  (kept as a model even though the v1 classifier that filled it is removed;
  `Classification.axes` stays in the contract shape, filled empty for PSP).
- `moodwave-audio` symphonia decode core + `loudness` (measurement-only
  downmix) — reused by the new `load_pcm_bytes` entry.
- All UI, playback, PWA, Media Session, Three.js — untouched.

**Contract note:** `Classification.axes` (12 tone axes) remains in the shared
contract shape for UI stability, but with the v1 classifier removed the PSP
engine fills it empty (all-zero, `weights_version` = the PSP pin). The UI reads
channel scores, not axes, so this is UI-inert.

---

## 16. Proposed implementation sequence (checkpoints)

1. **Vendor + integrity** — `crates/sensme-orig` (5 files) + `VENDORED.md` +
   hash/public-surface tests. Gate A.
2. **Adapter core** — `crates/moodwave-psp-orig`: `Pcm`, `PspError`,
   `analyze_pcm`, `PspStream`, `channel_scores` (PSP_TO_CORE), window policy,
   f32→i16, rate/channel gate. Gate C.
3. **Parity + mask mapping** — adapter reproduces frozen `analyze_native`
   masks; exhaustive mask-mapping tests. Gate B/C.
4. **Decode entry** — `load_pcm_bytes` (PCM-preserving) + decoder tests. Gate D.
5. **WASM bridge** — rewire `psp_analyze_and_classify` to the adapter;
   `contract_meta` version pins. Build wasm target.
6. **Worker** — progress/cancel; streaming feeding; generation-token cancel.
7. **IndexedDB migration** — version 2 additive fields; boot version check;
   `rebuildLibrary()` re-analysis. Gate E.
8. **Full app validation** — Playwright gates + UI regression. Gate E.
9. **Legacy removal** — §15 inventory; search for residual references. Gate F.
10. **Final regression + report** — `PHASE16_IMPLEMENTATION_REPORT.md`.

---

## 17. Resolution log (all blockers cleared 2026-12-02)

1. **D-8** → **969-chunk window from track start** (Option B). No seek.
2. **D-9** → **keep a fallback**, corrected to DB-column-bit layout, flagged
   `fallbackApplied` and disclosed as a non-native product heuristic.
3. **Scope** → remove **both** the PSP classifier and the v1 tone-axis pipeline;
   rewire `moodwave-cli`/`ffi`/`bench` to the new engine.

All decisions (§§1–15) are resolved. Implementation proceeds through the §16
checkpoint sequence. Each checkpoint is verified (build + tests) before the next;
legacy removal (§15) is the last step, gated on Gates A–E passing.

**Completion (2026-12-02):** all §16 checkpoints 1–10 are complete. Gates A–F
pass (vendored-hash integrity, adapter parity + mask mapping, PCM decode entry,
IndexedDB v1→v2 migration + boot reprocess, full Playwright suite incl. a new
migration gate, and legacy removal with a green workspace). The frozen
`sensme-orig` engine is the only production classifier; `moodwave-psp`,
`moodwave-classify`, and `moodwave-bench` are deleted. See
`PHASE16_IMPLEMENTATION_REPORT.md` for the full evidence.
