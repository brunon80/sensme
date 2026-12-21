# Phase 5 — Native Windows GPU Validation

Date: 2026-12-08. Scope: build and run the existing Macroquad Now-Playing
PoC as a **native Windows executable** and verify genuine hardware-
accelerated rendering on the machine's RTX 5070. Platform validation,
not a migration.

**Outcome: the PoC builds and runs natively on Windows with the RTX 5070
as the active OpenGL renderer, with no rendering regressions.** Final
recommendation: **A — Native Windows GPU validated** (§14).

Statuses used: **PASS / FAIL / NOT TESTED / BLOCKED**. Source inspection
is never reported as runtime validation.

## 1. Executive summary

| Gate | Status | Evidence |
|---|---|---|
| Native MSVC build (`x86_64-pc-windows-msvc`) | **PASS** | §4 |
| Hardware GL active (RTX 5070 renderer, in-process evidence) | **PASS** | §5, §6 |
| GLSL shaders compile and render on NVIDIA driver | **PASS** | §7 |
| Geometry regression vs Phase 2/3 references (6 states + 2 resizes) | **PASS — byte-identical JSON** | §8 |
| Pixel regression | **Expected platform difference** (AA edges only) | §8 |
| Input & interaction (keyboard, mouse, resize, focus, repeat-nav) | **PASS 10/10** | §9 |
| Determinism across runs (shots) | **PASS — byte-identical** | §8 |
| Unit + stress tests on Windows (31, incl. 300-op stress) | **PASS** | §11 |
| Linux/WASM compatibility preserved | **PASS** | §11 |
| Unbounded frame-rate benchmark (raw GPU frame time) | **BLOCKED** (driver vsync, §10) | §10 |
| Metal runtime | **NOT TESTED** (unchanged, out of scope) | §13 |

## 2. Windows environment and toolchain

Verified before any change (no assumptions from the WSL side):

| Item | Value |
|---|---|
| OS | Windows 10.0.26300.10075, AMD64 |
| Session | interactive console session, user `bruno` (id 1) |
| CPU | AMD Ryzen 7 9700X (16 logical) |
| GPU | NVIDIA GeForce RTX 5070, driver 32.0.16.2147 (GL driver 621.47) |
| Display | 1920×1080 @ 74 Hz (single monitor) |
| Native OpenGL ICD | `nvoglv64.dll` (42.5 MB) in DriverStore `nv_dispi.inf_amd64_da51e5796702c926`; `opengl32.dll` 10.0.26100.9818 (standard loader) |
| MSVC | VS 18 Build Tools (`VC\Tools\MSVC`), Windows SDK 10.0.26100.0 — **already installed** |
| Rust | **was not installed** (no rustc/cargo/rustup, no `%USERPROFILE%\.cargo`/`.rustup`). Installed with user approval via `winget install Rustlang.Rustup` → rustup 1.29.3, `stable-x86_64-pc-windows-msvc`, rustc 1.100.1. Contained to `%USERPROFILE%\.cargo`/`.rustup`; reversible via winget uninstall. |

Filesystem boundaries: the WSL tree (`/home/bruno/projects/sensme-
macroquad-poc`) is visible from Windows only as a 9P network path
(`\\wsl.localhost\...`). Per the phase brief, the native build was done
on a **Windows-local copy** at `C:\Users\bruno\projects\sensme-
macroquad-poc-win` (rsync'd from the canonical WSL tree; the WSL tree
remains the single source of truth). No cross-repo dependencies,
symlinks or shared workspace configuration were introduced. The
production repo was not touched (§11).

## 3. Build configuration

- Target: `x86_64-pc-windows-msvc` (preferred MSVC toolchain, available;
  no GNU fallback needed).
- **Dependency versions unchanged**: macroquad 0.4.16, miniquad 0.4.11,
  same `Cargo.lock`. No upgrades.
- `rust-toolchain.toml`: none in the PoC (standalone), so rustup's
  default stable-msvc was used on Windows; the WSL side keeps its own
  toolchain.
- Build driven by `build_win.bat` (vcvars64 + `cargo build --release`).

## 4. Native executable build results

- `cargo build --release` on Windows: **PASS** (first full build 21.3 s;
  incremental <1 s). No warnings after the §12 `libc` scoping fix.
- `cargo test` on Windows: **PASS** (31/31, §11).
- `cargo fmt --check` on Windows: **PASS**. `cargo clippy`: same two
  pre-existing warnings as Linux (loop-index style), no new ones.
- WASM check: kept on the Linux side (the Windows rustup install has no
  `wasm32-unknown-unknown` target; installing it would have been unused
  surface — WASM validation is Linux-side per the platform architecture
  in §10 of the brief). **NOT TESTED on Windows, PASS on Linux.**

## 5. Actual rendering backend evidence

Captured from the PoC process itself via `--glinfo` (rendering ≥1 frame
first, then reading `glGetString` from the live context):

```
gl.vendor  = NVIDIA Corporation
gl.renderer = NVIDIA GeForce RTX 5070/PCIe/SSE2
gl.version  = 3.1.0 NVIDIA 621.47
gl.glsl     = 1.40 NVIDIA via Cg compiler
```

Backend: miniquad's Win32 + WGL path (window + classic `opengl32`
context; miniquad has no EGL/ANGLE path on Windows).

Process-module evidence from a running interactive instance
(`Get-Process.Modules`):

```
opengl32.dll
GLU32.dll
nvoglv64.dll      ← NVIDIA's OpenGL ICD, mapped into the PoC process
```

`nvoglv64.dll` being mapped in-process is the decisive proof: the
NVIDIA ICD is servicing this process's GL calls. Idle RSS ≈ 98 MB
(vs ≈ 137 MB under llvmpipe on Linux — the software rasterizer's
tables are gone).

**Verdict: the active renderer is the RTX 5070 in hardware.** Five
repeated `--glinfo` runs all reported the NVIDIA renderer (§11).

## 6. GPU and driver identification

| Item | Value | Source |
|---|---|---|
| GPU model | NVIDIA GeForce RTX 5070 | `Win32_VideoController` **and** the PoC's own `gl.renderer` string |
| Windows display driver | 32.0.16.2147 | `Win32_VideoController.DriverVersion` |
| OpenGL driver | 621.47 (in `gl.version`) | PoC process |
| OpenGL ICD file | `nvoglv64.dll` in DriverStore | filesystem + process module list |

The GPU named by the OS and the GPU named by the rendering process
match — no Microsoft software renderer (`GDI Generic`) and no secondary
adapter was selected.

## 7. Shader validation

The Windows runtime selects the **GLSL** implementation
(`shaders::active_language()` returns GLSL on all non-Apple targets;
Windows has no Metal path and none was attempted). The MSL sources and
the explicit `AppleGfxApi::Metal` selection are untouched (§13).

Runtime-validated on the NVIDIA driver (621.47):

- **Compilation**: all three materials (water, card, clear) compile —
  the `#version 100` (GLSL ES 1.00) sources are accepted by NVIDIA's
  desktop driver; every shot/bench/interactive run rendered without a
  single shader error in stderr logs.
- **Uniform init, attribute layout, texture sampling**: correct output
  proven by the byte-identical geometry JSON and the pixel analysis in
  §8 (a wrong uniform/layout would move geometry, not just AA edges).
- **Premultiplied-alpha blending & RT orientation**: card reflections,
  baked shadow and backdrop crop render in the right orientation and
  with correct compositing — same evidence as above, identical to the
  Linux baselines within rasterization noise.
- **Water animation on GPU**: two idle shots at `--water-t 6.0` vs
  `12.0` differ in 24.65 % of channels (mean Δ 7.2) — the water shader
  is animating on the GPU, not frozen.
- **Determinism**: two runs at the same water time produced
  **byte-identical PNGs** — NVIDIA's rasterization is deterministic
  across runs at this scene.

## 8. Visual regression comparisons

Method: the frozen Phase 2/3 references in `shots/` were **not**
regenerated and no threshold was changed. Windows captures live in
`shots_win/win_*` (new directory, baselines untouched). Gates:
`win_json_gate` (JSON equality), `compare_snapshots.mjs` (geometry vs
Three.js reference, unchanged), `easing_gate.mjs` (unchanged), plus a
new per-channel PNG differ for classification.

| Artifact | Result | Classification |
|---|---|---|
| `win_{idle,nav25,nav50,nav100,pending,final}.json` | **byte-identical** to `poc_*.json` | **Exact match** (slot model, tweens, rects are platform-independent) |
| Resize JSONs (960×544, 640×480) | canvas identical, card geometry identical | **Exact match** |
| `compare_snapshots.mjs` | worst delta `nav50 k=0 rect.x = 24.90` (unchanged) | frame-quantized reference artifact, as in Phases 2–4 |
| `easing_gate.mjs` | Δ = 0.00000 at solved eased progress | **Numerically equivalent** |
| PNGs, all 8 states | mean Δ 0.18–0.31/channel; **interior max Δ = 3**; every Δ>16 channel is adjacent to another differing channel (edge-adjacent ratio 1876/2094 at idle); deltas form thin outlines along card edges, text AA and the water line | **Expected platform difference** (GPU vs llvmpipe rasterization/antialiasing) |
| Water animation check (t=6 vs t=12) | 24.65 % channels differ | **Expected behavior** (animation active) |

Classification rationale: a rendering **regression** would move
geometry (JSON would differ), flip orientation, or change solid-region
colors. None of that happens: geometry is bit-exact, interiors match
within ±3/255 (float-path rounding), and all large deltas are confined
to antialiasing boundaries — the known difference between NVIDIA's
rasterizer/AA and llvmpipe's. Font rasterization is not a factor (the
PoC renders no text). DPI: `high_dpi: false`, 100 % scaling, logical
480×272 model preserved; resize scenarios exercised 960×544 and
640×480 with identical geometry.

## 9. Input and interaction results

New tool: `tools/input_probe_win.ps1` (counterpart of
`x_input_probe.py`). It drives the interactive binary's real Win32
event loop with posted `WM_KEYDOWN/WM_KEYUP/WM_LBUTTONDOWN/
WM_LBUTTONUP` messages and asserts semantics through the app's own
`S`-key snapshot.

Environment note (documented, not worked around): `SendInput` from a
process launched out of a WSL shell does not reach the console-session
window (verified: injection returns success, window is foreground, its
queue receives nothing — session-attachment restriction). PostMessage
targets the window's queue directly and still exercises the app's full
input path (vk/scancode decoding, hit-test, transitions); only OS-level
input routing is bypassed. Physical-device input on the console itself
was not automated.

Results: **10/10 PASS**

| Check | Status |
|---|---|
| Baseline (pos=0, no pending) | PASS |
| Right → pending = pos+1 | PASS |
| Enter → pos advances, pending cleared (two-step confirm) | PASS |
| Left → pending = pos−1 | PASS |
| Escape → pending cleared | PASS |
| Mouse click re-stages the clicked side card (pending 1→2, aimed from live snapshot geometry) | PASS |
| Window resize absorbed (renderer.resize + set_aspect; snapshot valid) | PASS |
| Focus loss (minimize) and restoration → input still works | PASS |
| Repeated navigation (10× Right) settles | PASS |
| Process alive through all interactions | PASS |

520 ms transition timing is enforced by the shared simulation code and
was re-exercised through every keyboard step above (each check waits
past the transition and asserts the settled state). No platform-specific
input corrections were needed in the PoC source.

## 10. Performance measurements

Conditions: native release build, `x86_64-pc-windows-msvc`, rustc
1.100.1, RTX 5070 / driver 621.47, 480×272 window, 74 Hz display,
240-frame `--bench` loop (unchanged methodology; warm-up frame included
in the sample; per-frame percentiles added this phase).

| Run | Renderer | avg | median | p95 | p99 |
|---|---|---|---|---|---|
| Phase 5 #1 | RTX 5070 (vsync-locked) | 13.38 | 13.33 | 13.55 | 13.73 |
| Phase 5 #2 | RTX 5070 (vsync-locked) | 13.37 | 13.33 | 13.50 | 13.57 |
| Phase 5 #3 | RTX 5070 (vsync-locked) | 13.33 | 13.33 | 13.52 | 13.61 |

**These numbers are presentation pacing, not GPU frame cost.** The
distribution is pinned at 13.33 ms = 1/75 s (the panel reports 74 Hz;
the driver paces at 75): the NVIDIA driver applies vsync to the
swap-chain and miniquad 0.4.11 never calls `wglSwapIntervalEXT` and
exposes no vsync control, so the loop is blockingly paced. Disabling it
would require a driver-profile change on the host — a global system
change this phase does not permit. **Raw hardware frame time: BLOCKED.**

Historical software baselines (llvmpipe, indirect GLX, Xvfb): Phase 2
2.06 ms, Phase 3 2.07 ms, Phase 4 2.01 ms. **No performance comparison
is made** — different renderers, different presentation paths,
different measurement environments. What the hardware numbers *do*
show: the GPU path sustains the full 74 Hz refresh with a tight
distribution (p99 within 3 % of median) — no stalls, no driver hitches,
no frame-time outliers across 720 measured frames.

## 11. Stability and test results

- `cargo test` on **Windows**: 31 passed, 0 failed — includes the
  300-operation repeated-transition stress
  (`scene::tests::repeated_transitions_stay_stable`).
- `cargo test` on **Linux** (after all Phase 5 source changes): 31
  passed; `cargo fmt --check` clean; clippy unchanged (2 pre-existing
  warnings); `cargo check --target wasm32-unknown-unknown` clean —
  **Linux and WASM compatibility preserved**.
- Linux shot gate re-run: all six states byte-identical to the frozen
  baselines (the `glinfo`/bench/libc changes did not alter rendering).
- Startup/render/shutdown stress on Windows: 5 × `--glinfo` runs (all
  reported the NVIDIA renderer, all clean exits) + 3 × interactive
  cycles (window created, 4 s run, killed; RSS 98 MB every cycle —
  flat, no growth signal) + 8 shot runs (all exit 0, deterministic).
  No shader failures, no RT corruption, no texture-upload errors.
- Production repo: untouched — HEAD `2531aea`, still exactly the four
  pre-existing untracked `docs/integration/` files. **No commits or
  pushes anywhere.**

## 12. Platform-specific changes

All inside the standalone PoC; none touch shared rendering or slot-model
logic:

1. `src/glinfo.rs` — **bug fix**: `GL_VENDOR`/`GL_RENDERER` constants
   were transposed in Phases 3–4 (`0x1F00` is VENDOR, `0x1F01` is
   RENDERER). The quoted `gl.vendor`/`gl.renderer` lines in the
   Phase 3/4 reports were therefore swapped; their conclusions are
   unaffected (the renderer string named the software rasterizer
   either way). Corrected here and in §5 of this report.
2. `src/glinfo.rs` — Windows resolution path: `GetModuleHandleW`/
   `LoadLibraryExW`/`GetProcAddress` on `opengl32.dll` (the same
   module miniquad already loads), declared directly — no new
   dependency. Linux dlopen path unchanged.
3. `Cargo.toml` — `libc` moved to `[target.'cfg(unix)'.dependencies]`
   (it is only used by the Unix dlopen path; removes a Windows
   unused-dependency warning). Linux behavior unchanged.
4. `src/main.rs` — `--bench` now records per-frame times and reports
   median/p95/p99 alongside the mean (required by this phase's
   benchmark brief). Frame count and loop unchanged.
5. New tools (Windows-side, diagnostics only): `tools/input_probe_win.ps1`,
   `tools/stress_win.ps1`, plus build/run helpers `build_win.bat`,
   `run_win.bat`, `test_win.bat` in the Windows copy. New captures
   directory `shots_win/` (baselines in `shots/` untouched).

Not changed: dependency versions, shader sources (GLSL and MSL),
`AppleGfxApi::Metal` selection, slot model, transition timing, window
conf defaults.

## 13. Metal status

Unchanged and deliberately untouched:

- `AppleGfxApi::Metal` selection from Phase 3: **preserved**.
- MSL source contracts: **source-inspected and test-enforced** (the
  same tests pass on Windows).
- Metal runtime: **NOT TESTED** — no macOS environment. Windows
  validation says nothing about macOS; the Windows path proves only
  that the GLSL implementation runs on a second hardware driver
  (NVIDIA), which is evidence for shader-source portability, not for
  Metal.

## 14. Final recommendation

**A. Native Windows GPU validated.**

The PoC builds natively with the existing dependency versions, runs on
the RTX 5070 as the proven active hardware renderer (GL strings +
in-process ICD mapping), renders the full scene with byte-identical
geometry to the frozen references and only antialiasing-level pixel
differences, passes 10/10 native input checks and all 31 tests, and is
stable across repeated startups with flat RSS. Recommendation:
**proceed to a narrowly scoped second-screen experiment** on native
Windows.

Caveats to carry forward (none blocking):

1. **Raw GPU frame time remains unmeasured** — the driver paces the
   swap-chain at panel refresh (74–75 Hz) and miniquad exposes no
   vsync control. For the second-screen experiment, measure with
   frame-count pacing tests or a driver profile that allows uncapped
   swaps, if headroom numbers matter.
2. **Automation from WSL cannot inject OS-level input** into the
   console session (session-attachment restriction); Windows-side
   automation must use window-posted messages (as `input_probe_win.ps1`
   does) or run inside the console session.
3. The Windows build lives in a **copy** (`C:\Users\bruno\projects\
   sensme-macroquad-poc-win`); the WSL tree remains the source of
   truth and must be re-synced after edits (rsync one-liner in the
   tools README).
4. Metal runtime and raw hardware frame budget are still the open
   validation axes; Windows validates neither.

Per the phase brief, this phase does **not** recommend production
migration, and Phase 6 is not started.
