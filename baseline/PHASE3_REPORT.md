# Phase 3 — Real Three.js Reflection Pass

Status: **complete, awaiting approval.** Nothing committed.

Album-card reflections are now generated from the 3D card scene itself —
real geometry, real transforms, real artwork textures — instead of the
Canvas-2D DOM scrape (`renderCardLayer`) bridging invisible proxies to a
texture. One canvas, one WebGL context, unchanged.

## Implementation architecture

**Mirrored clones + render target** (the simplest robust shape for the
single-context design):

- `Cards3D` keeps a second scene, `reflScene`. Each card gets a clone
  mesh sharing the card's `PlaneGeometry` and transform semantics.
- Every frame (inside the existing `apply()` tween pass) the clone's
  world matrix is computed as the card's world matrix composed with a
  mirror + squash about the card's **own bottom edge**:
  `y′ = (1+cr)·yb − cr·y`, `cr = water.cardReflect = 0.55` — the exact
  base-anchored semantics of the old scrape (PSP mirrors cards about
  their base, not the global waterline), now with true perspective and
  yaw instead of the scrape's axis-aligned bounding-box approximation.
- `Scene3D` renders `reflScene` into a reused `WebGLRenderTarget`
  (full canvas size, RGBA8, Linear filter, no depth buffer) with the
  SAME card camera, then feeds the target's texture to the water shader
  as `uCards`. The water shader's existing card path — wave
  displacement, 5-tap depth-widening blur, depth opacity fade — is
  untouched, so reflections keep the wave distortion for free.
- Occlusion order matches the old layer: clones carry the card's
  `renderOrder` (10−|k|), far first, near reflections occlude far ones.
- Shadows are NOT reflected (the old scrape drew only the `<img>`; the
  clones cover only card meshes) — album shadow appearance unchanged.
- DOM proxies remain (driven by the same tween loop) but only as
  automation anchors (geometry JSONs, DOM-rect fallback); in 3D card
  mode `renderCardLayer` is never called.

### Per-frame pipeline (explicit, no state duplication)

```
npCards.update(now)            // tweens → meshes + refl clones + proxies (one source of truth)
Scene3D.draw():
  1. reflection pass  reflScene → rt (autoClear, transparent)   [new]
  2. water pass       fullscreen quad, uTex = backdrop, uCards = rt.texture
  3. card pass        cards scene over the water (autoClear off)
```

Both passes consume the same card transforms — no duplicated album
state or animation logic.

### Shader adaptations (`uCards` semantics)

Two orientation/encoding facts of GPU render targets, handled in the
card-sampling path only (water math otherwise bit-identical):

1. **V orientation**: RT textures are GL-oriented (t=0 at the bottom),
   the old scrape canvas was top-oriented → the card sample flips V
   (`1.0 − (sy + …)/uH`). DOM-mode `texCards` now uploads with
   `flipY = true` to match.
2. **Premultiplied alpha**: GPU blending accumulates premultiplied in
   the RT → the composite reads `c = cd.rgb + (1−cd.a)·c` (was
   `cd.a·cd.rgb + …`). DOM-mode `texCards` uploads with
   `premultiplyAlpha = true` so the fallback path matches.

### Color-space correctness (bug found + fixed during validation)

three renders **non-XR render targets in the working (linear) space**
(`WebGLPrograms`: output color space = `ColorManagement.workingColorSpace`
for any non-XR RT) — an sRGB-managed card material therefore stored
*linear* bytes in the target and the raw-sampling water shader showed
reflections ~3× too dark (measured: 15,12,10 vs baseline 56,48,47).
Fix: reflection clones use their own materials sampling a **`rawVariant`
texture** — same GPU `Source` (one upload, three caches per source),
`colorSpace = NoColorSpace`, identical UV flip/crop transform — so the
artwork's sRGB bytes pass straight through, exactly like the old canvas
pixels. The RT keeps the default `NoColorSpace` (raw RGBA8, no SRGB8
internal format). Post-fix sampled pixels match the baseline
(54,48,43 vs 56,48,47).

## Modified files

- `apps/web/src/ui/cards3d.ts` — reflScene, per-card refl clone +
  reflMat, mirror-matrix update in `apply()`, `renderReflection()`,
  texture pairs (`{main, refl}`) + `rawVariant`, disposal.
- `apps/web/src/ui/scene3d.ts` — reflection RT (create/resize/dispose),
  pass ordering, `uCards` source switch (RT in 3D-card mode, scrape
  canvas in DOM mode), shader V-flip + premultiplied composite,
  `texCards` flipY/premultiplyAlpha.
- `apps/web/src/ui/Scene.tsx` — skips `renderCardLayer` entirely when
  the 3D card layer is active.
- Validation probes (kept as artifacts): `baseline/probe-reflection.mjs`,
  `baseline/probe-perf.mjs`.

## Validation

### Pixel diff vs Phase 0 baseline (`baseline/phase3/shots`)

| shot | above water | below water | Phase 2 below water |
|---|---|---|---|
| 01-boot-initial | 2.3 / 182 | 5.3 / 168 | 2.7 / 168 |
| 02-normal-selected | 2.3 / 182 | 15.1 / 166 | 14.1 / 165 |
| 03-receding-stack-reflection | 5.6 / 182 | 15.1 / 139 | 14.0 / 112 |
| 04-pending-next | 2.4 / 157 | 4.8 / 111 | 4.8 / 111 |
| 05-pending-prev | 2.8 / 182 | 17.3 / 171 | 16.8 / 171 |
| 06a-mid-confirm-morph | 3.8 / 182 | 8.6 / 201 | 11.6 / 206 |
| 06b-mid-step-morph | 9.5 / 192 | 13.6 / 202 | 15.7 / 205 |
| 07-drag-fractional | 3.1 / 127 | 4.0 / 128 | 6.9 / 128 |
| 08-viewport-480×272 | 3.7 / 180 | 7.8 / 164 | 10.0 / 162 |
| 08-viewport-960×544 | 2.2 / 101 | 5.9 / 129 | 7.5 / 129 |
| 08-viewport-1920×1080 | 1.6 / 187 | 14.4 / 182 | 14.4 / 191 |
| 09-reflection-waterline | 4.6 / 145 | 19.7 / 177 | 19.1 / 177 |

Below-water numbers sit in the same band as Phase 2's (documented
wave-phase noise: the water shader is time-driven and capture runs start
at different `performance.now()` origins) — the reflection change adds
no measurable regression at any of the four viewports.

### Isolating the reflection change (Phase 2 vs Phase 3, same build family)

Above water: **0 / 0** in every steady state (identical card render).
Below water: 9–13 mean — wave-phase jitter, same magnitude as
Phase 2-vs-baseline wave jitter.

### Sampled reflection pixels (`baseline/probe-reflection.mjs`)

| pixel (region) | Phase 0 | Phase 3 |
|---|---|---|
| 290,620 (big-card mirror) | 56,48,47 | 54,48,43 |
| 560,520 (slot-1 mirror) | 68,56,46 | 59,52,45 |
| 1000,450 (backdrop-only mirror) | 75,77,65 | 65,67,56 |

### DOM-fallback regression (`?domcards=1`, `baseline/phase3-dom/shots`)

The shader adaptations keep the fallback path pixel-correct (after the
`texCards` flipY/premultiply fix): above water **0 / 0** everywhere;
below water 0.7–16.9 (e.g. 01-boot: 0.67 / 45 — near-identical). The
full capture sequence (clicks, drags, morphs) passes in DOM mode.

### Temporal behavior

Reflections follow the cards continuously through step/confirm morphs
(06a/06b) and fractional drag (07): the clone matrices are recomputed
from the tweened world matrices every frame, before the water pass.
Verified visually in `phase3/shots/07-drag-fractional.png` (mirrors
anchored to the dragged stack, including the ghost card at the left
edge).

## Performance

Headless Chromium (SwiftShader — software GL, absolute numbers are not
representative of real GPUs; the A/B delta is the signal):

| config | frame mean/median/p95 (1280×720, dpr 1) | dpr 2 |
|---|---|---|
| Phase 3 (reflection on) | 35.0 / 34 / 69 ms | 128 / 133 / 262 ms |
| reflection pass disabled (A/B) | 33.0 / 34 / 64 ms | 119 / 125 / 240 ms |

- Reflection pass cost: ~2 ms/frame at 720p, ~9 ms at 4× pixels under
  software rasterization (one clear + ≤6 quad draws + one RGBA8 target
  read by the water pass). On real GPU hardware this is negligible.
- Phase 3 **removes** per-frame work Phase 2 did while cards moved: the
  Canvas-2D scrape (DOM rect reads + full-canvas draw) and the
  full-size texture re-upload every changed frame.
- No per-frame allocations in the new code: RT reused (`setSize` on
  resize), clone meshes/materials reused, `Matrix4`/`Vector3` scratch
  fields.
- Resize + DPR: verified via the 08-viewport captures (480×272 →
  1920×1080) and `probe-perf.mjs` (dpr 1 + 2, viewport churn, zero GL
  errors).

## Gates (final build)

grid ✓ mouse ✓ marquee ✓ metadata ✓ mobile ✓ normalizer ✓
fourc-firefox ✓ — **7/8 pass** (`baseline/phase3-results/*.log`).

`mediasession`: identical documented pre-existing race
(`playing.duration: 0` — gate snapshots before the audio element
reports duration). Proven pre-existing in Phase 1 (old HEAD build fails
the same) and Phase 2 (DOM-fallback path fails the same). Out of scope.

## Known limitations / remaining differences

- **Wave-phase noise** below the waterline in captures (pre-existing,
  documented since Phase 1) — not a reflection regression; steady-state
  below-water numbers match Phase 2's band.
- **Reflection shape is now yaw-correct** (true trapezoids from the 3D
  geometry) where the old scrape used axis-aligned bounding boxes. This
  is the intended Phase 3 improvement; it accounts for part of the
  Phase2↔Phase3 below-water diff at reflection edges, hidden under the
  wave displacement + blur.
- **Cards without embedded artwork now cast reflections** (placeholder
  texture included in reflScene). The old scrape skipped them (it only
  scraped `<img>` elements) — a scraping artifact, not a design rule;
  the golden fixture has real APIC art so the baseline shots are
  unaffected.
- **WebGL context loss**: handled exactly as before (three.js internal
  restore on the next render; RTs are re-allocated on demand). No new
  exposure.
- Mid-morph frames (06a/06b) diff more than steady states: screenshot
  timing vs tween phase jitter (same class documented in Phases 1–2).

## Rollback

- `?domcards=1` — full legacy path: visible DOM cards + Canvas-2D
  `renderCardLayer` scrape feeding `uCards` (kept pixel-correct against
  the baseline, see phase3-dom table). WebGL card/reflection passes are
  skipped entirely.
- WebGL init failure still flips `npCards.setUnavailable()` atomically.
- Code-level: the reflection pass is one call in `Scene3D.draw()` +
  the reflScene maintenance in `Cards3D`; removing them returns the
  Phase 2 scrape path (which remains intact).
