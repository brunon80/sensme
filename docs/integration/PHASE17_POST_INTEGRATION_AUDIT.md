# Phase 17 — Post-Integration Audit (frozen PSP engine)

Date: 2026-12-02
Auditor: OpenCode agent (read-only audit; no production code modified)
Scope: Phase 16 integration of the frozen `sensme-orig` engine into Moodwave.
App repo: `/home/bruno/projects/sensme` @ `8cce13a` (audit baseline).
Frozen repo: `/home/bruno/projects/decomps/sensme_channels` (read-only).

Evidence labels used throughout: **[VF]** verified fact (direct inspection),
**[TR]** test result (command executed here), **[IN]** inference,
**[UA]** unverified assumption.

---

## 1. Git checkpoint and remote verification

- Branch `main`, remote `origin git@github.com:brunon80/sensme.git`. **[VF]**
- Phase 16 was **not** committed at audit start. Full diff reviewed
  (51 files changed, +493/−6786, plus new crates `sensme-orig`,
  `moodwave-psp-orig`, `docs/integration/`, `phase15/`,
  `apps/web/scripts/migration.mjs`). No secrets, build artifacts, or local
  config found in the staged set (`pkg/`, `target/`, `node_modules/`,
  `dist/` are gitignored). **[VF]**
- Pre-commit checks executed here: `cargo test --workspace` exit 0;
  `wasm-pack build` (via `pnpm --dir apps/web wasm`) exit 0;
  `pnpm --dir apps/web build` (tsc + vite) exit 0. **[TR]**
- Commit created: `8cce13a` `feat(sensme): replace legacy classifier with
  frozen PSP engine`. Pushed to `origin/main`.
  `git ls-remote origin main` → `8cce13a9d5f33ea2f2e5c043853048f04986b8c5`
  (matches local HEAD). **[TR]**
- Note: CI was **already red before Phase 16** (run 46195797202, 2026-11-28,
  failed `cargo fmt --check` in `moodwave-cli`). Phase 16 did not create the
  first CI failure, but see Finding C-1 — it made parts of it unfixable by
  reformatting. **[TR]**

Checkpoint prerequisite: **complete** (committed + pushed + remote verified).

---

## 2. Audit A — Frozen engine integrity

- Recomputed SHA-256 of all five vendored files in `crates/sensme-orig/`:
  all match the Phase 14 pins (`d22993b0…`, `ecbb549a…`, `2145292f…`,
  `f6a23351…`, `fc65f4c2…`) and the frozen repo's `release/release_manifest.json`
  `source_hashes`. **[TR]**
- `cmp` byte-diff vendored files vs frozen repo `sensme-orig/`: 5/5 identical. **[TR]**
- `python3 phase15/verify_frozen_baseline.py`: 16/16 frozen files match the
  release manifest, verdict **PASS**; frozen repo unchanged. **[TR]**
- `crates/sensme-orig/tests/integrity.rs` inspection: **[VF]**
  - covers all 5 pinned files (`PINS` array);
  - pure-std SHA-256 self-validated against the correct NIST vectors for
    `""` (`e3b0c442…b855`) and `"abc"` (`ba7816bf…15ad`) — digests verified
    correct by inspection;
  - compile-time public-surface gate references every symbol the adapter
    depends on (`analyze_native`, `native_rate_index`, `native_downmix`,
    `categories_to_mask`, `CATEGORY_TO_BIT`, `NativeChain`, `Session` methods,
    `SLOT_CAT`/`SLOT_KIND`) with exact signatures.
- No production code forks or edits frozen logic: the only consumer is the
  adapter (`moodwave-psp-orig`), which never touches `Session.mem` or tables
  directly (uses `debug_pairs`/`debug_state` read APIs only). **[VF]**
- The unused `libm` dependency warning comes solely from the hash-pinned
  `sensme-orig/Cargo.toml`; it is isolated and harmless. Not modified (pin). **[TR/VF]**
- Caveat **[IN]**: the pins live inside the test itself; a malicious/accidental
  edit of *both* file and pin would pass. The external anchor is the frozen
  repo manifest, re-verified above; consider recording the manifest hash in CI.

**Audit A verdict: PASS.**

---

## 3. Audit B — Native classification semantics (adapter)

### Analysis window (D-8)

- `MAX_CHUNKS = 969` enforced in `PspStream::push` (`self.fed < MAX_CHUNKS`);
  `analyze_pcm` drives the same loop, so the cap applies to both paths. **[VF]**
- Short tracks: every full 1024-word chunk is fed; a partial tail is dropped
  (`NativeChain::next_chunk` returns `None` when < 1024 words remain — the
  frozen driver behaves identically). No padding. **[VF]**
- Long tracks: feeding stops exactly at 969; `window_caps_at_max_chunks`
  (60 s @ 44.1 kHz) asserts `fed_chunks == 969`. No extra chunks processed. **[VF/TR]**
- Boundary documentation: adapter module docs + `PspOutcome.window_ms`. **[VF]**
- Provenance of the 969 number: the frozen repo's capture matrices
  (`phase10/implementation_matrix.json`, `phase12/unified_implementation_matrix.json`,
  `phase12c/*` diffs) all reference 969-chunk captures. **[TR]** (grep in frozen repo)

### Streaming parity

- Structural parity **[VF]**: `analyze_pcm` literally drives `PspStream`
  (`push(usize::MAX)`); whole and streaming are the same code path. The frozen
  path is pure integer arithmetic, so batch size cannot affect results.
- Tests: `streaming_equals_whole_track` (44.1 kHz, 3 s, batch 7) and
  `short_clip_matches_analyze_native` (44.1 kHz, 2 s) assert mask, pairs,
  runs, chunks, fed_chunks equality. **[TR]** (pass)
- **Coverage gap [Finding M-4]**: parity tests use one sample rate (44 100)
  and one fixture family. No parity test at 22 050/32 000/48 000, none
  straddling the 969 boundary with a non-trivial batch size, none for
  cancellation (dropping a `PspStream` mid-feed — trivially safe since all
  state is stream-local, but untested). Risk assessed **low** by construction
  **[IN]**, but the audit rule ("one fixture is not general proof") applies.
- Cancellation/early termination: dropping `PspStream` leaves no global state;
  the worker never shares a `Session` across tracks. **[VF]**

### Gate-block fallback (D-9)

- `fallback_mask_db` selects argmin over slots with `SLOT_CAT >= 0` and emits
  `CATEGORY_TO_BIT[cat]` — the **DB-column-bit** layout, matching the frozen
  `result_to_channel_mask` semantics (frozen `CATEGORY_TO_BIT` inspected:
  jazz 0x400 … dance 0x800, matches the documented table). **[VF]**
- Applied **only** when `engine_mask == 0`; result flagged
  `fallback_applied: true`; `engine_mask` preserved separately. No legacy
  heuristic reachable. **[VF]**
- Test `fallback_emits_db_bit_not_category_bit` asserts DB bit 0x002 and
  `!= 1 << 4`. **[TR]** (pass)
- Disclosure: fallback is a product heuristic (real PSP leaves the track
  unchanneled) — documented in the adapter docstring and the Phase 16 report. **[VF]**

### Channel mapping

- `channel_scores` reads DB-column bits via `CATEGORY_TO_BIT` and maps through
  `PSP_TO_CORE` (13-entry permutation, verified by inspection and by the wasm
  permutation test). **[VF/TR]**
- Tests cover: every single bit → its core channel (exhaustive 13), full mask
  → all 13 channels, empty mask → all zero, unknown high bits (≥ bit 13)
  ignored, category-ID round-trip through `categories_to_mask`. **[TR]** (pass)
- No `mask >> cat & 1` category-ID-bit interpretation remains anywhere in
  production code (grep). **[TR]**

**Audit B verdict: semantics correct; one test-coverage gap (M-4).**

---

## 4. Audit C — PCM and decoder integrity

- `load_pcm` / `load_pcm_bytes` → `decode_pcm_reader`: decode via symphonia to
  interleaved f32, then pinned `f32_to_i16`. Rate taken from the track's
  codec params; channel count from `decoded.num_planes()`. **[VF]**
- **`num_planes()` as channel count is correct for symphonia 0.6**: 0.6
  AudioBuffers are fully planar — one plane per channel for
  Positioned/Discrete layouts (verified against symphonia-core 0.6.1 source
  docs). The pre-0.6 single-plane-for->2ch behavior does not apply. **[VF]**
  (Ambisonic/Custom layouts would differ — not producible by the enabled
  codecs. **[IN]**)
- No mono downmix, no resample, no normalization before the engine:
  `decode_pcm_reader` returns original rate/channels; the only downmix in the
  production path is inside the frozen engine (`native_downmix`) or the
  measurement-only loudness downmix in the wasm bridge (never fed to the
  engine). No 44.1 kHz resampling exists anywhere in the app crates
  (`resample`/`rubato` removed from the workspace; `Cargo.lock` clean). **[VF/TR]**
- Rate/channel gates: unsupported rates (outside {22050, 32000, 44100, 48000})
  → typed `PspError::UnsupportedRate`; channels ∉ {1,2} →
  `UnsupportedChannels`. The frozen engine's silent `0` return for bad rates
  is never surfaced as a "successful" classification. **[VF]**
- f32→i16 (D-12): pinned `clamp(round(f*32767))`, NaN→0, +Inf→32767,
  −Inf→−32768, half-away-from-zero rounding; pinned vectors tested
  (`f32_to_i16_pinned_vectors`). Version `f32i16-1` in the fingerprint. **[TR]**
- Partial frames: symphonia's interleaved copy always yields whole frames;
  `load_pcm_bytes_stereo_is_interleaved` asserts `len % channels == 0`. **[TR]**
- **Decoder error policy [Finding M-6]**: `Err(Error::DecodeError(_)) =>
  continue` silently skips corrupt packets; a heavily damaged file can still
  produce a "successful" classification from the surviving fragments. No
  error/partial flag is recorded. **[VF]**
- Decoder strategy is consistent across platforms: one `moodwave-audio` crate,
  symphonia `features = ["all"]`, used by wasm, CLI, and FFI alike. **[VF]**
- PPSSPP HLE provenance limitation retained (Phase 16 report; no claim of
  physical-PSP equivalence). **[VF]**

**Audit C verdict: contract holds; two Medium findings (M-5 memory, M-6 error policy).**

---

## 5. Audit D — IndexedDB migration reliability (high priority)

Implementation: DB v1→v2 additive upgrade adds `meta` store
(`library.ts`); boot compares `engineFingerprint`
(`psp-orig-0.1.0-frozen|f32i16-1|loud2`) against the stored row and runs
`rebuildLibrary()` on mismatch (`App.tsx` boot effect); manual rebuild from
Options. **[VF]**

### Atomicity and completion

- Crash **mid-rebuild**: the fingerprint is written only *after* the rebuild
  loop, so a crash leaves the old (or absent) fingerprint → next boot
  re-runs the migration; already-updated records are re-processed
  idempotently (same engine, same bytes, deterministic). **[VF/IN — safe]**
- **Finding H-1 (High): the fingerprint is recorded prematurely on the
  cancel and error paths.** `App.tsx` boot block calls
  `setEngineFingerprint(fp)` unconditionally after `rebuildLibrary` —
  `rebuildLibrary` returns early on `shouldCancel()` and counts per-track
  failures without propagating them. The manual rebuild path (App.tsx ~368)
  does the same. Consequences:
  - a user-cancelled boot migration marks a partially stale library as
    fully migrated; remaining records keep legacy classifications and v1
    loudness **forever** (boot will never retry);
  - tracks that failed (e.g. transient decode error) are never retried;
  - the library silently mixes engine generations with no per-record signal
    surfaced in the UI (per-record `algorithm_version`/`weights_version`
    exist in the data but are not consulted at read time).
  Reproduction **[IN — code path, not executed]**: start boot migration on a
  stale library, press cancel, reload → no reprocess, stale records remain.
  The migration gate (`migration.mjs`) exercises only the happy path +
  idempotency; it does not cover cancel or error. **[VF]**
- Idempotency on success: verified by the migration gate (second reload does
  not reprocess; record byte-identical). **[TR]**

### Concurrency

- **Finding M-3 (Medium): no `req.onblocked` handler in `openDb`.** If another
  tab holds a v1 connection, the v2 upgrade blocks indefinitely and the cached
  `dbPromise` never settles → app boot hangs silently. **[VF]**
- Two tabs on v2 with a stale fingerprint can run overlapping rebuilds. No
  lock exists. Impact assessed **low [IN]**: results are deterministic and
  per-record `put` is last-write-wins with identical values — wasteful, not
  corrupting. **[VF]** (code inspection)

### Existing data

- Track identities stable: rebuild reuses `rec.id` and spreads the existing
  record; playback/user metadata (favourite, blocked, tags, artwork,
  enrichment) preserved. **[VF]**
- Old classifications are not *presented* as new-engine results during boot
  (boot awaits the rebuild before landing the UI). **[VF]**
- Loudness v1/v2 mixing: only possible via H-1 (cancelled/errored rebuild);
  no per-record loudness version marker exists. **[VF]**
- Failed-track retry: no per-track retry; only a full rebuild. **[VF]** (Low, L-5)
- `putRecord` writes `tracks` and `audio` in two separate transactions: a
  crash between them orphans a record (rebuild then counts it as an error).
  Pre-existing v1 behavior, not introduced by Phase 16. **[VF]** (Informational)

### Recovery

- No explicit migration state or progress checkpoint exists; recovery is
  "full re-run driven by the fingerprint". Adequate for crashes, **broken by
  H-1** for cancels/errors. Minimal correction (for the fix phase): have
  `rebuildLibrary` report `cancelled` and `errors`, and write the fingerprint
  only when `!cancelled && errors === 0`.

**Audit D verdict: happy path solid; H-1 is the most consequential
application-level finding.**

---

## 6. Audit E — Complete legacy removal

Repo-wide grep over Rust, TS/JS, manifests, lockfiles, scripts, CI, fixtures:

| Reference | Where | Classification |
|---|---|---|
| `moodwave-psp` / `moodwave-classify` / `moodwave-bench` | no hits in crates/apps/contracts/scripts/CI (only `moodwave-psp-orig`/`moodwave_psp_orig`) | removed **[TR]** |
| `rustfft` in `Cargo.lock` | transitive dep of `symphonia-core` (verified reverse-dependency) | 5 harmless dependency **[VF]** |
| `rubato` | absent from `Cargo.lock` | removed **[TR]** |
| `load_mono`, `downmix_mono`, `resample`, FFT-512 DSP modules (`features/chroma/mfcc/onset/spectral/stft/tempo/hpss`) | no hits outside frozen crate | removed **[TR]** |
| `psp === false` / legacy worker branch | no hits | removed **[TR]** |
| CLI commands | only `PspAnalyze`, `Scan`, `Export` | removed **[VF]** |
| FFI surface | only `analyze_and_classify` (frozen engine) | removed **[VF]** |
| `ToneAxes` type in `moodwave-core`/contracts/storage | model/storage type; axes always zero-filled by the bridge | 5 compatibility reference (not a classifier path) **[VF]** |
| `analyze` / `resample_to_22050` / `analyze_mono_22050` inside `sensme-orig/src/lib.rs` | dead code inside the hash-pinned crate; zero external callers (grep) | 4 dead code, unremovable without breaking the pin **[VF]** |
| `fixtures/golden_v1.json` | zero references anywhere | 4 dead file (L-2) **[TR]** |
| `docs/ARCHITECTURE.md`, `BENCH_FINDINGS.md`, `BENCHMARK_FORMAT.md`, `ROADMAP.md`, `docs/integration/*` | historical mentions | 3 documentation/history — retained per audit rules **[VF]** |

**Objective met: no old production classifier can execute.** The only
reachable classification path is `moodwave-psp-orig` → `sensme-orig`
native chain (wasm, CLI, FFI all verified). **[VF/TR]**

---

## 7. Audit F — WASM and worker lifecycle

- WASM exports: `psp_analyze_and_classify`, `contract_meta` (+ panic hook).
  No other analyzer export; no legacy export reachable. **[VF]**
- `contract_meta` reports `pspAlgorithmVersion`, `pcmConversionVersion`,
  `loudnessVersion`, channel ids — matches the TS `ContractMeta` interface and
  feeds the fingerprint exactly as documented. **[VF]**
- Feature-vector v2 layout (28 values) documented in the Rust docstring and
  asserted by `psp_feature_vector_layout_v2`; JS consumes it opaquely
  (classification stored separately), so no JS-side layout duplication to drift. **[VF/TR]**
- Worker: single request/response protocol keyed by id; errors posted per-id
  and rejected on the main thread; Rust panics caught via `catch_unwind` and
  converted to `JsError`. **[VF]**
- No stale engine state between tracks: `Session`/`NativeChain` are locals of
  `analyze_pcm`, dropped per call; the wasm instance retains no analysis state. **[VF]**
- Cancellation: between-track only (importer `shouldCancel`); an in-flight
  wasm analysis always completes and is stored. Reliable, though not
  mid-track (see H-1 for the consequence on the boot migration). **[VF]**
- Progress reporting: per-track done/total/errors through the importer to the
  PSP rebuild card; consistent across boot and manual rebuild. **[VF]**
- Worker termination: the worker is never terminated; no persistent migration
  state lives in it, so termination cannot corrupt migration state. **[VF]**
- **Finding M-5 (Medium): memory scaling.** `load_pcm_bytes` copies the file
  bytes, then materializes full-track f32 PCM, full-track i16 PCM, and
  `NativeChain::new` materializes the **entire** resampled Q14 word stream
  before any chunk is consumed — even though only the first 969 chunks
  (~45 s) are ever fed. Peak wasm heap scales with full track length
  (roughly bytes + 4B + 2B + 4B per sample-frame), not with the analysis
  window. Correct but uncontrolled for very long files. **[VF/IN]**

---

## 8. Audit G — Regression and production build results

All commands executed in this audit session:

| Check | Command | Exit | Result |
|---|---|---|---|
| Rust tests | `cargo test --workspace` | 0 | 16 test binaries, 65 tests, 0 failures **[TR]** |
| WASM build | `pnpm --dir apps/web wasm` (wasm-pack, wasm32-unknown-unknown) | 0 | pkg regenerated **[TR]** |
| Frontend prod build | `pnpm --dir apps/web build` (tsc -b + vite) | 0 | dist built **[TR]** |
| Grid gate | `node scripts/grid.mjs` | 0 | OK **[TR]** |
| Normalizer gate | `node scripts/normalizer.mjs` | 0 | OK **[TR]** |
| MediaSession gate | `node scripts/mediasession.mjs` | 0 | OK **[TR]** |
| Mobile gate | `node scripts/mobile.mjs` | 0 | OK **[TR]** |
| Marquee gate | `node scripts/marquee.mjs` | 0 | OK **[TR]** |
| Mouse gate | `node scripts/mouse.mjs` | 0 | OK **[TR]** |
| Metadata gate | `node scripts/metadata.mjs` | 0 | OK **[TR]** |
| Firefox 404 gate | `node scripts/fourc-firefox.mjs` | 0 | OK (Firefox available) **[TR]** |
| Migration gate | `node scripts/migration.mjs` | 0 | stale→reprocess, fingerprint updated, idempotent **[TR]** |
| CLI smoke | `cargo run -p moodwave-cli -- psp-analyze fixtures/formats/tone.mp3` | 0 | `mask=0x0090` → emotional+midnight, no fallback **[TR]** |
| fmt gate | `cargo fmt --all --check` | **1** | FAIL — see C-1 **[TR]** |
| clippy gate | `cargo clippy --workspace --all-targets -- -D warnings` | **101** | FAIL — 31 lints, all in `sensme-orig` **[TR]** |
| CI (push) | GitHub run 46969807704 | — | `x86-64 (fmt, clippy, tests)`: **failure** (fmt step); `aarch64`: success **[TR]** |

Golden-vector / differential tests for the frozen engine live in the frozen
repo (capture corpus) and are **not** vendored; the app repo has no
classifier golden vectors for the new engine. The CI aarch64 job is still
labelled "determinism gate: golden vectors ±1e-4" but now only runs
`moodwave-audio` decode tests (`tests/golden.rs` was removed with the legacy
classifier). **[VF]** — Finding M-2.

---

## 9. Remaining fidelity gaps (unchanged, per §10 rules)

- **GAP-2 (seek)**: still open. No test exercises seek-related native
  behavior; nothing in Phase 16 closed it. **[VF]**
- **GAP-6 (mono)**: still open. Mono is accepted, flagged
  `mono_unverified`, and never validated against a native capture. The
  `monoUnverified` flag is correctly plumbed into the feature vector (v2[27]). **[VF]**
- **PPSSPP HLE provenance**: unchanged. Bit-exactness is against captures
  produced under PPSSPP HLE, not physical PSP hardware. **[VF]**
- **Gate-block fallback**: remains a disclosed product heuristic (not native
  behavior), flagged per-record via `fallbackApplied` (v2[25]). **[VF]**

No gap was closed by this audit.

---

## 10. Findings ranked by severity

### Critical

**C-1 — CI lint gates fail on the pushed Phase 16 commit; vendored crate cannot be reformatted.**
- File: `.github/workflows/ci.yml` (steps `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`); offenders in
  `crates/sensme-orig/*` (hash-pinned, unfixable by formatting) plus
  `moodwave-audio/tests/formats.rs`, `moodwave-psp-orig/src/lib.rs`,
  `moodwave-wasm/src/lib.rs` (fixable).
- Evidence: local runs exit 1 / 101; GitHub run 46969807704 native job
  failure at the fmt step. **[TR]**
- Impact: main-branch CI stays red; every future push inherits the failure;
  the vendored portion can never be fixed without breaking the SHA-256 pins.
- Remediation (smallest safe): exclude the vendored package from the lint
  gates — `cargo fmt --all --exclude sensme-orig --check` (or fmt only app
  packages) and `cargo clippy --workspace --exclude sensme-orig
  --all-targets -- -D warnings` — and run `cargo fmt` on the three app files.
  Requires an **architectural decision** (vendored-code lint policy).
- Note: CI was already red pre-Phase 16 (fmt in `moodwave-cli`), so the
  policy gap predates the integration. **[TR]**

### High

**H-1 — Migration fingerprint recorded on cancelled/failed rebuilds.**
- Files: `apps/web/src/App.tsx` (boot effect, ~line 180; manual rebuild,
  ~line 368); `apps/web/src/engine/importer.ts` (`rebuildLibrary` swallows
  cancel and per-track errors).
- Evidence: code inspection **[VF]**; the migration gate covers only the
  success path **[VF]**. Reproduction: cancel a boot rebuild, reload — no
  reprocess; stale records persist. **[IN]**
- Impact: partially migrated libraries silently mix legacy and frozen-engine
  classifications and loudness generations, permanently (boot never retries).
- Remediation (smallest safe): make `rebuildLibrary` return
  `{done, errors, cancelled}` and write the fingerprint only when
  `!cancelled && errors === 0`; optionally surface a "library partially
  migrated" notice. No schema change needed. Architectural decision: **no**
  (library-level gate fix), unless per-record provenance is preferred.

### Medium

**M-2 — CI aarch64 "golden vectors" determinism gate is stale.**
`crates/moodwave-audio/tests/golden.rs` was removed; the job now verifies
decode only. The frozen engine's cross-arch determinism (pure integer —
deterministic by construction **[IN]**) has no app-repo test. Remediation:
rename/rescope the job, or add a small frozen-engine vector test (fixed PCM →
expected mask) to the app repo. Decision needed: whether app-repo golden
vectors are wanted at all.

**M-3 — `openDb` has no `onblocked` handler.**
`apps/web/src/engine/library.ts`. A second tab holding a v1 connection hangs
the v2 upgrade forever; boot hangs silently. Remediation: add `req.onblocked`
→ reject with a clear "close other Moodwave tabs" error. No decision needed.

**M-4 — Streaming/short-clip parity tests cover one rate/fixture.**
`crates/moodwave-psp-orig/src/lib.rs` tests. Parity is by construction, so
risk is low, but add parity at 22 050/32 000/48 000 and a batch straddling
the 969 boundary. No decision needed.

**M-5 — Decode/chain memory scales with full track length.**
`crates/moodwave-audio/src/audio.rs` (`bytes.to_vec()` copy, full f32 + i16
materialization) and frozen `NativeChain::new` (whole-stream chain even
though only 969 chunks are consumed). Long files can spike wasm heap to
hundreds of MB. Remediation (future phase): window the decode/chain to the
analysis window; the frozen crate cannot be edited, but the adapter could
feed a bounded prefix. Architectural decision: **yes** (touches the D-4
streaming design).

**M-6 — Silent skip of packet-level decode errors.**
`decode_interleaved_f32` (`Err(Error::DecodeError(_)) => continue`): damaged
files can yield successful classifications from fragments with no disclosure.
Remediation: count skipped packets; error out past a threshold or record a
`decodeDegraded` flag. No decision needed.

### Low

- **L-1** `FeatureVector` contract docstring is stale ("produced by
  `moodwave-audio`", "normalized 0.0–1.0") vs the v2 raw layout; i64→f32
  conversion of pair accumulators loses precision beyond 2^24 (diagnostics
  only — classification is stored separately). **[VF/IN]**
- **L-2** `fixtures/golden_v1.json` is an orphaned legacy fixture (zero
  references). Candidate for deletion in a cleanup pass. **[TR]**
- **L-3** Dead non-native analyzer path (`analyze`, `resample_to_22050`,
  `analyze_mono_22050`) inside the pinned `sensme-orig` crate — unreachable
  (no callers) but present. Unremovable without breaking the pin. **[VF]**
- **L-4** No per-track retry for failed tracks; only full rebuild. **[VF]**
- **L-5** Concurrent multi-tab rebuilds are uncoordinated (deterministic,
  idempotent — wasteful only). **[VF/IN]**
- **L-6** `putRecord` uses two separate transactions (`tracks` then `audio`);
  a crash between them orphans a record. Pre-existing v1 behavior. **[VF]**

### Informational

- `libm` unused-dependency warning from the pinned `sensme-orig/Cargo.toml`
  — isolated, harmless, must not be "fixed" (pin). **[TR]**
- `ToneAxes` remains as a zero-filled storage/contract compatibility type —
  not a classifier path. **[VF]**
- Integrity pins are self-hosted in the test; external anchor is the frozen
  repo manifest (re-verified PASS here). Consider pinning the manifest hash
  in CI. **[IN]**

---

## 11. Recommended remediation order

> **Update (Phase 17A, 2026-12-02):** C-1, H-1 and M-3 were authorized and
> remediated; see `PHASE17A_REMEDIATION_REPORT.md`. The findings below are
> kept as originally recorded. M-2, M-4, M-5, M-6 and the Low findings remain
> open.

1. **C-1** (CI policy + fmt the three app files) — unblocks all other work.
2. **H-1** (fingerprint only on clean completion) — protects library integrity.
3. **M-3** (`onblocked` handler) — one-line boot-hang fix.
4. **M-2** (determinism gate rescope or app-repo frozen-engine vector test).
5. **M-6**, **M-4** (decoder error disclosure; parity coverage).
6. **M-5** (windowed decode/chain) — schedule with the next engine-adjacent
   phase; needs a design decision.
7. L-1…L-6 opportunistically.

---

## 12. Overall production-readiness assessment

The frozen-engine integration itself is **sound**: vendored bytes match the
Phase 14 release exactly, the adapter's window/fallback/mapping semantics
match the frozen engine, the PCM contract is enforced end-to-end, the legacy
classifier is provably unreachable, and every functional gate (9 Playwright
suites, cargo tests, wasm + production builds, CLI smoke) passes locally.

Production readiness is currently blocked by two issues outside the
classification core: **C-1** (CI red on lint gates, with the vendored crate
permanently unfixable without a lint-exemption policy) and **H-1** (a
cancelled or partially failed migration silently freezes a mixed-generation
library). Neither changes classification results for correctly completed
runs; both should be fixed before declaring Phase 16 production-ready.

Per Phase 17 stop conditions: **no fixes were implemented**. C-1 and H-1
require authorization before any production/CI change.
