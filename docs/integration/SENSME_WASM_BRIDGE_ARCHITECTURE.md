# SensMe Integration — Rust/WASM Bridge Architecture (Phase 15)

Design only. No bindings, crate-type changes, or dependencies were added
anywhere. The frozen crate was not modified.

---

## 1. Constraints

1. The frozen `sensme-orig` crate is **immutable** (Phase 14 baseline, hashes
   verified). It is an `rlib` with no `cdylib`, no `extern "C"` boundary, no
   error type, and a public `Session.mem` field.
2. The application must consume it **only** through a clearly defined WASM
   boundary; research artifacts (captures, golden vectors, Python tools) stay
   out of the app.
3. The app already has a working WASM pattern: `wasm-pack --target web` on
   `crates/moodwave-wasm` → `file:` dependency → module worker →
   `serde-wasm-bindgen` typed results (`apps/web/src/engine/worker.ts`).
4. AGENTS.md §2: one core, many shells; shells never duplicate logic.

## 2. How the frozen crate enters the app workspace

The frozen repo is not a Git repo and lives outside the app; a cross-repo
`path =` dependency would break CI, portability, and the app's reproducibility
rules. **Recommended: vendor the five-file production inventory verbatim** as a
new workspace crate `crates/sensme-orig/` (exact byte copies of `src/lib.rs`,
`src/tables.rs`, `src/tables_resample.rs`, `Cargo.toml`, `Cargo.lock` entries),
with:

- a build-time **hash verification test** in the app workspace that re-hashes
  the vendored files against the Phase 14 manifest values
  (`2145292f…`, `f6a23351…`, `fc65f4c2…`, `d22993b0…`, `ecbb549a…`);
- a `FROZEN` banner comment file (`VENDORED.md`) recording release ID, source
  path, and the rule that any change requires a new authorized phase;
- the frozen crate's own `tests/` **not** copied (they depend on capture
  fixtures that must not move); engine-level regression stays in the frozen
  repo (see TEST PLAN).

Alternative considered: git-subtree/submodule of a new repo carved from the
frozen crate — heavier process, same outcome; vendoring + hash test is the
smallest viable mechanism that preserves auditability.

## 3. Layering

```
crates/sensme-orig          frozen engine (vendored, immutable, no deps changes)
        ▲
crates/moodwave-psp-orig    NEW thin adapter (pure Rust, no wasm deps):
        │                     - PCM contract validation (rate/channel gate)
        │                     - whole-track + streaming analyze functions
        │                     - typed error enum (thiserror)
        │                     - category-ID → app Channel mapping (PSP_TO_CORE)
        │                     - feature-vector v2 assembly
        ▲
   ┌────┴─────┐
moodwave-wasm  moodwave-ffi / moodwave-cli (Phase 5 shells)
(wasm-bindgen)  (native shells use the adapter directly — no WASM)
```

The adapter is where all integration logic lives, so desktop/mobile shells
reuse it natively without a WASM layer.

## 4. Boundary options compared

### Option A — wasm-bindgen (extend the existing pattern)

- Ergonomics: ✅ typed `Result<JsValue, JsError>` + `serde-wasm-bindgen`,
  exactly like `psp_analyze_and_classify` today.
- Memory transfer: ✅ `&[u8]`/`&[i16]` slices copied in one call; for
  streaming, `&[i32]` chunk copies (4 KB/chunk — negligible).
- TypeScript: ✅ generated `.d.ts` from the crate; matches existing worker
  typing.
- Worker compat: ✅ proven in this app today (module worker + `?url` wasm).
- Build: ✅ existing `pnpm wasm` script pattern (`wasm-pack --target web`).
- Overhead: one memory copy per call (bytes in, small result out). Acceptable.

### Option B — explicit C ABI (`extern "C"` + JS glue)

- Smallest code inside the frozen crate — but the frozen crate **cannot be
  changed**, so the ABI would live in a wrapper crate anyway.
- Manual memory: JS writes PCM into exported linear memory; ownership bugs,
  no type safety, hand-written `.d.ts`, no serde.
- Only justified for embedding into non-JS hosts or extreme copy
  optimization. Neither applies: PCM is copied once either way, and all JS
  hosts are browsers.

### Option C — custom minimal wrapper (hand-rolled JS ↔ wasm, no wasm-bindgen)

- Full control, tiny binary, but hand-maintained glue, manual lifetime
  handling, and a **second** WASM toolchain pattern diverging from the app's
  existing one. Higher long-term maintenance for zero practical gain at this
  data volume.

### Recommendation — **Option A transport + Option C API discipline**

Use wasm-bindgen (the app's established toolchain) but expose a deliberately
small, explicit adapter API — not the frozen crate's raw surface:

- **Never** expose `Session.mem`, `debug_*`, `set_*`, or table internals.
- Every entry returns a typed result; the boundary maps the frozen crate's
  `None`/`0`/empty conventions to explicit errors.

## 5. Proposed adapter API (design; Phase 16 implements)

```rust
// crates/moodwave-psp-orig/src/lib.rs (design sketch)
pub struct Pcm { pub sample_rate: u32, pub channels: u8, pub samples: Vec<i16> }

#[derive(thiserror::Error)]
pub enum PspError {
    UnsupportedRate(u32),          // rate ∉ {22050,32000,44100,48000}
    UnsupportedChannels(u8),       // ∉ {1,2}
    TooShort { chunks: usize },    // < 1 full 1024-word chunk → mask would be 0
    // decode errors come from the decode layer, not here
}

pub struct PspOutcome {
    pub mask: u32,                 // frozen DB-column bit layout, verbatim
    pub kind2: Vec<i32>,           // category IDs 0–4 (record_query(2))
    pub kind3: Vec<i32>,           // category IDs 5–12 (record_query(3))
    pub pairs: [i64; 20],          // debug_pairs — feature-vector v2 payload
    pub runs: i32, pub chunks: i32,
}

/// Whole-track (default): validate → NativeChain::new → Session::configured →
/// push_chunk_native loop → record_open_backfill → mask + queries.
pub fn analyze_pcm(pcm: &Pcm) -> Result<PspOutcome, PspError>;

/// Streaming form for progress/yielding: opaque handle retains
/// Session + NativeChain; push N chunks per call; finalize once.
pub struct PspStream { /* Session + NativeChain, private fields */ }
impl PspStream {
    pub fn new(pcm: &Pcm) -> Result<Self, PspError>;
    pub fn push_chunks(&mut self, n: usize);        // deterministic either way
    pub fn finish(self) -> PspOutcome;
}

/// Category IDs → app channel scores (binary), using PSP_TO_CORE — fixes the
/// bit-layout mismatch documented in DISCOVERY §4.3 by construction.
pub fn channel_scores(out: &PspOutcome) -> [f32; 13];
```

wasm-bindgen surface (in `moodwave-wasm`, replacing the current PSP path):

```rust
#[wasm_bindgen] pub fn psp_analyze_and_classify(label: &str, bytes: &[u8])
    -> Result<JsValue, JsError>;      // same JS signature as today
#[wasm_bindgen] pub fn psp_contract_meta() -> JsValue; // release id + version pins
```

- The JS signature stays identical → `worker.ts`/`engine.ts` unchanged.
- Internals: decode (Option 1 decoder) → `Pcm` → `analyze_pcm` →
  `channel_scores` → existing `AnalysisResult` JSON (feature vector v2:
  20 pairs + mask + runs + chunks).
- `algorithm_version` becomes a new pin, e.g. `psp-orig-0.1.0-frozen`, and
  `contract_meta.pspAlgorithmVersion` reports it (drives re-analysis, see
  PERSISTENCE doc).

## 6. Memory ownership across the boundary

- File bytes: JS `Uint8Array` → copied into wasm heap per call (today's
  behavior; keep). Freed when the wasm call returns (wasm-bindgen glue).
- PCM i16 buffer: built **inside** wasm from the bytes (no second JS copy).
- `Session`/`NativeChain`: owned by the adapter; for streaming, held in a
  `Vec<PspStream>` registry keyed by an opaque `u32` handle (wasm-bindgen
  `Option` class semantics also work); explicit `finish`/`cancel` frees them.
- Results: small (`u32` + ≤13 IDs + 20 i64) → serialized out, no retained
  wasm-side state after `finish`.

## 7. Error mapping at the boundary

| Frozen convention | Boundary translation |
|---|---|
| `native_rate_index → None` | pre-checked → `JsError("unsupported rate {r}")` |
| `analyze_native` returns `0` | only reachable after pre-validation when gate blocks or <1 chunk → distinguish via `PspOutcome` fields (`chunks == 0` vs gate-blocked `pairs` present) |
| `polyphase_resample` empty vec | unreachable after rate pre-check |
| panics | existing `catch_unwind` + `console_error_panic_hook` pattern kept |

## 8. Why not modify the frozen crate (rejected alternatives)

- Adding `crate-type=["cdylib"]` + `#[no_mangle]` to `sensme-orig`: forbidden
  (Phase 14 freeze) and unnecessary — a wrapper crate compiles the rlib into
  its own cdylib.
- Forking the crate with fixes (e.g. error types): forbidden; the wrapper
  supplies all ergonomics.

## 9. Bundle size / performance notes (labeled estimates)

- Frozen crate is pure integer code + tables; tables dominate size
  (`tables.rs` + `tables_resample.rs` ≈ 2 000 lines of const arrays;
  estimated wasm contribution **~150–400 KB**, estimate only — measure in
  Phase 16).
- Per-chunk boundary cost (streaming): 4 KB copy + ~1024-word processing —
  negligible vs. decode cost.
- Whole-track `analyze_native` on 3 min ≈ 3 876 chunks (22 050 words/s ×
  180 s ÷ 1024); synchronous runtime unknown (no benchmark run in Phase 15 —
  deliberately not claimed); streaming form exists precisely so the worker
  can yield between chunk batches regardless.
