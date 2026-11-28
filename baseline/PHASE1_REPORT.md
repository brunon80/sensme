# Phase 1 — Three.js foundation (scene renderer migration)

Replaces the hand-written fullscreen WebGL water renderer with a Three.js
renderer on the **same single canvas / single WebGL context**. Album cards
remain DOM-rendered; `renderCardLayer()` DOM→GPU bridge stays operational.
No other behavior changed.

## Modified files

| File | Change |
|---|---|
| `apps/web/src/ui/scene3d.ts` | **NEW.** `Scene3D` Three.js renderer: fullscreen quad (`PlaneGeometry(2,2)` + `ShaderMaterial`, ortho camera, `frustumCulled=false`), the water fragment shader ported **verbatim** from `water.ts`, same `create()/draw()` contract as `WaterRenderer`, plus `setSize()` and `dispose()`. |
| `apps/web/src/ui/Scene.tsx` | Swaps `WaterRenderer` → `Scene3D`; resize routes through `water.setSize(w,h)` (2D fallback still sets `canvas.width/height`); effect cleanup calls `water?.dispose()` (StrictMode-safe: create in effect, dispose in cleanup). rAF loop, crossfade, backdrop generation, `renderCardLayer` call — untouched. |
| `apps/web/src/ui/water.ts` | **DELETED** (fully superseded; shader preserved verbatim inside `scene3d.ts`, original in git history). |
| `apps/web/package.json` + `pnpm-lock.yaml` | `three@0.187.0` (dependency), `@types/three` (devDependency). Justification (AGENTS §2): rendering engine for the Three.js carousel migration (approved plan); no R3F/Drei. |
| `baseline/capture.mjs` | `CAPTURE_DIR` env override so new captures never overwrite the Phase 0 reference. |
| `baseline/compare.mjs`, `baseline/probe-resize.mjs` | NEW baseline tooling (pixel-diff + resize debug probe). |

## Technical decisions

1. **Shader ported byte-for-byte.** Only the vertex attribute changes
   (Three.js built-in `position`). Wave math, slope-based displacement,
   5-tap blur, specular, premultiplied output — identical. The `uCards`
   card-reflection texture interface is preserved unchanged.
2. **One canvas, one context.** `WebGLRenderer({ canvas, alpha: true,
   antialias: false, depth: false, stencil: false, premultipliedAlpha: true })`
   — same context attributes the hand-written renderer used. Blending
   reproduced via `CustomBlending` with `ONE / ONE_MINUS_SRC_ALPHA`.
3. **Texture semantics.** `CanvasTexture` with `flipY = false` so sampling
   matches the original raw `texImage2D` upload (canvas top row at t=0);
   LINEAR + CLAMP, no mipmaps — same as before.
4. **Resize bug found and fixed** (see below): when the backdrop/cards
   canvas changes pixel size, the texture is `dispose()`d first to force a
   full `texImage2D` reallocation.
5. **DPR clamp unchanged** — lives in `Scene.tsx` (`min(dpr, 2)`);
   `renderer.setPixelRatio(1)` and the caller owns the backing size.
6. **Fallback preserved** — `Scene3D.create()` returns `null` when WebGL
   init throws; `Scene.tsx` then uses the Canvas-2D `drawScene` path
   exactly as before. No path leaves the app without a background.

## Bug found during validation (fixed in this phase)

After a viewport resize, the console showed
`GL_INVALID_VALUE: glTexSubImage2D … Offset overflows texture dimensions`:
swapping `texture.image` to a canvas of a **different size** made Three.js
take its partial-update path against the old allocation, leaving the
backdrop texture stale → black band above the waterline at every resized
viewport (visible in the first Phase 1 capture). Fix: track uploaded
texture size; on change, `texture.dispose()` before re-assigning, forcing
a full reallocation. Re-verified: GL errors gone, resized viewports clean.

## Validation vs Phase 0

Pixel diff (`baseline/compare.mjs`, mean/max RGB error, split at the
0.55 waterline) — `baseline/shots` vs `baseline/phase1/shots`:

| shot | above water | below water | note |
|---|---|---|---|
| 01-boot-initial | **0 / 0** | 2.3 / 80 | wave phase |
| 02-normal-selected | **0 / 0** | 11.9 / 119 | wave phase |
| 04-pending-next | **0 / 0** | 0.3 / 27 | |
| 05-pending-prev | **0 / 0** | 14.3 / 99 | wave phase |
| 07-drag-fractional | **0 / 0** | 0.8 / 33 | |
| 08-viewport-480×272 | **0 / 0** | 1.6 / 59 | regression fixed |
| 08-viewport-960×544 | **0 / 0** | 2.1 / 81 | regression fixed |
| 08-viewport-1920×1080 | **0 / 0** | 11.5 / 57 | regression fixed |
| 03 / 09 (clips crossing waterline) | 1.3–1.6 | 12.9–15.0 | clip includes water |
| 06a / 06b (mid-morph) | 0.3–1.9 | 5.0–6.0 | DOM card at slightly different morph phase |

- **Above the waterline (static backdrop + DOM cards): pixel-identical
  (0/0) in every full-frame steady state, at all four viewports.**
- Below the waterline: differences are wave-phase only (the shader is
  time-driven; capture runs start at different `performance.now()`
  origins). Magnitudes are small and structural parity confirmed
  visually (`phase1/shots/09-reflection-waterline.png`: base-anchored,
  squashed, rippled card reflection intact).
- Geometry JSONs (`baseline/phase1/geometry/`) match Phase 0 values
  (slot scales/tilts/zIndex identical — DOM path untouched).

## Gate results (fixed build)

grid ✓ mouse ✓ marquee ✓ metadata ✓ mobile ✓ normalizer ✓
fourc-firefox ✓ — **7/8 pass**.

`mediasession`: **pre-existing flake, not a Phase 1 regression.**
Fails ~2/3 runs with `playing.duration: 0` (gate snapshots the instant
`state === "playing"` before the audio element reports duration). Proven
by running the same gate against the OLD build (git worktree at HEAD,
served on :4174): old build also fails 2/3 with the identical failure
mode. Evidence: `phase1-results/mediasession-flake-{1,2,3}.log` (new
build) and `mediasession-OLDbuild-flake-{1,2,3}.log` (old build).
Recorded, not fixed (out of scope).

## Notes / limitations

- Bundle: main chunk 839.5 kB (gzip 232.6 kB) — `three` is the bulk of
  the increase. Acceptable for a local-first app; can be code-split
  later if it matters.
- The probe (`baseline/probe-resize.mjs`) is kept as a regression probe
  for the resize path.
- Nothing committed; working tree holds the Phase 1 changes for review.
