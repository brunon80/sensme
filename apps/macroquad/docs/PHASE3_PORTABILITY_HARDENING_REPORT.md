# Phase 3 — Macroquad PoC Hardening and Cross-Platform Readiness

Date: 2026-12-08. Scope: harden the standalone Macroquad Now-Playing PoC
and establish a trustworthy WSL2 validation baseline. This is **not** a
migration: the production repo (`~/projects/sensme`, HEAD `2531aea`) was
treated strictly read-only and remains untouched (only its four
pre-existing untracked `docs/integration/` files are present, unchanged).
Metal runtime validation was explicitly out of scope (no macOS
environment available); nothing in this report classifies source
inspection as runtime validation. Statuses are **PASS / FAIL / NOT TESTED
/ BLOCKED**.

## 1. Executive summary

| Gate | Status |
|---|---|
| No visual regression vs Phase 2 (6 states, byte-identical PNG+JSON) | **PASS** |
| Determinism (5 repeated captures byte-identical) | **PASS** |
| Resize adaptation (960×544, 640×480 byte-identical vs Phase 2) | **PASS** |
| Unit tests (`cargo test`, 31 tests) | **PASS** |
| Formatting (`cargo fmt --check`) | **PASS** |
| Lints (`cargo clippy --all-targets`) | **PASS** (2 accepted warnings, §10) |
| Native Linux build (debug + release) | **PASS** |
| Interactive runtime (startup/shutdown ×5, clean exit) | **PASS** |
| Runtime keyboard input (real X11 event loop, 5 steps) | **PASS** |
| Runtime mouse input (click stage + click confirm, 2 steps) | **PASS** |
| WASM compile (`cargo check --target wasm32-unknown-unknown`) | **PASS** (compile-only gate) |
| GL backend identification (`--glinfo`) | **PASS** — llvmpipe **software** rendering |
| Shader portability source review (GLSL↔MSL contracts) | **PASS** (source-level; encoded as tests) |
| Metal runtime | **NOT TESTED** (no macOS host — by design) |
| Windows build | **BLOCKED** (no MSVC target/libs, no MinGW in WSL) |
| Hardware-accelerated GL in this WSL2 | **BLOCKED** (no NVIDIA GL stack; DRI3 inactive) |

Key findings: (a) the WSL2 dev machine renders through **llvmpipe
(software)**, not GPU — all visual/perf numbers are conditioned on that;
(b) **miniquad defaults to OpenGL, not Metal, on Apple targets** — the PoC
now requests `AppleGfxApi::Metal` explicitly, otherwise the future macOS
validation would silently run the GL path; (c) all Metal binding
contracts used by the PoC were verified against miniquad 0.4.11 /
macroquad 0.4.16 sources and are now pinned by automated contract tests;
(d) Phase 2 output is bit-exact under the hardened build — zero visual
regression.

## 2. Baseline: Phase 2 artifacts

The Phase 2 report (`docs/PHASE2_MACROQUAD_POC_REPORT.md`) and its
captured artifacts are the regression baseline. Under the Phase 3 build,
all six `--shot` states reproduce **byte-identical** PNG and JSON output
(sha256 match against `shots/poc_*`):

| State | PNG sha256 (first 8) | Result |
|---|---|---|
| idle | `3c76d009` | identical |
| nav25 | `36c308c9` | identical |
| nav50 | `0c281307` | identical |
| nav100 | `bcbfbe11` | identical |
| pending | `bcbfbe11` | identical |
| final | `70319001` | identical |

Resize-adaptation shots (`poc_idle_960x544.png` `97ddef8b`,
`poc_idle_640x480.png` `173538c4`) are also byte-identical. No reference
images were regenerated from the PoC; the Three.js references in
`shots/ref_*` are unchanged from Phase 2.

## 3. WSL2 environment inventory

| Item | Value |
|---|---|
| OS | Ubuntu 26.04.1 LTS (WSL2) |
| Kernel | `6.18.58.1-microsoft-standard-WSL2` |
| CPU | AMD Ryzen 7 9700X (16 logical) |
| RAM | 31 GiB |
| Toolchain | rustc/cargo 1.100.0 (PoC has no `rust-toolchain.toml`; pinned toolchain is a production-repo rule) |
| Display | WSLg X11 (`:0`), also Xvfb for headless runs |
| GL userspace | Mesa 26.0.8-1ubuntu0.8 (see §5) |
| GPU access | **none active** — `/proc/driver/nvidia` absent, no NVIDIA Vulkan ICD; `d3d12_dri.so` + `/dev/dxg` present but WSLg's X server is not DRI3 capable (`LIBGL_DEBUG=verbose` reports “screen 0 does not appear to be DRI3 capable”), so d3d12/zink overrides never activate |

Consequence, stated plainly: **every runtime result in this report was
produced by software rasterization (llvmpipe)**. That validates
correctness (shaders compile, geometry, blending, RT orientation) but
says nothing about GPU timing. This is an environment property, not a
PoC failure.

## 4. Native Linux build and runtime results

- `cargo build` (debug) and `cargo build --release`: **PASS**, no
  warnings from the PoC crate.
- Interactive runs under Xvfb: 3 debug + 5 release (`--glinfo`)
  startups/shutdowns, all clean (no crashes, no GL errors on stderr;
  timeout-killed runs exit 124 as expected, self-terminating runs exit 0).
- Runtime input validation (`tools/x_input_probe.py`, ctypes + libX11,
  no new dependencies): drives the **real miniquad/X11 event loop** with
  synthetic events and reads back the app's `S`-key snapshot. 7/7 steps
  **PASS** under both Xvfb and WSLg `:0`:
  - Right stages `pending=1`; Enter confirms `pos=1`; Left stages
    `pending=0`; Esc cancels (keyboard path).
  - Click on the k=+1 card stages it; clicking the staged card again
    (re-read live rect — the chain re-roots when a candidate is staged)
    confirms it (mouse path).
  - Probe implementation notes (documented in the tool header):
    miniquad sets only `_NET_WM_NAME` (not `WM_NAME`), and
    `XButtonEvent.button` shares the X union slot with `keycode`.

## 5. GL backend and driver identification

New `--glinfo` mode (`src/glinfo.rs`) renders ≥1 frame (GL strings are
only valid after the first swap-buffer, per miniquad's own note) and
prints the live context strings via `dlopen`/`dlsym` of `glGetString` —
no new crate beyond `libc`, which is already in the tree via miniquad
(justification in `Cargo.toml`).

```
gl.vendor  = llvmpipe (LLVM 21.1.8, 256 bits)
gl.renderer = Mesa
gl.version  = 4.5 (Compatibility Profile) Mesa 26.0.8-1ubuntu0.3
gl.glsl     = 4.50
```

Identical under WSLg `:0` and Xvfb. Process maps confirm the load path:
`libGL.so.1.7.0` + `libGLX.so.0` (miniquad's default
`GLXWithEGLFallback`), software rasterizer reached through libGL's
swrast fallback. miniquad loads GL dynamically, so the binary does not
link libGL at build time — relevant for cross-platform packaging.

## 6. WASM compilation results

`cargo check --target wasm32-unknown-unknown`: **PASS** (compile-only
gate, per scope — no browser demo). Dependency audit for the wasm target:
no X11/wayland/GLX/Win32/Cocoa/Metal crates; miniquad selects its wasm
backend. The `libc` dependency added for `--glinfo` is used only inside
`cfg(not(target_arch = "wasm32"))` blocks in `glinfo.rs` (the module
compiles on wasm as a no-op stub) — verified by the passing wasm check.

## 7. Regression gates

Re-run against the Phase 2 baselines, unchanged methodology and
thresholds (not loosened):

- `tools/compare_snapshots.mjs` (geometry, threshold 0.01 on
  progress-matched states): idle/nav100/pending/final **OK**; nav25/nav50
  frame-quantized as in Phase 2 (worst delta `nav50 k=0 rect.x = 24.90`,
  same as Phase 2 — a capture-timing artifact of the reference, not a
  PoC difference).
- `tools/easing_gate.mjs` (transition equivalence): worst field delta at
  solved eased progress **Δ = 0.00000** for nav25 and nav50 — identical
  interpolation and easing.
- Determinism: 5 repeated `--shot idle` runs byte-identical (PNG+JSON).
- New automated tests added in Phase 3 (§12) all pass; total suite 31
  tests, 0 failures.

## 8. Shader portability review

Full source review of `src/shaders.rs` (water/card/clear, GLSL + MSL
each), plus source verification of the miniquad Metal backend
(`miniquad-0.4.11/src/graphics/metal.rs`) and macroquad's packing layer
(`macroquad-0.4.16/src/quad_gl.rs`). Contracts, now pinned by automated
tests (§12):

| Contract | Evidence | Status |
|---|---|---|
| Entry names `vertexShader`/`fragmentShader` | metal.rs `new_shader` | source-verified |
| Vertex attributes mapped by MSL struct **field order** (position, texcoord, color0, normal); `[[attribute(n)]]` ignored | metal.rs `new_pipeline` | source-verified; PoC MSL structs match macroquad's fixed order |
| `color0` is UChar4 normalized ÷255 | metal.rs vertex format table | source-verified; PoC packs bytes — correct |
| Textures bound by index: built-ins @0/@1, customs from @2 (`uCards` @2) | quad_gl.rs binding order | source-verified |
| Uniform packing: `Projection`@0, `Model`@64, `_Time`@128, customs after, in `MaterialParams` order | quad_gl.rs packing | source-verified + **test-enforced** (`water_uniform_contracts_match_across_languages`) |
| MSL `Uniforms` struct field order **is** the byte layout (miniquad Metal ignores `ShaderMeta` for uniforms) | metal.rs | source-verified + test-enforced (incl. card/clear prefix-only test) |
| macroquad's own built-in MSL compensates differently (swapped Model/Projection fields + swapped multiply order) — PoC must **not** copy that quirk | quad_gl.rs built-in shaders | source-verified; PoC structs are correct as-is |
| `_ScreenTexture` “not working for Metal” (macroquad docs) | macroquad docs | not applicable — PoC shaders never sample it |
| RT orientation `flip_y` convention for reflection passes | macroquad `screen_texture` example convention | source-verified; runtime pending macOS (§9) |

GLSL side: all three materials compile and render correctly at runtime
under GL 4.5 compatibility (llvmpipe) — **runtime-validated for GL**.
MSL side: **source-inspected only** (see §9 for the honest status).

## 9. Metal readiness status

- Metal **runtime** validation: **NOT TESTED** — no macOS host in this
  environment. No claim of Metal compatibility is made beyond the
  source-level contract verification in §8.
- **Phase 3 fix (important):** miniquad's `AppleGfxApi` **defaults to
  `OpenGl` on Apple platforms** (“for legacy reasons”, `conf.rs`).
  Without configuration, a macOS build would never exercise the Metal
  backend at all. `window_conf()` now sets
  `platform.apple_gfx_api = AppleGfxApi::Metal` explicitly (ignored on
  non-Apple platforms; Linux keeps its default GLX-with-EGL-fallback).
  This makes the future macOS spike validate the intended backend.
- Residual Metal risks (all runtime-only, to be checked on macOS):
  MSL struct-layout edge cases (e.g. `float uWaves[6]` array stride),
  RT orientation under Metal's texture space, and macroquad's documented
  `_ScreenTexture` caveat (unused here, but relevant if future passes
  need it).

## 10. Architecture and maintainability findings

Reviewed `render.rs`, `camera.rs`, `scene.rs`, `snapshot.rs`,
`slotmodel.rs`, `main.rs`, `tokens.rs`, `tween.rs` (≈2 960 LoC).

- **Frame-loop allocations:** each frame rebuilds card meshes and
  allocates ~36 small `Vec`s (plus macroquad's own batching buffers).
  Acceptable at PoC scale (bench shows 2.07 ms/frame dominated by
  llvmpipe rasterization, not CPU allocation); a production port should
  pool or pre-build these. Documented, not changed — premature for a PoC.
- `draw_order()` allocates a `Vec` per frame — same reasoning.
- `metal_active()` gating in `render.rs` is correct: MSL sources are
  selected by backend at material-load time.
- `camera.rs`: `flip_y` is applied only to the reflection RT camera —
  consistent with the pass design and macroquad's convention.
- Test quality: strong on slot model (reference-JSON driven), camera
  matrices, tween endpoints/midpoints, snapshot shape. Phase 3 closed
  the two gaps: the shadow bake had only a manual dump (now a contract
  test) and the GLSL↔MSL uniform contract had no guard (now two tests).
- Accepted clippy warnings (2): index loops in `slotmodel.rs` tests that
  deliberately mirror the reference JSON structure — clearer as written.

## 11. Performance baseline (documented conditions)

Conditions: release build, Xvfb 640×360, **llvmpipe software
rasterization**, Ryzen 7 9700X. These numbers measure the PoC + software
GL, **not** any GPU.

| Metric | Phase 2 | Phase 3 |
|---|---|---|
| `--bench` release (240 frames) | 2.06 ms/frame | **2.07 ms/frame** |
| `--bench` debug | — | 2.26 ms/frame |
| Idle RSS (release, interactive) | — | ≈137 MiB (VmSize ≈2.7 GiB — llvmpipe virtual reservations) |

The 0.5% bench difference is run-to-run noise; the byte-identical
screenshots prove the pipeline itself is unchanged. A hardware-GL or
Metal baseline requires a machine with a working GPU stack and is
explicitly deferred.

## 12. Changes made in Phase 3

All low-risk, behavior-preserving; visual output verified byte-identical
(§2). No commits were made anywhere (the PoC directory is not a git repo).

1. `src/glinfo.rs` + `--glinfo` mode — live GL string probe
   (dlopen/dlsym, no new crate beyond `libc`).
2. `Cargo.toml` — `libc = "0.2"` with justification comment (already in
   the tree via miniquad).
3. `src/main.rs` — `window_conf()` now requests
   `AppleGfxApi::Metal` (§9); window title unchanged.
4. `src/render.rs` — replaced the manual `dump_shadow_texture_for_inspection`
   diagnostic with the deterministic `shadow_bake_alpha_profile` contract
   test (peak ≈0.6α, symmetric, monotone decay — matches the DOM
   `0 8px 40px rgba(0,0,0,.6)` reference); clippy cleanups (no behavior
   change).
5. `src/scene.rs` — `repeated_transitions_stay_stable`: 300
   deterministic pseudo-random navigation ops with per-frame invariant
   checks (bounded pos/pending, finite tweens, opacity ∈ [0,1], positive
   scale) and exact settle after quiescence.
6. `src/shaders.rs` — two contract tests:
   `water_uniform_contracts_match_across_languages` (GLSL set ↔
   `MaterialParams` names/types/array counts; MSL field order =
   packing order) and
   `card_and_clear_msl_have_only_the_fixed_prefix`.
7. `tools/x_input_probe.py` — runtime keyboard+mouse validation through
   the real X11 event loop (§4); `tools/README.md` updated.
8. `README.md` — status and `--glinfo` documented.

Suite grew 27 → 31 tests; all pass.

## 13. Risks and open issues

- **Metal runtime is entirely unvalidated** (§9). The source-level
  contract work reduces but does not eliminate risk; array-struct layout
  and RT orientation under Metal are the likeliest first failures.
- **Software-GL-only evidence.** Every pixel and timing number here is
  llvmpipe. Shader compile strictness (e.g. precision qualifiers) and
  float behavior can differ on hardware; a hardware-GL run on Linux is
  still outstanding even without macOS.
- **Windows is BLOCKED here** (no `x86_64-pc-windows-msvc` std, no
  MinGW). miniquad's Windows backend is unchanged by the PoC, but this
  remains an untested platform in the matrix.
- WASM gate is compile-only; runtime behavior (WebGL1 via miniquad,
  shader dialect) is untested by design this phase.
- Frame-loop allocations (§10) are fine for a PoC, a known cost item for
  any future production port.

## 14. Recommended next step

A **macOS validation spike** (the only way to close the Metal question):
build on Apple Silicon, run the interactive app + `--shot` states, and
compare against the existing `shots/ref_*` references with the same
gates. The PoC is now correctly configured to select Metal (§9). Success
criteria: all three materials compile under MSL, the six states match
the Phase 2 comparison tolerances, and RT orientation is correct. If
`float uWaves[6]` or RT orientation fail, they are the two known
suspects (§9). Secondary, cheaper step if no macOS host is available:
one hardware-GL Linux run (any machine with a working Mesa/EGL GPU
stack) to de-risk the software-renderer blind spot.
