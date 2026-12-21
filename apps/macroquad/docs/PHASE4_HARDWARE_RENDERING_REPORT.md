# Phase 4 — Hardware-Accelerated Rendering Validation

Date: 2026-12-08. Scope: determine whether the existing Macroquad
Now-Playing PoC can render correctly and perform reliably with **genuine
GPU acceleration**, and establish a hardware performance/stability
baseline if it can. Not a migration or feature phase.

**Outcome: hardware acceleration is BLOCKED on this machine** by a
WSL2/Windows graphics-stack fault, not by anything in the PoC. The
software baseline from Phases 2–3 is preserved and re-verified. Final
recommendation: **C — Hardware acceleration blocked** (§14).

Statuses used: **PASS / FAIL / NOT TESTED / BLOCKED**. Source inspection
is never reported as runtime validation.

## 1. Executive summary

| Gate | Status | Evidence |
|---|---|---|
| Phase 3 baseline preserved (6 states byte-identical) | **PASS** | §2, §9 |
| Unit + stress tests (31, incl. 300-op transition stress) | **PASS** | §11 |
| Software runtime (build, shaders, RTs, input, shots) | **PASS** | §7, §8 |
| GPU visible for **compute** (`nvidia-smi`, CUDA) | **PASS** | §3 |
| GPU reachable for **OpenGL** (any path) | **BLOCKED** | §4, §5 |
| Hardware-rendered runtime validation | **BLOCKED** | §4, §5 |
| Hardware visual regression comparison | **BLOCKED** | §9 |
| Hardware performance benchmark | **BLOCKED** | §10 |
| Metal runtime | **NOT TESTED** (unchanged, out of scope) | §13 |

Root cause, in one line: **WSL2 exposes the GPU only through dxcore
(`/dev/dxg`); the only DRM node is `vgem` (a dummy), and on this machine
WSLg's own host-side d3d12 bridge also fails to initialize** — so no
DRI3, no GBM, and no EGL driver exists for any client. The PoC therefore
renders through **indirect GLX on a software X server (llvmpipe)**.

## 2. Phase 3 baseline

Phase 3 (`docs/PHASE3_PORTABILITY_HARDENING_REPORT.md`) is the incoming
baseline and was **not** undone: the `AppleGfxApi::Metal` selection and
the shader-contract tests remain in place.

Verified at Phase 4 start and again after the WSL restart described in
§6:

- `cargo test`: 31 passed, 0 failed. `cargo fmt --check`: clean.
  `cargo check --target wasm32-unknown-unknown`: clean.
- All six `--shot` states reproduce **byte-identical** PNG+JSON against
  the Phase 2/3 artifacts (`poc_idle` `3c76d009…`, `poc_final`
  `70319001…`, etc.).
- Production repo untouched: HEAD `2531aea`, only the four pre-existing
  untracked `docs/integration/` files. No commits anywhere.

## 3. Hardware and driver information

| Item | Value |
|---|---|
| GPU | NVIDIA GeForce RTX 5070 (12 GiB), PCI `00000000:01:00.0` |
| Windows display driver | 32.0.16.2147 (NVIDIA, dated 2026-11-28) |
| `nvidia-smi` in WSL | NVIDIA-SMI 620.85.01, KMD 621.47, CUDA UMD 13.5 — **GPU enumerated and healthy** |
| WSL | 3.0.5.0; kernel 6.18.58.1-microsoft-standard-WSL2 |
| WSLg | 1.0.79 (built 2026-06-25), host Mesa 23.1.0, weston 9.0.0 |
| Windows | 10.0.26300.10075; DirectX 1.611.1; DXCore 10.0.26100.1 |
| User-distro Mesa | 26.0.8-1ubuntu0.3 (`d3d12_dri.so` present) |
| WSL NVIDIA graphics userspace | `/usr/lib/wsl/lib`: `libnvwgf2umx.so` (59 MB), `libdxcore.so`, `libd3d12.so`, `libd3d12core.so` — all present and in `ldconfig` |
| CPU / RAM | AMD Ryzen 7 9700X (16 logical) / 31 GiB |

**Compute GPU works.** `nvidia-smi` enumerates the card; the CUDA path
(`/dev/dxg` → `libcuda.so.1`) is functional. Per the brief, this is *not*
evidence of OpenGL acceleration, and none of the graphics gates below
were credited on the basis of it.

## 4. Environment diagnosis

Investigated in the mandated order (WSLg → alternative WSLg config →
native Linux). Evidence chain:

1. **GPU VMBus channel is present and bound.**
   `/sys/bus/vmbus/drivers/dxgkrnl/ffa292a0-8d2f-40d6-8570-4d123588d53f`
   (the WSL DirectX channel); `CONFIG_DXGKRNL=y`; `/dev/dxg` exists
   (mode 0666).
2. **The only DRM device is `vgem`.**
   `/sys/class/drm/card0` and `renderD128` both resolve to
   `devices/faux/vgem/drm/…` with `DRIVER=faux_driver`. Kernel config:
   `CONFIG_DRM_VGEM=y`. There is **no `dxgcore` DRM render node**.
3. **The WSL kernel's adapter enumeration fails at boot.** `dmesg`:
   ```
   misc dxg: dxgk: dxgkio_is_feature_enabled: Ioctl failed: -22
   misc dxg: dxgk: dxgkio_query_adapter_info: Ioctl failed: -22   (×3)
   misc dxg: dxgk: dxgkio_query_adapter_info: Ioctl failed: -2    (×many)
   ```
   Identical pattern before and after a full `wsl --shutdown` restart.
4. **WSLg's host-side GPU bridge therefore fails.** `/mnt/wslg/stderr.log`:
   ```
   Xwayland glamor: GBM Wayland interfaces not available
   Failed to initialize glamor, falling back to sw
   ```
5. **No DRI for clients.** On `DISPLAY=:0`, the X server advertises
   `GLX: present`, **`DRI2: absent`, `DRI3: absent`** (verified with
   `XQueryExtension`). Without DRI2/DRI3, no X11 client can obtain a
   hardware (or direct software) GL context.
6. **No EGL driver at all.** `tools/egl_probe` (built from
   `tools/egl_probe.c`) reports, on **surfaceless, Wayland and X11**
   platforms alike: `no config (no usable driver)`; with
   `MESA_LOADER_DRIVER_OVERRIDE=d3d12` the loader reports
   `DRI2: failed to load driver` and never reaches the kernel (no new
   `dmesg` dxg lines are produced). So miniquad's EGL path is also
   unusable here — not merely software.
7. **Wayland is not an escape route.** WSLg's Weston is itself
   software-rendered (step 4), and EGL on Wayland has no driver (step 6).
   Additionally, miniquad 0.4.11's Wayland backend is incompatible with
   WSLg's Weston: it logs `Wayland compositor does not support cursor
   shape`, `Couldn't open plugin directory` (libdecor), and then panics
   at `linux_wayland.rs:1181` (`assertion failed: !display.xdg_toplevel.is_null()`).
   Reproduced twice. A `SENSME_POC_WAYLAND=1` override was added to the
   PoC for this test (§6) and is kept as diagnostics.
8. **Native Linux**: no second OS/dual-boot environment is available on
   this machine, so the "already available or straightforward" condition
   in the brief is not met.

Upstream context (external corroboration, not used as evidence for this
machine): microsoft/WSL and microsoft/wslg issues (#12633, #12702,
#1531, #1532) and a June-2026 games-on-whales/wolf discussion on an
RTX 5080 describe the same wall — WSL exposes the GPU only via
dxcore/`/dev/dxg`, the only DRM node is `vgem`, and stock distro Mesa
cannot load `d3d12` through the DRM/DRI path; only WSLg's specially
built host Mesa bridges d3d12↔dxcore. On this machine even that host
bridge fails (step 4), which is why *no* client gets hardware GL.

## 5. Actual OpenGL backend evidence

Captured from the PoC's own process, in the environment where it runs
(not from a separate diagnostic context):

```
$ ./target/release/sensme-poc --glinfo
gl.vendor  = llvmpipe (LLVM 21.1.8, 256 bits)
gl.renderer = Mesa
gl.version  = 4.5 (Compatibility Profile) Mesa 26.0.8-1ubuntu0.3
gl.glsl     = 4.50
```

Process maps of the running PoC:

```
/usr/lib/x86_64-linux-gnu/libGL.so.1.7.0
/usr/lib/x86_64-linux-gnu/libGLX.so.0.0.0
/usr/lib/x86_64-linux-gnu/libGLX_mesa.so.0.0.0
```

No `d3d12*`, no `dxcore`, no `swrast_dri`/`llvmpipe` module is mapped.
Because there is no DRI, the client uses **indirect GLX**: GL calls are
proxied to Xwayland, which renders with llvmpipe. This is the weakest
possible GL path (software + protocol round-trips) and is recorded so
that the Phase 2/3 performance numbers are interpreted correctly.

**Verdict: the active renderer is software. The RTX 5070 is not the
active renderer for the PoC, and no configuration of the PoC or its
distro can currently make it so.**

## 6. Setup changes

System-level (minimal, reversible, all justified by the diagnosis above):

1. `sudo usermod -aG render bruno` — **permanent**, closes the
   `/dev/dri/renderD128` group-access gap. Verified effective after the
   restart (`renderD128` is `root:render` 660 and openable by `bruno`).
   Reversible with `sudo gpasswd -d bruno render`.
2. `sudo chmod 666 /dev/dri/renderD128` — temporary bridge used only
   because `sg`/`newgrp` are not installed in this image and the running
   session's group list was stale. **Self-reverted** by the WSL restart;
   the node is back to 660 and the group fix now covers it.
3. `wsl --shutdown` + WSL restart — to rule out a transient dxgkrnl
   init race. Result: no change (identical boot errors, identical
   verdict).

No driver was replaced, no OS reinstalled, no global graphics
configuration was disabled, and the production repo was not touched.

PoC-local changes (§9 of the phase brief, permitted):

1. `tools/egl_probe.c` — standalone EGL renderer probe (wayland /
   x11 / surfaceless), dlopen-only, no dependencies.
2. `tools/gpu_probe.sh` — one-shot evidence collector: compute
   visibility, WSL/WSLg versions, DRM nodes and their drivers, X11
   DRI2/DRI3 presence, EGL driver selection per platform, the PoC's own
   `--glinfo`, and a final `HARDWARE GL / SOFTWARE GL ONLY / NO GL
   DRIVER` verdict. Read-only.
3. `src/main.rs` — `SENSME_POC_WAYLAND=1` selects
   `LinuxBackend::WaylandOnly`; **default remains X11** and the
   `AppleGfxApi::Metal` selection is untouched.

## 7. Build and runtime results

Software runtime (the only runtime available), re-validated after the
restart:

- `cargo build` / `cargo build --release`: **PASS**, no warnings.
- `--glinfo` runs: 5/5 clean startups, GL strings reported each time.
- Six deterministic shots: all generated, all byte-identical (§9).
- Keyboard and mouse through the real X11 event loop
  (`tools/x_input_probe.py`): 7/7 **PASS** (Phase 3 result reproduced).

Hardware runtime: **BLOCKED** — no hardware context can be created
(§4, §5), so none of the hardware confirmations in phase §4
(GPU is active renderer, shaders compile on GPU, RTs on GPU, etc.)
could be attempted.

## 8. Shader and render-target validation

- **Software GL (runtime-validated, unchanged from Phase 3):** all three
  materials (water, card, clear) compile and render; water animation,
  per-card reflections, baked shadow, backdrop crop, RT orientation and
  premultiplied-alpha behavior are correct — proven by byte-identical
  output against the Phase 2/3 references.
- **MSL source contracts:** unchanged and still test-enforced
  (`water_uniform_contracts_match_across_languages`,
  `card_and_clear_msl_have_only_the_fixed_prefix`).
- **Hardware GL shader compilation:** **BLOCKED / NOT TESTED** — no
  hardware context exists to compile against.

## 9. Visual regression results

Against the preserved Phase 2/3 baselines, using the existing tools and
unchanged thresholds:

| State | vs Phase 3 artifact | Classification |
|---|---|---|
| idle, nav25, nav50, nav100, pending, final | byte-identical PNG **and** JSON | **Exact match** |
| idle @960×544, idle @640×480 | byte-identical | **Exact match** |
| `compare_snapshots.mjs` | worst delta `nav50 k=0 rect.x = 24.90` (unchanged) | frame-quantized reference artifact, as in Phase 2/3 |
| `easing_gate.mjs` | Δ = 0.00000 at solved eased progress | **Numerically equivalent** |

No reference image was regenerated; no threshold was changed.
Hardware-vs-software visual comparison: **BLOCKED** (no hardware
captures exist).

## 10. Performance benchmark

Methodology unchanged from Phase 3: release build, `--bench` 240-frame
loop, Xvfb 640×360, warm-up included in the loop, average frame time
reported.

| Run | Renderer | Result |
|---|---|---|
| Phase 2 | llvmpipe (software) | 2.06 ms/frame |
| Phase 3 | llvmpipe (software) | 2.07 ms/frame |
| **Phase 4 (post-restart)** | **llvmpipe (software, indirect GLX)** | **2.01 ms/frame** |

These three figures are **historical software baselines, not GPU
performance targets**. The 2–3 % spread across runs is run-to-run noise;
the byte-identical output proves the pipeline is unchanged.

Hardware benchmark: **BLOCKED**. Median/p95/p99 reporting was not added,
because the brief permits percentile reporting only "if the existing
tooling supports it" and there is no hardware run to measure; adding
benchmark instrumentation without a hardware target would have been
unused surface.

## 11. Stability and stress-test results

- **300-operation repeated-transition stress**
  (`scene::tests::repeated_transitions_stay_stable`, deterministic LCG):
  **PASS** — bounded `pos`/`pending`, finite tween values, opacity in
  [0,1], positive scale, exact settle after quiescence.
- **Repeated startup/render/shutdown:** 5 × `--glinfo` runs plus 6 shot
  runs plus 3 interactive runs, all clean exits; no shader failures, no
  RT corruption, no texture-upload errors, no input regressions.
- **Resource leaks:** no new leak signal versus Phase 3 (idle RSS
  ≈137 MiB under llvmpipe, dominated by the software rasterizer).
- Hardware-specific stability (driver resets, GPU shader recompiles,
  VRAM behavior): **BLOCKED / NOT TESTED**.

No new stress infrastructure was added — the existing suite was
sufficient for the software path.

## 12. Known limitations

1. **The PoC's current GL path is indirect GLX on a software X server.**
   Correct but slow; it is why the Phase 2–3 numbers are modest and why
   they must not be read as GPU figures.
2. **EGL is entirely unusable in this WSL image** (no driver on any
   platform), so miniquad's `EGLOnly`/EGL-fallback configurations would
   fail here — relevant if a future phase tries EGL on Linux.
3. **miniquad 0.4.11's Wayland backend does not work against WSLg's
   Weston** (missing `cursor-shape-v1`, libdecor plugin directory
   missing, `xdg_toplevel` null assertion). Independent of the GPU
   issue; recorded because it removes "just use Wayland" as a workaround.
4. **`/dev/dri` group access**: fixed permanently via the `render`
   group; note that WSL recreates the nodes on every restart, so any
   future `chmod`-style workaround must not be relied on.
5. Frame-loop allocations (≈36 small `Vec`s/frame) remain a known
   production-port cost item, unchanged from Phase 3.

## 13. Metal status

Unchanged and deliberately untouched:

- `AppleGfxApi::Metal` selection from Phase 3: **preserved**.
- MSL source contracts: **source-inspected and test-enforced** (Phase 3).
- Metal runtime: **NOT TESTED** — no macOS environment. No claim of
  Metal compatibility is made.
- No OpenGL-only assumption was introduced in Phase 4. The only Linux
  backend change is an opt-in env override whose default is the
  pre-existing X11 behavior.

## 14. Final recommendation

**C. Hardware acceleration blocked.**

The available WSL2 environment cannot provide a reliable hardware-
rendered runtime. The GPU is healthy and reachable for compute, but the
WSL graphics path is broken at the kernel↔Windows-driver layer
(`dxgkio_query_adapter_info` failures → no `dxgcore` DRM node → no GBM →
WSLg's Xwayland falls back to software → no DRI2/DRI3 → no EGL driver),
and this reproduces across a full WSL restart. Closing it would require
Windows-side driver/OS intervention (clean NVIDIA driver reinstall,
Windows Update/Insider channel change, or a full OS reboot cycle with
uncertain payoff) — disproportionate and risky under this phase's
policy, and explicitly outside the PoC's boundaries.

Recommended handling:

1. **Preserve the working software baseline** (Phases 2–3) as the
   reference for all further PoC work; keep `tools/gpu_probe.sh` in the
   repo so the verdict is one command to re-check.
2. **Defer GPU validation to a suitable environment**, in preference
   order:
   a. native Linux on this or another machine with a working GPU stack
      (cleanest: direct DRM render node, real DRI, no WSL layer);
   b. a healthy WSLg install on a supported Windows + NVIDIA driver
      combination, verified with `tools/gpu_probe.sh` **before** any
      PoC work — the probe's `HARDWARE GL:` verdict is the gate.
3. **Report the host fault upstream** (microsoft/WSL): RTX 5070 +
   NVIDIA 621.47 + WSL 3.0.5.0 + Windows 26300, with the `dmesg`
   `dxgkio_query_adapter_info: Ioctl failed: -22/-2` signature and the
   missing `dxgcore` DRM node. This matches a family of known Blackwell/
   WSL reports and is likely to be fixed upstream rather than locally.
4. **Do not expand the PoC on the assumption of known GPU behavior.**
   The remaining unvalidated axes are hardware GL and Metal runtime; both
   need real environments, not more source inspection.

Per the phase brief, this phase does **not** recommend production
migration, and Phase 5 is not started.
