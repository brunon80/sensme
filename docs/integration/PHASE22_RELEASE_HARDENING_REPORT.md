# Phase 22 — Commit & Release Hardening of Phase 20

Date: 2026-12-08
Mode: **consolidation + release hardening** — no production implementation,
tests, fixtures, goldens, hashes, historical manifests, schema, UI/UX, or
frozen-repo files were changed. This phase reviewed, validated, committed, and
pushed the already-implemented and already-audited Phase 20 change set.

Authoritative references (read before staging):
`PHASE21_POST_PHASE20_AUDIT.md` / `.json`, `PHASE20_GAP2B_IMPLEMENTATION_REPORT.md`,
`PHASE20_GAP2B_OFFSET_POLICY.md`, `PHASE17B_REMAINING_FINDINGS_ASSESSMENT.md`,
`PHASE19_RECONSTRUCTION_CONSOLIDATION_AUDIT.md`.

---

## 1. Scope and authorization

Phase 22 was authorized to: review the exact Phase 20 working-tree changes,
verify only authorized changes + supporting docs are present, run the complete
CI-equivalent validation on the final tree, commit the approved changes, push to
the existing `origin/main`, verify remote state, and produce this report.

Out of scope and **not performed**: any production/test/fixture/golden/hash/
manifest change; classifier/offset/conversion/loudness/fingerprint change;
IndexedDB schema or migration change; UI/UX change; frozen-repo modification;
new PPSSPP capture campaigns; Trust frame-573 investigation; decoder-provenance
work; native-mask ground truth; non-MP3 expansion; Phase 23 work; force-push or
history rewrite.

Repositories:
- Main app (implementation target): `/home/bruno/projects/sensme`
- Frozen reconstruction (read-only): `/home/bruno/projects/decomps/sensme_channels`
  — not a git repo; no git initialized; no file/metadata changed.

---

## 2. Initial repository state (observed, not assumed)

| Item | Value |
|---|---|
| Branch | `main` |
| HEAD (pre-commit) | `6e0869a` |
| `origin/main` (pre-fetch) | `6e0869a` |
| `main` vs `origin/main` | equal (`main...origin/main`, 0/0) |
| Tracked modifications | exactly 10 (the Phase 20 change set) |
| Untracked docs | 7: 3 pre-existing Phase 17B/19 + 2 Phase 20 + 2 Phase 21 audit deliverables |
| Frozen repo | not a git repo; untouched |

The 10 tracked modifications matched the Phase 20 report's file inventory and
the Phase 21 audit diffstat exactly (audio.rs +27, psp-orig lib.rs +288, wasm
lib.rs +8, cli main.rs +9, streaming_parity.rs +74, types.ts, importer.ts,
Options.tsx, migration.mjs, migration-h1.mjs). The full `git diff` was inspected
line-by-line and matched the Phase 21 audited state with no material difference.

The 7 untracked docs = the 5 recorded by Phase 21 plus the 2 Phase 21 audit
deliverables themselves (created during Phase 21, still uncommitted at Phase 22
start). No other untracked/generated/secret/local-config files were present
(`crates/moodwave-wasm/pkg`, `apps/web/dist`, `node_modules` are gitignored).

---

## 3. Exact staged file inventory (14 paths)

Staged explicitly by path (no `git add -A` / `git add .`). `git diff --cached`
was inspected path-by-path before committing.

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

Added (4):
```
docs/integration/PHASE20_GAP2B_OFFSET_POLICY.md
docs/integration/PHASE20_GAP2B_IMPLEMENTATION_REPORT.md
docs/integration/PHASE21_POST_PHASE20_AUDIT.md
docs/integration/PHASE21_POST_PHASE20_AUDIT.json
```

Staged stat: `14 files changed, 1537 insertions(+), 56 deletions(-)`. Every
staged path is under `apps/web/`, `crates/`, or `docs/integration/`; no
unexpected path, generated artifact, or secret was staged.

**Deliberately NOT staged** (remain untracked): the 3 pre-existing Phase 17B/19
documents — `PHASE17B_REMAINING_FINDINGS_ASSESSMENT.md`,
`PHASE19_CONSOLIDATION_MATRIX.json`, `PHASE19_RECONSTRUCTION_CONSOLIDATION_AUDIT.md`.
They are inputs/references, not Phase 20/21 release deliverables, and their
inclusion was not separately justified, so per the staging policy they were left
untouched and uncommitted.

---

## 4. Commit

- Hash: `2531aea49a1d93748620493dce0a2c904e859384` (short `2531aea`)
- Message: `feat(sensme): apply native PSP analysis window offset`
- Parent: `6e0869a` (the prior `origin/main`)
- One focused commit; no amend of historical commits; no additional cleanup commits.

---

## 5. Push and remote verification

- `git fetch origin` first: `origin/main` still `6e0869a`, an ancestor of HEAD
  → fast-forward safe (0 behind, 1 ahead). No divergence, no reconciliation needed.
- Push: `git push origin main` → `6e0869a..2531aea  main -> main` (no force).
- Post-push:
  - `HEAD` == `origin/main` == `2531aea49a1d93748620493dce0a2c904e859384`
  - `git rev-list --left-right --count origin/main...HEAD` → `0  0`
  - `git ls-remote origin refs/heads/main` → `2531aea…`
  - `git branch -r --contains HEAD` → `origin/main` (commit visible on remote)

---

## 6. Validation commands and results (final candidate tree)

All gates run on the exact final tree (the Phase 20 working-tree changes). Toolchain:
cargo/rustc 1.100.0 (stable, per `rust-toolchain.toml`), node v26.12.1,
pnpm 9.15.9, wasm-pack 0.15.1, `wasm32-unknown-unknown` target installed,
ffmpeg 8.0.1, Playwright chromium/firefox/webkit installed.

Rust (CI-equivalent):
| Gate | Command | Result |
|---|---|---|
| Formatting | `cargo metadata … \| xargs cargo fmt --check` (per-member list, vendored excluded) | clean (exit 0) |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | clean (exit 0) |
| Workspace tests | `cargo test --workspace` | **94 passed / 0 failed** |
| Vendored standalone | `cargo test --manifest-path crates/sensme-orig/Cargo.toml` | **6/6** (incl. `vendored_files_match_phase14_pins`, `sha256_impl_matches_nist_vectors`, `public_surface_is_intact`) |

Web build:
| Gate | Command | Result |
|---|---|---|
| Install | `pnpm install --frozen-lockfile` | OK (exit 0) |
| WASM build | `pnpm --filter @moodwave/web wasm` (wasm-pack web target) | OK (exit 0); built `moodwave_wasm_bg.wasm` contains `seek15-1`, `analysisWindowStartMs`, `analysisWindowVersion` |
| TS + Vite | `pnpm --filter @moodwave/web build` (`tsc -b && vite build`) | OK (exit 0); built JS carries the `win-${…analysisWindowVersion}` fingerprint formula |

Playwright gates (13, all against a fresh `vite preview` of the freshly built
`dist`; `MOODWAVE_URL` pinned to that server to avoid stale servers on 4173/4174):
| Gate | Result |
|---|---|
| migration | OK — live fingerprint `psp-orig-0.1.0-frozen\|f32i16-1\|loud2\|win-seek15-1`; stale lib reprocessed; no reprocess on 2nd boot |
| migration-h1 | OK — all 8 safety scenarios (empty lib, success, track failure, retry, cancellation, cancellation retry, persistence failure, persistence retry) |
| decode-degraded | PASS — 6 assertions |
| memory-bound | PASS — see §9 |
| normalizer | OK |
| metadata | OK |
| db-blocked | OK |
| mediasession | OK — full transport matrix (`ok:true`) |
| grid | OK — incl. time-of-day rollover selection |
| marquee | OK |
| mouse | OK |
| mobile | OK |
| fourc-firefox | OK — Firefox import → channel → playing (`ok:true`) |

All 13 gates exited 0. No test, fixture, golden, expected value, hash, or
manifest was rewritten to obtain a green result.

Live CLI provenance probe (non-mutating):
`cargo run -p moodwave-cli -- psp-analyze "fixtures/formats/03 Ghost Of Days Gone By.mp3"`
→ `algorithm: psp-orig-0.1.0-frozen` / `fed=969 chunks=969 runs=969 mask=0x0021
window_start_ms=14994 (window seek15-1)` — matches the audited values.

---

## 7. Frozen-source SHA-256 verification (5 pins)

Direct `sha256sum` of the frozen repo (`decomps/sensme_channels/sensme-orig/`)
versus the vendored production copies (`sensme/crates/sensme-orig/`): all five
MATCH, and equal to the `integrity.rs` Phase 14 pins asserted by
`vendored_files_match_phase14_pins` (passes):

```
Cargo.toml            d22993b07220c07b99b70340851c07f32887b84281b215eb3d7e04af32880c4  MATCH
Cargo.lock            ecbb549a9d4396057d7aac2add0363ba2468626a2413a13d7168a55c795f4f5a  MATCH
src/lib.rs            2145292f9f49e2ac0d4ffe33b1cf3fd78c70e66cc63efff461b67d312c52599a  MATCH
src/tables.rs         f6a23351f895df4efcef8d4865d6e7645894cd3058ef136dd079362c586e49d6  MATCH
src/tables_resample.rs fc65f4c26a659c7a78fe883e9973fe09c874ca699c8720fe24240afac6f5326d  MATCH
```

The five frozen production files remain byte-identical.

---

## 8. `verify_frozen_baseline.py` result

- Pre-commit (dirty tree): frozen side `files_checked: 16, files_matched: 16,
  failures: []`; overall `verdict: FAIL` **only** from the app-tree-dirty guard
  (`app_modified_tracked_files` = exactly the 10 Phase 20 files). Expected.
- Post-commit (clean tracked tree): **`verdict: PASS`, exit 0** —
  `files_checked: 16, files_matched: 16, failures: []`,
  `app_head: 2531aea`, `app_modified_tracked_files: []`.

The frozen repository was not modified and no git repo was initialized there.

---

## 9. Memory-bound measurement

`memory-bound.mjs` on a 10-min 48 kHz stereo MP3 (ffmpeg-generated, 9.2 MB):

```
wasm memory: base 1.3 MB → peak 56.4 MB (analyze delta 55.1 MB, input 9.2 MB)
```

- **Analyze delta = 55.1 MB ≤ 100 MB** (WP-4 acceptance criterion met).
- Analysis intact: `fedChunks = 969`, clean `decodeReport`
  (`skippedPackets = 0`, `decodedPackets > 0`), loudness present (`rms > 0`).
- Gate: **PASS**.

---

## 10. Final implementation invariants (focused review, no changes made)

PCM offset:
- `gapless(false)` applied **exactly once** — single call site
  `crates/moodwave-audio/src/audio.rs:207` in the shared `decode_core` loop; the
  only other `gapless` occurrences are doc comments. No second decode path.
- Offset formula unchanged: `floor(15·rate/1152)·1152`
  (`analysis_window_offset_frames`, `moodwave-psp-orig/src/lib.rs`).
- Offsets verified (tests + arithmetic): 22 050 → 330 624; 32 000 → 479 232;
  44 100 → 661 248; 48 000 → 720 000 frames.
- Offset applied **exactly once** (adapter `PspStream::new` → `resolve_window`);
  streaming decoder retains `[0, offset+prefix)`, adapter slices
  `[offset, offset+prefix)`.
- Analysis window unchanged: `MAX_CHUNKS = 969` × 2048 input frames.
- Short-file clamp (`resolve_window`: `frames ≤ offset → offset 0`) and streaming
  retention cap (`analysis_retention_frames = offset + prefix`, `checked_add`)
  correct; unsupported rates keep full retention and the unchanged
  `UnsupportedRate` rejection path.

Metadata / execution paths (Phase 21 conclusions re-confirmed by the passing
gates + live CLI probe):
- CLI, FFI, WASM, worker, importer, rebuild, and scan/export behavior unchanged
  in shape; `window_start_ms` / `analysisWindowStartMs` propagate end-to-end.
- IndexedDB persistence + reload of `analysisWindowStartMs` (additive optional
  field, no schema bump) — confirmed by the migration/migration-h1 gates.
- CLI↔WASM parity via the shared adapter (streaming-parity tests bit-identical).

Fingerprint / migration:
- Exact fingerprint observed live: `psp-orig-0.1.0-frozen|f32i16-1|loud2|win-seek15-1`.
- `PSP_ENGINE_VERSION = "psp-orig-0.1.0-frozen"` unchanged;
  `PCM_CONVERSION_VERSION = "f32i16-1"` unchanged;
  `ANALYSIS_WINDOW_VERSION = "seek15-1"` additive.
- H-1 migration semantics intact (`App.tsx` unchanged): rebuild only when
  `stored !== fp`; fingerprint written **only** after `res.done && res.errors === 0`;
  all 8 migration-h1 scenarios green.

Existing invariants:
- Five frozen production files byte-identical (§7).
- `LOUDNESS_VERSION = 2` unchanged (`loudness.rs:17`).
- Mono support intact at all four supported rates (parity tests pass).
- WP-3 degraded-decode reporting intact (decode-degraded gate PASS).
- WP-4 bounded-memory behavior intact (memory-bound gate PASS, §9).
- PSP UI/UX not redesigned — only the Options about-line gained the additive
  `window seek15-1` diagnostics text; all UI gates pass.

---

## 11. Final Git status

```
## main...origin/main
?? docs/integration/PHASE17B_REMAINING_FINDINGS_ASSESSMENT.md
?? docs/integration/PHASE19_CONSOLIDATION_MATRIX.json
?? docs/integration/PHASE19_RECONSTRUCTION_CONSOLIDATION_AUDIT.md
```

- `main` == `origin/main` == `2531aea` (0/0).
- No tracked modifications remain; no temporary/generated files remain
  (`pkg`/`dist`/`node_modules` gitignored).
- The 3 pre-existing Phase 17B/19 documents remain intentionally untracked and
  uncommitted (inclusion not separately justified).

---

## 12. Remaining known limitations and deferred findings (unchanged, NOT resolved)

- **Trust frame-573** — unresolved observation; the frame-574 model is applied
  universally with an accepted **±1 MPEG-frame (26.1 ms) fidelity bound**; no
  per-track heuristic. (Phase 21 INFO-1.)
- **Native final-mask ground truth** — unavailable from existing Phase 18B
  captures; end-to-end native classification parity rests on PCM-in alignment
  (`frac_within_1lsb = 1.0` across 30 pair records). (Phase 21 INFO-2.)
- **PPSSPP HLE vs Sony hardware decoder provenance** — remains unresolved
  (unchanged provenance boundary). (Phase 19 §9.4.)
- **Non-MP3 container offset behavior** — a documented extrapolation beyond the
  native MP3/AAC evidence, applied for app-internal consistency.
- **Exact native seek API** (sceMp3Lib vs byte-offset seek) — unknown; only the
  resulting sample position is implemented.
- **Loudness raw-coordinate shift** — ≤ ~2 300 samples of delay/padding;
  `LOUDNESS_VERSION = 2` unchanged; covered by the forced fingerprint rebuild.
- **Phase 21 LOW findings** remain documented: LOW-1 (window provenance not
  exposed on the FFI surface / core storage — feature-vector v2 unchanged),
  LOW-2 (`fixtures/formats/1-04 Worthless Words.mp3` undecodable, pre-existing,
  untracked), LOW-3 (loudness coordinate shift). INFO-3 (untested migration
  edges: app downgrade, concurrent-tab boot) and INFO-4 (empty-`Pcm` `fed=0`,
  unreachable in production) remain as noted.

None of these are described as resolved by this phase.

---

## 13. Phase 23 confirmation

**No Phase 23 work was started.** This phase performed only review, validation,
commit, push, and remote verification of the Phase 20 change set. No new
implementation, investigation, capture campaign, or scope beyond the authorized
commit was undertaken.
