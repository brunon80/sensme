# Phase 17B — Remaining Findings Assessment

Date: 2026-12-02
Mode: **assessment only** — no production code, tests, CI, goldens, Git history,
or frozen-repo files were modified. Only this document was created.
Baseline: `0a4a239` (Phase 17A) on `origin/main`; CI run 46984153201 green.
Frozen repo `/home/bruno/projects/decomps/sensme_channels`: read-only;
`phase15/verify_frozen_baseline.py` re-run here → **PASS** (16/16, no tracked
file modified); the five vendored SHA-256 pins re-verified byte-identical.

Evidence labels (as in Phase 17): **[VF]** verified fact (direct inspection),
**[TR]** test/command executed here, **[IN]** inference, **[UA]** unverified
assumption, **[CAP]** native PPSSPP capture evidence (frozen repo corpus),
**[HW]** physical-PSP evidence.

---

## 1. Executive summary

All unresolved Phase 17 findings remain valid after Phase 17A; none was
accidentally closed by the C-1/H-1/M-3 fixes. **[VF/TR]**

The single most important clarification of this assessment: **the app repo and
the frozen repo use the ID "GAP-2" for two different things.** The frozen
repo's GAP-2 is the `emit_categories` **rock→active firing** path
(NOT_EXERCISED; closable only with a new PPSSPP capture). The Phase 16/17
app-repo "GAP-2" is the **analysis-window seek offset** gap — and the
"stored seek position" premise behind it is **not supported by any artifact in
the frozen repo** that this assessment could locate. Both are assessed below as
GAP-2a (firing) and GAP-2b (seek), preserving the original ID.

Recommended sequencing (details in §8):

1. **WP-1 (docs/CI truthfulness, trivial):** M-2 job rename, stale docstrings
   (L-1, wasm "golden-vector gate" reference), L-2 orphan cleanup.
2. **WP-2 (parity coverage):** M-4 differential tests at all four supported
   rates + 969-boundary batch + cancellation. No new captures needed.
3. **WP-3 (decoder error semantics):** M-6 explicit degraded/corrupt policy.
4. **WP-4 (memory):** M-5 bounded-window decode + streaming loudness
   accumulator; provably bit-identical results; needs an operator design
   decision.
5. **WP-5 (fidelity validation, evidence-gated):** GAP-2b seek experiment
   (offline cross-correlation, needs source MP3s), GAP-2a + GAP-6 PPSSPP
   captures (harness additions in the frozen-repo environment). No app-repo
   code change can close these.

Deferred: L-4, L-5, L-6 (low impact; L-6 trivial if `library.ts` is touched).
Documentation-only: PPSSPP HLE provenance, gate-block fallback disclosure,
L-3.

---

## 2. Scope and sources inspected

Documents: `PHASE17_POST_INTEGRATION_AUDIT.md`,
`PHASE17A_REMEDIATION_REPORT.md`, `PHASE16_IMPLEMENTATION_REPORT.md`,
`PHASE16_IMPLEMENTATION_DECISIONS.md`, `phase15/{architecture_decisions,
integration_inventory}.json`, frozen-repo `docs/reverse-engineering/
SENSME_RELEASE_COMPATIBILITY.md`, `SENSME_GAP_CLOSURE_PLAN.md`,
`SENSME_FINAL_VALIDATION_STATUS.md`, `PSP_RUST_DIFFERENTIAL_REPORT.md`,
`phase12/coverage_gaps.json`, `phase13c/coverage_status.json`,
`phase9/capture_manifest.json`, `phase6/fixtures/fixtures.json`,
`phase9/prepared_a00/meta_simple.txt`.

Code/tests inspected: `crates/moodwave-psp-orig/src/lib.rs` (adapter + all 12
tests), `crates/moodwave-audio/src/audio.rs` (decode + error policy),
`crates/moodwave-audio/src/loudness.rs`, `crates/moodwave-audio/tests/`
(formats.rs only; `golden.rs` deleted at `8cce13a`),
`crates/sensme-orig/src/lib.rs` (`native_input_chain`, `NativeChain`,
`fir_decimate_44100`, `polyphase_resample`, `native_downmix`),
`crates/sensme-orig/src/tables_resample.rs` (RS_* constants),
`crates/moodwave-wasm/src/lib.rs`, `crates/moodwave-core/src/models.rs`,
`apps/web/src/engine/{library,importer,engine,worker}.ts`,
`apps/web/src/App.tsx`, `.github/workflows/ci.yml`, `fixtures/`,
frozen-repo decompilations (`decomp_media_seek.c`,
`decomp_audio_decode_12d5d4.c`, analysis driver files) and Phase 6 logs.

Not performed (out of scope): any code/test/CI change, any new capture, any
experiment execution.

---

## 3. Summary table

| Finding | Status confirmed? | Impact | Evidence gap | Recommendation | Priority |
|---|---|---|---|---|---|
| M-2 aarch64 CI label | Yes **[VF]** | CI observability only | none | **Fix next** (rename job; optional classifier pin test) | P1 |
| M-4 parity one rate | Yes **[VF]** | test coverage; low correctness risk | none (differential tests suffice) | **Fix next** (WP-2) | P1 |
| M-5 memory scaling | Yes **[VF/IN]** | reliability (tab OOM on long tracks), PWA/mobile | none (prefix bound provable) | **Fix next**, separate WP, design decision needed | P2 |
| M-6 silent corrupt-packet skip | Yes **[VF]** | reliability / honest results | none | **Fix next** (WP-3); threshold is a product decision | P2 |
| L-1 stale contract docs + f32 precision | Yes **[VF]** | docs; diagnostics-only precision | none | **Documentation only** (precision fix optional at next layout bump) | P1 (docs) |
| L-2 orphan `golden_v1.json` | Yes **[TR]** | hygiene | none | **Documentation only** / cleanup pass | P1 |
| L-3 dead code in pinned crate | Yes **[VF]** | none (unreachable) | none | **Documentation only** (unremovable — pin) | — |
| L-4 no per-track retry | Yes, softened by H-1 **[VF]** | efficiency/UX | none | **Defer** | P3 |
| L-5 multi-tab rebuild uncoordinated | Yes **[VF]** | wasted work only | none | **Defer** | P3 |
| L-6 `putRecord` two transactions | Yes **[VF]** | rare orphan on crash (import) | none | **Defer** (trivial if touching library.ts) | P3 |
| GAP-2a rock→active **firing** (frozen ID) | Yes — PARTIALLY_VALIDATED **[CAP]** | fidelity (rock tracks) | **new PPSSPP capture** (margin > 0.977) | **Validate first** | P2 (evidence) |
| GAP-2b seek / window offset (app ID) | Premise itself unsupported **[VF/UA]** | fidelity (unknown magnitude) | **new experiment** (correlate `pcm_in` vs source decode) | **Validate first** | P2 (evidence) |
| GAP-6 mono | Yes — mono NOT_EXERCISED **[CAP]** | fidelity + product policy | **new captures** (mono × 4 rates) | **Validate first** | P2 (evidence) |
| PPSSPP HLE provenance | Yes **[CAP]** | bounds every fidelity claim | hardware (impractical) | **Documentation only** (keep explicit) | — |
| Gate-block fallback disclosure | Yes — still applicable **[VF]** | product honesty | none | **Documentation only** (UI surfacing optional) | P3 |

No finding was omitted, renamed, combined, or downgraded; GAP-2 is split into
GAP-2a/GAP-2b **in addition to** the original ID because the two repos assign
the same ID to different gaps (documented in §4.11).

---

## 4. Finding-by-finding assessment

### 4.1 M-2 — stale aarch64 "golden vectors" CI label

**Implementation.** `.github/workflows/ci.yml` job `aarch64`, named
`"aarch64 (determinism gate: golden vectors ±1e-4)"`, runs
`cargo test -p moodwave-audio --target aarch64-unknown-linux-gnu` under
`qemu-aarch64`. **[VF]**

**Still valid?** Yes. `crates/moodwave-audio/tests/golden.rs` was deleted at
`8cce13a` (verified via `git log --diff-filter=D`); it was the legacy
feature-vector ±1e-4 gate. No golden-vector test exists anywhere in the app
repo now (grep: only the job name and a stale docstring in
`moodwave-wasm/src/lib.rs:8` mention "golden"). **[TR/VF]**

**Does the job actually execute on aarch64?** Yes — the binary is built for
`aarch64-unknown-linux-gnu` and run via `qemu-aarch64 -L /usr/aarch64-linux-gnu`
(runner env). The architecture execution is real; only the *reported coverage*
is false. **[VF]**

**Actual coverage today:** symphonia decode of the five format fixtures +
`f32_to_i16` pinned vectors + bytes==file consistency on aarch64 — i.e.
**decode/float-path determinism**, which is exactly where cross-arch float
risk lives. The frozen classifier is pure integer arithmetic (no float in the
engine path), so classifier cross-arch determinism is deterministic by
construction **[IN]**; it has no app-repo aarch64 test, but a pin test there
would guard against *adapter regressions*, not architecture drift.

**Impact:** CI observability only. No correctness impact.

**Smallest truthful correction:** rename the job to reflect reality, e.g.
`aarch64 (decode + PCM-conversion determinism)`, and fix the stale
"golden-vector gate" docstring in `moodwave-wasm`. Optional follow-up: a small
self-generated classifier pin (fixed synthetic PCM → expected mask, recorded
from the current build) as a *regression* pin — explicitly labelled
self-generated, **not** PSP evidence. Decision needed: whether app-repo
classifier goldens are wanted at all (the capture corpus deliberately stays in
the frozen repo — Phase 16 §0).

**Acceptance criteria:** job name matches executed commands; no CI step or
docstring references a gate that does not exist.

**Classification: Fix next (trivial, zero regression risk).**

### 4.2 M-4 — parity tests cover one sample rate

**Implementation/tests.** `crates/moodwave-psp-orig/src/lib.rs` tests:
`streaming_equals_whole_track` (44 100, 3 s, batch 7),
`short_clip_matches_analyze_native` (44 100, 2 s),
`window_caps_at_max_chunks` (44 100, 60 s, whole-track only — no batched
stream straddles the 969 cap), plus gate/mapping tests. All PCM is
`sine_stereo(44_100, …)`. Fixtures (`fixtures/formats/`) are all 44.1 kHz.
**[VF]**

**Still valid?** Yes. No parity test at 22 050 / 32 000 / 48 000; none
straddling 969 with a non-trivial batch; none for mid-feed cancellation
(dropping a `PspStream`). **[VF]**

**Coverage that already exists elsewhere (do not double-count):** the frozen
repo validated the per-rate resamplers **bit-exact against native captures** —
32 000 (6 captures × 969 chunks), 48 000 (5 × 969), 22 050-stereo verbatim
(12 analyses) **[CAP]** (`phase13c/coverage_status.json` GAP-4/5/6). Those
validators are corpus-level and stay in the frozen repo; the *app-repo adapter
chain* (PspStream cap + finish + mapping) is exercised only at 44.1 kHz.

**What is needed — no goldens, no invented expectations:** parity is
*differential* (streaming vs whole vs frozen `analyze_native` on the same
synthetic PCM), so extending coverage requires only synthetic PCM at each
rate. The engine's per-rate correctness is already capture-validated in the
frozen repo; the app tests pin that the adapter drives it identically.

**Acceptance criteria:**
1. `streaming == whole == analyze_native` (mask, pairs, runs, chunks,
   fed_chunks) at 22 050, 32 000, 44 100, 48 000 (stereo).
2. A batched stream crossing the 969 cap: `fed_chunks == 969`, results equal
   whole-track.
3. Mid-feed drop of a `PspStream` leaves no global state and does not affect
   a subsequent analysis (state-isolation pin).
4. No golden values added; all comparisons differential.

**Dependencies:** none. **Regression risk:** none (tests only).
**Classification: Fix next (WP-2).**

### 4.3 M-5 — decode/analysis memory scales with full track length

> **Remediated (Phase 17E, WP-4):** bounded-memory streaming decode +
> incremental loudness shipped; prefix slicing proven bit-identical. Note:
> the 44 100 prefix bound below (1 984 513) is off by one — the frozen
> `FIR_44100` final tap is 0, true bound 1 984 512. See
> `docs/integration/PHASE17E_WP4_M5_REPORT.md`.

**Full path traced (wasm production path):** **[VF]**

1. `worker.ts` → `psp_analyze_and_classify(label, bytes)` — file bytes on the
   wasm heap (compressed size).
2. `load_pcm_bytes`: `bytes.to_vec()` (full copy) → symphonia decode →
   `out: Vec<f32>` **whole track** (`audio.rs:149`) → `samples: Vec<i16>`
   **whole track** (`audio.rs:83`; f32 and i16 coexist during conversion).
3. `measurement_mono(&pcm)` → full-track f32 mono copy for loudness
   (`moodwave-wasm/src/lib.rs:66,91`).
4. `PspStream::new` → `NativeChain::new` → `native_input_chain`:
   `native_downmix` materializes the **entire** mono Q14 stream
   (`sensme-orig/src/lib.rs:1456`), then `fir_decimate_44100` /
   `polyphase_resample` materialize the **entire** resampled stream
   (`:1477`, `:1529`) — although the adapter consumes at most 969 chunks
   (~45 s).
5. Classification/persistence store only scalars — no further growth.

Peak ≈ file bytes + ~18 B per input frame (f32 8 + i16 4 + mono Q14 4 +
resampled ~2) + mono f32 4 B/frame. A 5-min 44.1 kHz stereo track ≈ **240 MB**
wasm heap; unbounded in track length. Consistent with the audit and the
phase15 F-5 estimate. **[IN from VF code]**

**Is bounded-memory streaming feasible without touching frozen semantics?**
Yes, and provably so:

- The resampler chain is **causal and chunk-synchronous**: `polyphase_resample`
  processes full input chunks with a one-directional history carry
  (`hist.copy_from_slice(&chunk[chunk.len()-hist_n..])`, `:1601`);
  `fir_decimate_44100` reads only `x[2g−37 .. 2g+2]` per output. Output chunk
  k depends only on input up to a bounded lookahead. **[VF]**
- Input needed for 969 output chunks, from `RS_IN_FRAMES = [1024, 1486, 2048,
  2229]` (`tables_resample.rs:1132`): 22 050 → 992 256 samples; 32 000 →
  969×1486 = 1 439 934; 44 100 → 1 984 513 (incl. FIR lookahead); 48 000 →
  969×2229 = 2 159 901. All ≈ **45.0 s**; a 50–60 s prefix is provably
  sufficient at every supported rate. **[VF/IN]**
- The frozen crate cannot be edited (pin), but the **adapter** can slice the
  input `Pcm` to the prefix before `NativeChain::new` — exactly the D-8
  proposal with its L3 test (prefix-sliced == full-chain, bit-for-bit).
- Decode-side: the symphonia loop can stop after `prefix_frames` decoded
  (bounded f32/i16 buffers).

**Critical interaction — loudness (ADR-018):** loudness is currently measured
on the **full** decoded track (`measurement_mono` over all PCM). Windowing
decode without care would silently change normalizer gain for long tracks.
However `loudness::measure` is peak + `sum_sq` accumulated in **sample order**
with an f64 accumulator (`loudness.rs:52-58`): incremental per-packet
accumulation in the same order is bit-identical. So full-track loudness can be
preserved exactly with a streaming accumulator — **or** the team can accept
windowed loudness, which requires `LOUDNESS_VERSION` → 3, a fingerprint change
(`…|loud3`), and a forced re-migration. The bit-identical accumulator route
avoids re-migration and is recommended. **[VF/IN]**

**Acceptance criteria (measurable):**
1. Peak wasm heap during analysis of a 10-min 48 kHz stereo track ≤ **100 MB**
   (vs unbounded today; target ~60–85 MB from the prefix math) — measured via
   a Playwright gate reading `WebAssembly.Memory` growth or
   `performance.memory` deltas around one analyze call.
2. Bit-identical `PspOutcome` (mask, pairs, runs, chunks, fed_chunks) and
   bit-identical loudness/normalizer gain for every fixture before vs after
   the change (L3 differential test at all four rates, incl. tracks longer
   than the prefix).
3. `LOUDNESS_VERSION` unchanged (v2) — proving no user-facing audio change.
4. No frozen-crate edit; hashes unchanged.

**Classification: Fix next, as its own work package (WP-4).** Reliability
impact (tab OOM on long imports, mobile/PWA) justifies it; complexity and
regression surface are moderate, so it must not be bundled with test-only or
docs-only work. Operator design decision required (prefix policy + loudness
route), as the audit already flagged.

### 4.4 M-6 — corrupt decode packets silently skipped

> **Remediated (Phase 17D, WP-3):** see
> `docs/integration/PHASE17D_WP3_M6_REPORT.md` for the implemented
> taxonomy, accounting, and tests. The finding and the evidence below are
> retained as historical record.

**Implementation.** `decode_interleaved_f32` (`audio.rs:153-179`):
`Err(Error::DecodeError(_)) => continue` — skipped packets are not counted,
not flagged; `Ok(None)`/`ResetRequired` end the loop normally; other errors
abort with `AudioError::Decode`. A heavily damaged file can therefore produce
a "successful" classification from surviving fragments. Same entry point for
wasm, CLI, FFI. **[VF]**

**Error taxonomy for a future fix:**
- *Recoverable, per-packet:* `Error::DecodeError(_)` — skip + **count**.
- *Stream-level, abort:* probe failure, no audio track, non-DecodeError
  decode errors, unknown rate — already hard errors (keep).
- *Degraded-but-complete-length:* skip count > 0 → must be **reported**;
  whether it aborts is a product threshold decision.

**Proposed semantics (not implemented here):** extend the decode result with
`skipped_packets` and `total_packets`; expose a `decodeDegraded` flag +
counts on `AnalysisResult`/record (schema addition — feature-vector v3 value
or record field, with version bump discipline); policy options: (a) flag-only
(classify what decoded, disclose degradation), (b) abort when
`skipped/total > threshold` (e.g. 5 %), (c) hybrid: flag always, abort past
threshold. Determinism is preserved either way (symphonia is deterministic).
The H-1 machinery already treats a track error as "fingerprint stays stale →
retry", so aborting on threshold integrates cleanly with migration semantics.

**Test cases to define (future WP):** truncated MP3 (header intact, tail
cut), mid-file corrupted frames (bit-flipped fixture), fully corrupt payload
(→ `Empty`/`NoAudioTrack`), clean file (zero skips, no flag), skip-count
determinism across runs/platforms.

**Impact:** reliability + honest results; a corrupt file currently looks
indistinguishable from a clean one. No classifier-correctness impact for clean
files.

**Classification: Fix next (WP-3).** Small, self-contained; needs one product
decision (threshold vs flag-only). Sequence with/after nothing — independent
of M-4; shares the decode file with M-5, so coordinate file-level edits
(M-6 semantics first, then M-5 windowing, to keep the skip-counting loop
intact).

### 4.5 L-1 — stale `FeatureVector` contract docstring + i64→f32 precision

**Confirmed.** `moodwave-core/src/models.rs:37` still says values are
"normalized to 0.0–1.0 … (see layout spec, Phase 2)" — false for the v2 raw
layout (raw pair accumulators, masks, counters). `psp_feature_vector` pushes
`p as f32` for i64 pairs (`moodwave-wasm/src/lib.rs:104-105`). Concrete
magnitude evidence: captured final pair accumulators are ≈ 0x07ed9a1d ≈
1.3 × 10⁸ (`phase9/prepared_a00/meta_simple.txt`) — beyond 2²⁴, so f32
quantizes them to ~8–16 units. **[VF/CAP]**

**Impact:** diagnostics only — classification is stored separately
(`Classification.channels`), and nothing in the app reads `values` numerically
(JS consumes the vector opaquely). **[VF]**

**Remediation:** docstring fix (docs only). Precision fix (f64 values or
split hi/lo) would bump the feature-vector layout to v3 and force
re-migration — disproportionate for diagnostics. **Documentation only**; note
the precision loss in the layout doc.

### 4.6 L-2 — orphaned `fixtures/golden_v1.json`

**Confirmed orphan:** zero code references (grep across repo); referenced only
by `fixtures/README.md` — whose section is itself stale (it documents the
deleted `tests/golden.rs` and its `UPDATE_GOLDEN=1` flow). **[TR]**

**Remediation:** delete the fixture + its README section in a cleanup pass.
No acceptance criteria beyond "workspace green". **Documentation only /
cleanup (WP-1).**

### 4.7 L-3 — dead non-native analyzer path inside the pinned crate

**Confirmed:** `analyze`, `resample_to_22050`, `analyze_mono_22050` exist in
`sensme-orig/src/lib.rs`; grep found zero callers in any app crate or TS.
Unreachable; unremovable without breaking the SHA-256 pins. **[VF/TR]**

**Impact:** none at runtime; a trap for future readers. Already disclosed in
the frozen `SENSME_RELEASE_COMPATIBILITY.md` §3 ("`analyze()` … not the native
bit-exact path"). **Documentation only** (keep the warning in `VENDORED.md`;
the C-1 lint policy already prevents "fixing" it).

### 4.8 L-4 — no per-track retry for failed tracks

**Confirmed, softened by H-1.** There is still no per-track retry UI/API;
**but** since Phase 17A any `errors > 0` rebuild leaves the fingerprint stale,
so the next boot automatically re-runs the full rebuild — failed tracks *are*
retried, at library granularity. **[VF]**

**Impact:** wasted re-analysis of good tracks on retry (idempotent, bounded
by window after M-5). **Defer**; revisit if per-track error surfacing (M-6)
makes targeted retry cheap to add.

### 4.9 L-5 — concurrent multi-tab rebuilds uncoordinated

**Confirmed:** no lock; two v2 tabs with a stale fingerprint can run
overlapping rebuilds. Results deterministic and idempotent (per-record `put`
last-write-wins with identical values). Phase 17A's M-3 fix (onblocked) does
not address this and does not need to. **[VF]**

**Impact:** wasted CPU only. **Defer** (a lock adds failure modes — stale
lock takeover — disproportionate to the benefit).

### 4.10 L-6 — `putRecord` uses two separate transactions

**Confirmed:** `library.ts:89-90` — `tracks` put, then `audio` put, in two
`tx()` calls; a crash between them orphans a record (rebuild then counts it as
an error). Pre-existing v1 behavior. **[VF]**

**Remediation (future, trivial):** one `readwrite` transaction over both
stores (`db.transaction([TRACKS, AUDIO], "readwrite")`). Low impact (small
crash window; recoverable), so **Defer**, but fix opportunistically the next
time `library.ts` is touched.

### 4.11 GAP-2 — two different gaps share this ID

**ID collision (must be stated to keep fidelity claims honest):**

- **Frozen repo GAP-2** (`phase12/coverage_gaps.json`,
  `phase13c/coverage_status.json`, `SENSME_RELEASE_COMPATIBILITY.md` §4):
  `emit_categories` **rock(8)→active(5) post-rule**.
- **App repo "GAP-2"** (Phase 16 report §3, Phase 17 audit §9, D-8):
  the **analysis-window seek offset** (native window position vs track start).

Both are assessed; neither was closed by Phase 16/17A. **[VF]**

#### GAP-2a — rock→active firing (frozen ID)

**Status (latest frozen record, Phase 13C):** PARTIALLY_VALIDATED. The
**guard-evaluation** path is bit-exact on 11 rock-winner tracks / 20 analyses
(cap2diff replay). The **firing** path — the actual demotion — has never been
driven: firing requires a ratio margin above the 0.977 threshold; the best
observed margin across the corpus is **0.958** (`7a9ee0cc`, cap2c a19 =
cap2d a20). **[CAP]**

**Impact:** PSP behavioral fidelity for rock-containing winner lists. The
reconstruction's firing branch is source-derived (disasm-corrected in Phase
11: mul64→div64, pair[6]→pair[7], ==7→==8, continue-scan, etc.) but
**unverified in behavior**. Classifier correctness for non-rock masks is
unaffected. **[IN]**

**Evidence needed (cannot be produced by code):** a new PPSSPP capture of a
rock-winner track whose margin exceeds 0.977, with the CAP-2 harness
additions already specified in `SENSME_GAP_CLOSURE_PLAN.md` §GAP-2: exec
breakpoints at `emit_categories` @0x10ecb0 (entry + transient return) dumping
the kind-3 winner list (record+0x52d8) before/after; a matching final mask
alone never suffices. Rock must be an actual category winner (slot 12
emitted). Source audio: rock rows exist in MUSICDB.DAT (physical-PSP memory
stick paths are recorded in it); the corresponding MP3s must be supplied from
the user's library.

**Do not** infer the firing result from the 0.958 guard margin — the closest
observed case deliberately does not fire.

**Acceptance criteria for closure:** captured winner-list before/after dumps
show the native rewrite under a firing margin; the Rust `emit_categories`
replays the same before→after transition bit-exactly; new fingerprint +
manifest entries in the frozen repo; app re-vendor only if the frozen source
changes (it should not — the branch is already implemented).

**Classification: Validate first.**

#### GAP-2b — seek / analysis-window offset (app ID)

**Premise check (new finding of this assessment):** the D-8/phase15 claim that
"the native app used a **stored seek position**" is **not backed by any
artifact located in the frozen repo**: **[VF/UA]**

- Repo-wide grep for "seek" in frozen `.c/.md/.txt`: only `decomp_media_seek.c`
  (a DB/media-**playback** helper querying `ms_tracks`, not the analysis
  path) and Phase 6 PPSSPP logs showing `sceIoLseek` calls consistent with
  **MP3 container demuxing** (size probe, VBR index reads), not analysis
  positioning.
- The analysis driver decompilations show no seek/offset before feeding
  `record_add`.
- Captures pin track identity by sha256 of chunk-0 `pcm_in`
  (`phase9/capture_manifest.json`) — they never recorded a file offset, and no
  artifact compares `pcm_in.bin` against a full decode of the source file.

So the honest current statement is: **the native window's start position is
unknown** — neither "track start" nor "seeked offset" is evidenced. The
captures prove the window *size* (969 chunks) and that the DSP is bit-exact
on the captured window, nothing about where it began. **[CAP/IN]**

**Experiment that would settle it (offline, no new capture):** cross-correlate
each capture's concatenated `pcm_in.bin` against a host decode of the **source
MP3** at candidate lags. Both decode the same MP3, so correlation peaks at the
true lag despite decoder differences. Phase 9's manifest already records at
least one PC-master path + sha256 (`Keane … 04 Everybody_s Changing.mp3, sha
c01cfd62…`); the remaining capture tracks need their source files identified
from the user's library (MUSICDB.DAT lists memory-stick paths). If lag = 0
for all captures → "window from track start" is **empirically confirmed** for
import-time analysis and GAP-2b narrows to user-initiated re-analysis (if the
game has one). If lag ≠ 0 → the seek is real; its rule (fixed offset? stored
resume position?) becomes the next question.

**Acceptance criteria:** per-capture lag with correlation margin documented;
result recorded in the frozen repo docs; D-8 wording updated to cite the
evidence either way. No app code change follows automatically.

**Classification: Validate first** (and correct the D-8/phase15 wording to
label the seek premise as unverified until the experiment runs — documentation
note for the next docs pass; not applied in this phase).

### 4.12 GAP-6 — mono behavior

**Evidence inventory:** **[CAP]**

- 22 050 Hz **stereo** verbatim path: BIT_EXACT on 12 analyses (Phase 12C
  CAP-1) — `phase13c/coverage_status.json`.
- **Mono: NOT_EXERCISED.** A valid 22 050 Hz mono MP3 was scanned but **never
  analyzed by the game** in any CAP-1 run — a *behavioral* finding: the game
  ignores mono MP3s, so the mono downmix branch (`s<<14`,
  `native_downmix` ch==1) is unreachable via normal memory-stick input.
- App side: mono is accepted, flagged `analysisChannels==1` +
  `monoUnverified` (v2[27]); no UI surface for the flag (data-level only).
  **[VF]**

**What remains unverified:** everything about mono *results* — whether the
native `s<<14` branch ever executes on real inputs, and whether the
reconstruction's mono output matches anything native. The frozen
`chain_22050_is_verbatim` structural test is static reasoning, not native
evidence.

**Minimum experiment matrix (PPSSPP, existing harness + one additive dump):**

| Input | Rate | Proves |
|---|---|---|
| mono MP3 | 22 050 | mono `s<<14` + verbatim copy in one run |
| mono MP3 | 32 000 | mono + polyphase 32k |
| mono MP3 | 44 100 | mono + FIR 44.1k |
| mono MP3 | 48 000 | mono + polyphase 48k |
| stereo MP3 | 22 050 | (already done — control) |

Harness requirements per `SENSME_GAP_CLOSURE_PLAN.md` §GAP-6/§4.1: `session_hdr`
rate/channels read (proves the branch), plus the planned extension dumping the
**rate index** (`param_2[0xf87]`) so config-table selection is observed, not
inferred. Known false-conclusion risk: PPSSPP may upmix mono→stereo or
resample 22 050→44 100 before the game sees it — the session header catches
both. If the game still ignores mono MP3s (repeat of the CAP-1 behavior), the
honest conclusion is that **native mono behavior is unobservable via normal
input**, and the product must choose: keep accepting mono (flagged, current)
or reject it like the game appears to. That is a product decision, not a code
fact.

**Acceptance criteria:** per-rate session-header dumps + codec-boundary PCM
fingerprints recorded in the frozen repo; app docs updated; if native mono is
unobservable, a recorded product decision (accept-flagged vs reject).

**Classification: Validate first.**

### 4.13 PPSSPP HLE decoder provenance

**Status: unchanged and correctly bounded.** All `phase9`/`phase12c` captures
are PPSSPP-HLE-decoded PCM (tier *PPSSPP-CAPTURED*); PPSSPP's `sceMp3`/
`sceAac`/`sceAtrac3plus` are HLE reimplementations, not Sony hardware
decoders. Physical-hardware decoder equivalence is **not established**.
`MUSICDB.DAT` (237 final classifications from a physical PSP) embeds the
hardware decoder chain but contains no intermediate DSP values — it supports
only final-mask comparison, which conflates decoder and DSP behavior.
**[CAP/VF]** (`SENSME_RELEASE_COMPATIBILITY.md` §5; repeated in
`VENDORED.md`.)

**Conclusions supported by current evidence:** bit-exact DSP + classification
**given the captured (HLE-decoded) PCM**; bit-exact resampler paths per rate;
final-mask agreement on the captured corpus.
**Conclusions requiring hardware or a more authoritative decoder reference:**
that host-decoded (symphonia) PCM equals PSP-hardware-decoded PCM; that
end-to-end Moodwave results equal physical-PSP results on arbitrary MP3s.

A MUSICDB-vs-Moodwave final-mask comparison over the user's copies of the 237
tracks is possible as a *bounded* end-to-end check (decoder confounding must
be labeled), but it cannot isolate decoder differences.

**Classification: Documentation only** — keep the boundary explicit in every
future fidelity claim (already the D-15 policy).

### 4.14 Gate-block fallback disclosure

**Still applicable.** The fallback fires whenever the faithful engine mask is
0 (`PspStream::finish`), is flagged `fallback_applied` (v2[25]), and is
disclosed as a product heuristic in the adapter docstring, `VENDORED.md`, and
the Phase 16 report. **[VF]** New supporting evidence since the audit: the
native gate-block branch itself is now **capture-validated** (GAP-1:
156/156 gate samples exact; blocking branch captured 4× byte-identical,
`phase13c/coverage_status.json`) **[CAP]** — so the native behavior (empty
mask, no channel) is *proven*, and the fallback is a *proven* deviation, not a
guess.

**Gap in disclosure:** the flag lives in the stored feature vector only; no UI
surfaces "this channel came from the product fallback". Audit rule "do not
redesign UI" keeps this out of scope. **Documentation only**; optional future
UX item (surface the flag on the now-playing/Options screen).

---

## 5. Impact and risk matrix (consolidated)

| Finding | Classifier correctness | PSP fidelity | Cross-platform | Reliability | Perf/memory | CI/test |
|---|---|---|---|---|---|---|
| M-2 | — | — | reporting only | — | — | **yes** |
| M-4 | low residual risk | — | — | — | — | **yes** |
| M-5 | — | — | mobile/PWA worst | **yes (OOM)** | **yes** | — |
| M-6 | incomplete-audio-as-complete | — | — | **yes** | — | — |
| L-1 | — | — | — | — | — | docs |
| L-2/3 | — | — | — | — | — | hygiene |
| L-4/5/6 | — | — | — | low | — | — |
| GAP-2a | — | **yes (rock)** | — | — | — | — |
| GAP-2b | — | **unknown magnitude** | — | — | — | docs |
| GAP-6 | — | **yes (mono)** | — | — | — | — |
| HLE prov. | — | bounds all claims | — | — | — | docs |

---

## 6. Required additional experiments / captures

1. **GAP-2b seek lag experiment** (offline, no emulator): cross-correlate
   `phase9/prepared_*/` concatenated `pcm_in.bin` vs host decode of source
   MP3s; needs the user's source files (one PC-master path+sha already
   recorded). **Blocking dependency: file identification by the user.**
2. **GAP-2a firing capture** (PPSSPP + harness additions per
   `SENSME_GAP_CLOSURE_PLAN.md`): rock-winner track with margin > 0.977;
   winner-list before/after dumps at 0x10ecb0.
3. **GAP-6 mono capture matrix** (mono MP3 × 4 rates; session_hdr +
   rate-index dumps).
4. **Optional bounded end-to-end check:** Moodwave masks vs MUSICDB.DAT's 237
   physical classifications (decoder-confounded; label accordingly).

All capture work happens in the frozen-repo environment (PPSSPP + retail
EBOOT), not in the app repo; the frozen repo itself stays read-only for this
phase — new captures would be a separately authorized phase there.

---

## 7. Recommended acceptance criteria — consolidated

Per-finding criteria are in §4. Cross-cutting rules for any future remediation
phase:

- Any change that could alter analysis output must pass a **bit-identical
  differential gate** (before vs after) on all fixtures at all four rates
  before the version pins move; if output intentionally changes, bump the
  relevant version (feature-vector / loudness / fingerprint) and force
  re-migration.
- Fidelity claims in docs must carry the evidence tier tag
  (capture-validated / implemented-unvalidated / hardware-unproven).
- New goldens in the app repo must be labeled self-generated (regression
  pins), never presented as PSP ground truth.

---

## 8. Prioritized remediation roadmap

**WP-1 — Truthfulness & hygiene (docs/CI only; trivial; do first):**
M-2 job rename + wasm docstring fix; L-1 docstring fixes; L-2 delete
`golden_v1.json` + stale README section; (optional) D-8 seek-premise wording
correction. Zero regression risk. Unblocks honest CI reporting.

**WP-2 — Parity coverage (tests only):** M-4 matrix (4 rates × streaming/
whole/native parity, 969-boundary batch, mid-feed drop). No new evidence
needed. Zero production risk.

**WP-3 — Decoder error semantics (production, small):** M-6 skip counting +
`decodeDegraded` exposure + threshold policy + corrupt-fixture tests. One
product decision. Coordinate with WP-4 (same file).

**WP-4 — Bounded-memory pipeline (production, medium):** M-5 prefix slicing +
bounded decode + streaming loudness accumulator + memory gate + L3
bit-identical tests. Operator design decision first. Do after WP-3 so skip
counting survives the loop restructure.

**WP-5 — Fidelity validation (evidence phase, no app code):** GAP-2b lag
experiment → GAP-2a firing capture → GAP-6 mono matrix (order: GAP-2b is
cheapest and offline). Outcomes feed a later decision phase (possible
re-vendor only if frozen code changes — it should not; possible mono policy
change; possible D-8 restatement).

**Deferred (no scheduled WP):** L-4 (H-1 covers retry), L-5, L-6 (fold into
any future library.ts change).

**Documentation-only standing items:** HLE provenance boundary (D-15),
fallback disclosure, L-3 dead-code warning.

---

## 9. Dependencies and sequencing constraints

- **WP-3 before WP-4:** both edit `audio.rs`'s decode loop; keep skip-counting
  intact through the windowing restructure.
- **WP-4 loudness route** decides whether `LOUDNESS_VERSION`/fingerprint
  change: the bit-identical accumulator route avoids a forced re-migration;
  the windowed-loudness route forces one (loud3 + fingerprint bump).
- **GAP-6 outcome** may change the channel gate (reject mono), which would
  shrink the M-4/WP-2 matrix — but WP-2 should still test all four rates for
  the *stereo* path regardless.
- **GAP-2b outcome** does not change D-8's implementation (window from start
  stays the only implementable policy without native seek semantics) but
  changes the *honesty wording* of fidelity claims, and if a seek rule were
  ever discovered, reproducing it becomes a new frozen-repo research item.
- **Capture work (GAP-2a/6)** requires the frozen-repo environment (PPSSPP,
  retail EBOOT, harness) and user-supplied source audio; it cannot be done in
  the app repo and must not touch the frozen repo's pinned release.
- No finding here requires editing the five pinned files; **any remediation
  that would is automatically out of scope** (re-vendor phase instead).

---

## 10. Explicit limitations and unresolved uncertainties

1. The **"stored seek position" premise (GAP-2b) is itself unverified** — no
   frozen-repo artifact supports it (§4.11). Until the lag experiment runs,
   the native window start is *unknown*, and neither "from track start" nor
   "seeked" may be claimed.
2. **No physical-PSP decoder equivalence** is established for anything; all
   bit-exactness is against PPSSPP HLE captures (§4.13). This bounds every
   fidelity statement in this document.
3. GAP-2a firing, GAP-6 mono: implemented-from-disasm, **behaviorally
   unvalidated**; passing structural/unit tests does not close them.
4. M-5 memory figures are arithmetic from verified code paths **[IN]**, not
   measured profiles; the future WP must measure before/after.
5. The frozen repo's Phase 13C coverage status is the latest record used;
   this assessment did not re-run the capture-corpus validators (frozen repo
   read-only; `verify_frozen_baseline.py` PASS confirms bytes, not replays).
6. Whether the game offers any user-initiated re-analysis (which could
   involve a seek) was not established from the decompilations inspected.
7. This phase created no code, test, CI, golden, hash, or Git changes; the
   only filesystem change is this document.
