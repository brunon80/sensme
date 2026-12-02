# Phase 17A — Authorized Audit Remediations (C-1, H-1, M-3)

Date: 2026-12-02
Baseline: `8cce13a` (Phase 16) + Phase 17 audit findings
(`docs/integration/PHASE17_POST_INTEGRATION_AUDIT.md`).
Scope: only C-1, H-1, M-3. No other audit findings touched. No frozen-repo
or pinned-file changes.

---

## Files changed

| File | Change |
|---|---|
| `Cargo.toml` | Workspace `exclude = ["crates/sensme-orig"]` + policy comment (C-1) |
| `.github/workflows/ci.yml` | Scoped fmt (explicit per-member list), explicit vendored test step (C-1) |
| `.gitignore` | Ignore `crates/sensme-orig/target/` created by the standalone test run (C-1) |
| `crates/sensme-orig/VENDORED.md` | Documented the lint policy (C-1; not a pinned file) |
| `crates/moodwave-audio/tests/formats.rs` | `cargo fmt` only (C-1) |
| `crates/moodwave-psp-orig/src/lib.rs` | `cargo fmt` + one clippy fix: `map_or(true, …)` → `is_none_or(…)` (C-1) |
| `crates/moodwave-wasm/src/lib.rs` | `cargo fmt` only (C-1) |
| `crates/sensme-orig/tests/integrity.rs` | `cargo fmt` only (our Phase 16 test file, not pinned) (C-1) |
| `apps/web/src/engine/importer.ts` | `rebuildLibrary` returns `RebuildResult { done, errors, cancelled }` (H-1) |
| `apps/web/src/App.tsx` | Fingerprint written only on a clean complete pass, boot + manual rebuild (H-1) |
| `apps/web/src/engine/library.ts` | `onblocked` handling + `isDbUpgradeBlocked()` (M-3) |
| `apps/web/src/main.tsx` | Expose `dbUpgradeBlocked` on the `__moodwave` automation seam (M-3) |
| `apps/web/scripts/migration-h1.mjs` | New H-1 gate (6 scenarios) |
| `apps/web/scripts/db-blocked.mjs` | New M-3 gate (blocked upgrade) |

---

## C-1 — Vendored-code lint policy

**Mechanism (verified, not assumed):**

- `cargo fmt` has **no `--exclude` flag**, and `cargo fmt --all` still formats
  in-workspace path dependencies even when they are excluded from workspace
  membership (verified empirically with `cargo fmt --all --check -v` on cargo
  1.100 / rustfmt 1.11). The audit's proposed `--exclude` for fmt does not
  exist; the CI therefore uses an explicit scoped strategy.
- Workspace `exclude = ["crates/sensme-orig"]` removes the crate from
  `cargo metadata` membership. Clippy's `--workspace` then treats it as a
  non-member path dependency: its lints are no longer promoted by
  `-D warnings` (verified: the 31 vendored lints disappeared; the crate still
  compiles as a dependency).
- CI fmt step now runs over the explicit member list derived from
  `cargo metadata --no-deps` (automatically covers every future app crate,
  never the vendored one):
  `cargo metadata … | python3 … | xargs cargo fmt --check`.
- Because the vendored crate is no longer a workspace member, `cargo test
  --workspace` no longer runs its tests; CI adds the explicit step
  `cargo test --manifest-path crates/sensme-orig/Cargo.toml` (runs the 3
  integrity tests + 3 engine unit tests standalone).
- One genuine app-side clippy lint (`map_or` → `is_none_or` in
  `moodwave-psp-orig`) surfaced once the vendored noise was gone and was
  fixed; it had previously been masked by the vendored errors.
- Policy documented in `VENDORED.md` and in the `Cargo.toml` comment.

**Validation (all executed):** scoped fmt exit 0; `cargo clippy --workspace
--all-targets -- -D warnings` exit 0; `cargo test --workspace` exit 0;
`cargo test --manifest-path crates/sensme-orig/Cargo.toml` exit 0 (3+3
tests); wasm build exit 0; the five pinned files' SHA-256 re-verified
byte-identical to the Phase 14 pins after all changes.

---

## H-1 — Safe migration fingerprint handling

**API:** `rebuildLibrary()` now returns
`RebuildResult { done: boolean; errors: number; cancelled: boolean }`.
`done === true` means every record was processed **and persisted** (each
`updateRecord` awaited) without cancellation — not merely that the loop
ended. `errors` counts per-track analysis/persistence failures (each already
logged via `console.error`).

**Semantics (both call sites — boot migration and Options → rebuild):**
the engine fingerprint is written **only** when `res.done && res.errors === 0`.
All other outcomes leave the stored fingerprint stale, so the next boot
retries the migration; an incomplete pass logs a `console.warn` with
`errors`/`cancelled` for diagnosis. Empty libraries still record the
fingerprint (trivially migrated, no rebuild needed). Reprocessing is
idempotent: already-migrated records are harmlessly re-analyzed with
identical results; user metadata and record ids are untouched (the rebuild
spreads the existing record).

**Test — `apps/web/scripts/migration-h1.mjs` (all pass):**

1. Empty library → fingerprint written, no rebuild.
2. Successful complete migration → fingerprint written, all records frozen.
3. One track fails (corrupt stored bytes) → fingerprint stays **stale**;
   good tracks keep their new results; failed track stays visibly stale.
4. Retry after failure (bytes restored) → completes, fingerprint written.
5. User cancellation (Escape on the rebuild indicator, 11-track library) →
   fingerprint stays **stale**; next boot reprocesses everything and writes
   the fingerprint.
6. Persistence failure before fingerprint write (injected `IDBObjectStore
   .put` throw via `addInitScript`, gated by a localStorage flag) →
   fingerprint stays **stale**; retry completes.

The pre-existing `migration.mjs` gate (happy path + idempotency) still
passes unchanged.

---

## M-3 — IndexedDB blocked-upgrade handling

**Behavior (`library.ts openDb`):**

- `req.onblocked` now fires an actionable `console.error` diagnostic
  ("close other Moodwave tabs…") exactly once (guarded against duplicate
  callbacks) and sets a module state readable via
  `isDbUpgradeBlocked()` / `window.__moodwave.dbUpgradeBlocked()`.
- The open promise is **not** rejected while blocked: if the other tab
  closes, the upgrade proceeds and the existing `onsuccess`/`onerror`
  handlers resolve it normally (state cleared on success). No foreign tab's
  connection is force-closed.
- While the open is pending, every store operation — including
  `setEngineFingerprint` — is queued behind it, so a blocked upgrade cannot
  record a migrated library.

**Test — `apps/web/scripts/db-blocked.mjs` (all pass):** a same-origin
blocker tab opens the DB at v1 and holds the connection; the app tab reports
the blocked state + diagnostic, does not land, keeps stable state; closing
the blocker lets the upgrade proceed, boot completes, the blocked flag
clears, and the v2 stores (`tracks`/`audio`/`meta`) exist intact.

---

## Full validation results (executed)

| Check | Result |
|---|---|
| `cargo test --workspace` | exit 0 |
| Scoped `cargo fmt --check` (metadata member list) | exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| `cargo test --manifest-path crates/sensme-orig/Cargo.toml` | exit 0 (integrity + unit) |
| `pnpm --dir apps/web wasm` (wasm32) | exit 0 |
| `pnpm --dir apps/web build` (tsc + vite) | exit 0 |
| Playwright: grid, normalizer, mediasession, mobile, marquee, mouse, metadata, migration, **migration-h1**, **db-blocked**, fourc-firefox | all exit 0 (11/11) |
| Five vendored SHA-256 pins | byte-identical to Phase 14 |

## Frozen source integrity

All five pinned files re-hashed after every change:
`Cargo.toml d22993b0…`, `Cargo.lock ecbb549a…`, `src/lib.rs 2145292f…`,
`src/tables.rs f6a23351…`, `src/tables_resample.rs fc65f4c2…` — unchanged.
The frozen repo was not touched.

## Remaining limitations

- The blocked-upgrade diagnostic is console + state flag; there is no
  user-visible PSP-style UI for it (out of scope: "do not redesign UI").
- Multi-tab concurrent rebuilds remain uncoordinated (audit L-5, not
  authorized here); results are deterministic and idempotent.
- CI green status on GitHub after this push is the final external
  confirmation of C-1 (local equivalents of every CI command pass).
- GAP-2 (seek) and GAP-6 (mono) remain open, unchanged.
