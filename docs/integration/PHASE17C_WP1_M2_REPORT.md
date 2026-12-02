# Phase 17C — WP-1 (M-2): aarch64 CI coverage labeling

Date: 2026-12-02
Baseline: `0a4a239` (Phase 17A). Scope: M-2 only (per Phase 17B assessment
§4.1 / §8 WP-1). No other findings touched.

## Original finding (M-2)

The aarch64 CI job was labelled `"aarch64 (determinism gate: golden vectors
±1e-4)"`, but the golden-vector gate (`crates/moodwave-audio/tests/golden.rs`)
was removed with the legacy classifier at `8cce13a`. The job actually runs
`cargo test -p moodwave-audio --target aarch64-unknown-linux-gnu` under
qemu-user — decode + PCM-conversion determinism, no golden vectors, no
±1e-4 tolerance. The WASM crate docstring also referenced the removed
"golden-vector gate".

## Files changed

| File | Change |
|---|---|
| `.github/workflows/ci.yml` | Job renamed + coverage comment added; **commands unchanged** |
| `crates/moodwave-wasm/src/lib.rs` | Docstring: `golden-vector gate` → `determinism discipline` (+ pointer to the aarch64 job) |
| `docs/integration/PHASE17C_WP1_M2_REPORT.md` | This report |

Old label: `aarch64 (determinism gate: golden vectors ±1e-4)`
New label: `aarch64 (decode + PCM-conversion determinism)`

The job's steps, target, linker, and qemu runner are byte-identical to before;
no validation was weakened, removed, or skipped. The added comment states the
real coverage (symphonia decode of every format fixture, bytes==file
consistency, pinned f32→i16 vectors on aarch64) and records why the label
changed.

## Stale-reference sweep

Repo-wide grep for "golden" (excluding build dirs). Fixed: the two above.
**Intentionally retained historical references** (per the Phase 17 audit §6
retention rule and the Phase 17B roadmap):

- `fixtures/README.md` — documents the removed `golden_v1.json` flow. This is
  finding **L-2** (deferred cleanup pass), not part of WP-1.
- `docs/ARCHITECTURE.md` (§5, §8, §9) and `docs/TECHNICAL_DECISIONS.md`
  (ADR-016 consequences, ADR-015 area) — pre-Phase-16 architecture/ADR text
  describing the v1 pipeline era; classified "documentation/history —
  retained per audit rules" in the Phase 17 audit.
- `docs/integration/PHASE16_*`, `PHASE17*`, `SENSME_INTEGRATION_DISCOVERY.md`
  — historical phase reports; never rewritten.
- Frozen repo docs/corpora — read-only, untouched.

## Commands executed (all in this session)

| Check | Result |
|---|---|
| Exact aarch64 job command locally (`cargo test -p moodwave-audio --target aarch64-unknown-linux-gnu`, qemu-user runner) | exit 0 — 13 lib + 2 formats tests pass on aarch64 |
| Scoped `cargo fmt --check` (metadata member list) | exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| `cargo test --workspace` | exit 0 |
| `cargo test --manifest-path crates/sensme-orig/Cargo.toml` | exit 0 |
| `pnpm --dir apps/web wasm` (wasm32 build after docstring change) | exit 0 |
| `pnpm --dir apps/web build` | exit 0 |
| Five vendored SHA-256 pins | byte-identical to Phase 14 |
| `phase15/verify_frozen_baseline.py` | PASS |

## Confirmations

- No golden vectors were created, modified, or regenerated (none exist in the
  app repo; the orphaned `fixtures/golden_v1.json` was left in place for the
  L-2 pass).
- No frozen source, manifest, capture, or hash was modified; the frozen repo
  was not written to.
- No CI validation was weakened: the aarch64 job runs the identical command
  set; only its displayed name and an explanatory comment changed.
- The Phase 17B assessment document remains untracked and untouched.
