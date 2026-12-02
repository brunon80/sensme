# Phase 17C — WP-2 (M-4): sample-rate parity coverage

Date: 2026-12-02
Baseline: `ee9ce1e` (Phase 17C WP-1). Scope: M-4 only (per Phase 17B
assessment §4.2 / §8 WP-2). Tests only — no production behavior changed.

## Original finding (M-4)

Adapter parity tests exercised only 44 100 Hz (`sine_stereo(44_100, …)`
fixtures): streaming-vs-whole at 3 s, short-clip-vs-`analyze_native` at 2 s,
window cap at 60 s whole-track only. No parity at 22 050 / 32 000 / 48 000,
no batched stream straddling the 969-chunk cap, no mid-feed-drop state
isolation test.

## Rate list verification

Supported rates verified against the frozen contract before writing tests:
`sensme_orig::native_rate_index` accepts exactly **{22050, 32000, 44100,
48000}** (`sensme-orig/src/lib.rs:1443`); the adapter gates on the same
function (`PspStream::new`). No other rates were added.

## Files changed

| File | Change |
|---|---|
| `crates/moodwave-psp-orig/src/lib.rs` | New parity matrix in `mod tests` (5 new tests + helpers); existing tests untouched |
| `docs/integration/PHASE17C_WP2_M4_REPORT.md` | This report |

## Coverage added

For **each of the four supported rates**, differential parity between the
three execution paths — whole-track (`analyze_pcm`), batched streaming
(`PspStream` + `push(batch)`), and the frozen `analyze_native`:

1. `parity_short_stereo_all_rates_matches_analyze_native` — 2 s stereo
   clips, batch 7. Below the window: whole == streamed on every contract
   value, and `engine_mask == analyze_native(...)`. The 2 s frame counts are
   not multiples of any chunk period (1024 words @22 050; 1486 in-frames
   @32 000; 2×1024 out-words @44 100 FIR; 2229 in-frames @48 000), so every
   rate also exercises the **partial trailing chunk** (tail-drop) semantics.
2. `parity_long_stereo_all_rates_straddle_window_cap` — 50 s stereo clips,
   batch 13. 50 s yields 1076 full chunks at every rate (> 969), so the cap
   engages (`fed_chunks == MAX_CHUNKS`) and whole == streamed **across the
   969-boundary** with a non-trivial batch size.
3. `parity_short_mono_all_rates_matches_analyze_native` — the other
   contract-supported channel count (adapter accepts 1/2; `analyze_native`
   accepts `channels=1`). Differential parity only + `mono_unverified` flag
   asserted. **Does not close GAP-6** (no native mono capture exists).
4. `parity_long_mono_all_rates_straddle_window_cap` — mono long clips.
5. `dropped_stream_leaves_no_state_affecting_later_analysis` — a partially
   fed `PspStream` dropped without `finish()` cannot perturb a subsequent
   analysis at any rate (state isolation).

## Fixture and comparison methodology

- Deterministic generated fixtures only (`sine_stereo` / new `sine_mono`:
  440 Hz sine, phase-locked to the rate, i16 via `as` cast — no RNG, no
  file I/O, bit-identical across runs/platforms).
- **Same PCM input** drives all compared paths in every test.
- **No hardcoded expected masks or values**: every assertion is
  differential (path A vs path B on identical input). No goldens created or
  regenerated. Per-rate engine correctness against native captures remains
  in the frozen repo corpus (GAP-4/5/6 capture validation); these tests pin
  that the adapter drives the engine identically on every path.
- Compared contract surface: `mask`, `engine_mask`, `pairs` (all 20 i64),
  `runs`, `chunks`, `fed_chunks`, `kind2`, `kind3`, `window_ms`,
  `fallback_applied`.

## Results

- `cargo test -p moodwave-psp-orig`: **17 passed, 0 failed** (12 pre-existing
  + 5 new; all new parity tests pass on first execution — no discrepancies
  found between paths at any rate).
- `cargo test --workspace`: exit 0.
- Scoped `cargo fmt --check` (member list): exit 0.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0.
- `cargo test --manifest-path crates/sensme-orig/Cargo.toml`: exit 0.
- `pnpm --dir apps/web wasm`: exit 0; `pnpm --dir apps/web build`: exit 0.
- Playwright gates (11): grid, normalizer, mediasession, mobile, marquee,
  mouse, metadata, migration, migration-h1, db-blocked, fourc-firefox — all
  exit 0.
- Five vendored SHA-256 pins: byte-identical to Phase 14
  (`d22993b0…`, `ecbb549a…`, `2145292f…`, `f6a23351…`, `fc65f4c2…`).
- `phase15/verify_frozen_baseline.py`: 16/16 frozen files matched,
  `failures: []`. (The script's `verdict` field additionally flags uncommitted
  app-tree changes as a checkpoint guard; it returns to PASS once this
  work package is committed — the frozen repo itself was never written.)

## Limitations

- Fixtures are synthetic sines, not real audio: they pin path-equivalence,
  not acoustic behavior. That is the finding's scope (M-4 is a coverage gap,
  not a fidelity gap).
- Mono parity is differential only; GAP-6 (native mono evidence) remains
  open and untouched, and the `mono_unverified` flag stays asserted.
- No new claim of PSP hardware fidelity is made or implied; the
  `analyze_native` comparisons are against the reconstruction's own
  capture-validated entry point, not against hardware.

## Confirmations

- No golden vectors, captures, manifests, hashes, or frozen sources were
  created or modified; the frozen repo was not written to.
- Analysis window semantics, chunk rules, PCM conversion, channel mapping,
  gate fallback, feature-vector layout, and IndexedDB behavior are unchanged
  (test module only).
- The Phase 17B assessment document remains untracked and untouched.
