# Vendored crate: `sensme-orig`

**Source of truth:** `/home/bruno/projects/decomps/sensme_channels/sensme-orig`
— versioned at
[github.com/brunon80/sensme-channels-re](https://github.com/brunon80/sensme-channels-re)
(private repo, path `sensme-orig/` inside it).
**Release:** `sensme-orig-0.1.0-phase14-frozen` (Phase 14 freeze)

This crate is a **verbatim vendored copy** of the frozen, reverse-engineered PSP
SensMe classification engine. It is the only production classification engine in
Moodwave (Phase 16).

## Freeze rule — DO NOT EDIT

The five files below are byte-identical to the Phase 14 frozen release. **Never
modify them.** Any change breaks the bit-exact guarantee against the native
captures and invalidates the release. If the engine must change, that is a new
reverse-engineering phase in the frozen repo, followed by a re-vendor — not an
edit here.

| File | SHA-256 |
|---|---|
| `Cargo.toml` | `d22993b07220c07b99b70340851c07f32f887b84281b215eb3d7e04af32880c4` |
| `Cargo.lock` | `ecbb549a9d4396057d7aac2add0363ba2468626a2413a13d7168a55c795f4f5a` |
| `src/lib.rs` | `2145292f9f49e2ac0d4ffe33b1cf3fd78c70e66cc63efff461b67d312c52599a` |
| `src/tables.rs` | `f6a23351f895df4efcef8d4865d6e7645894cd3058ef136dd079362c586e49d6` |
| `src/tables_resample.rs` | `fc65f4c26a659c7a78fe883e9973fe09c874ca699c8720fe24240afac6f5326d` |

These pins are enforced by `tests/integrity.rs` (pure-std SHA-256, no external
dependency, so the frozen `Cargo.toml` stays byte-identical).

## Lint policy (Phase 17A, C-1)

This crate is **excluded from the Cargo workspace** (`Cargo.toml` →
`exclude = ["crates/sensme-orig"]`) so application lint gates never touch it:

- `cargo fmt` runs over an explicit per-member package list in CI (plain
  `cargo fmt --all` would still format in-workspace path dependencies);
- `cargo clippy --workspace` covers only the maintained crates — the excluded
  path dependency gets capped lints;
- the crate's own tests (integrity pins + 3 engine unit tests) run explicitly:
  `cargo test --manifest-path crates/sensme-orig/Cargo.toml`.

Never "fix" a lint or format diff in the five pinned files: the diff is
expected and the pins outrank the linter.

## What is NOT vendored

Only the production inventory (the five files above) is copied. The frozen
repo's research material stays there and never enters the app:

- `tests/` (native_dsp, selection, query_gate) and `examples/` (e2e9, chain9, …)
  — these depend on the capture corpus and are the L1 engine regression, which
  lives in the frozen repo.
- Capture corpora (`phase9/`, `phase12c/`), golden vectors (`phase12/`), Python
  oracles, EBOOT binaries, decompiles.

The crate's own in-`lib.rs` unit tests (3) are self-contained and run here.

## Known limitations carried from the freeze

- **GAP-6:** the mono input path is implemented but **NOT_EXERCISED** against a
  native capture (the game ignores mono MP3s). Mono is accepted but flagged
  unverified.
- **GAP-2:** the rock→active firing path is **NOT_EXERCISED**.
- **Decoder provenance:** all captures are PPSSPP HLE, not Sony hardware-decoder
  equivalence. The engine is bit-exact *given* the PCM; host-decoded PCM ≠ PSP
  hardware PCM.
