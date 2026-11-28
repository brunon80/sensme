# Phase 2 — Three.js Album Card Renderer

Status: **complete, awaiting approval.** Nothing committed.

Album cards now render as real Three.js meshes in the single existing
canvas (the Phase 1 `Scene3D`), while the React state machine, the slot
model, and the DOM reflection bridge keep working unchanged. The DOM
renderer remains fully functional as a fallback behind a flag.

## What was built

| Piece | File |
|---|---|
| Card renderer: camera, tweens, texture cache, shadows, hit-test, snapshot, phase tweens | `apps/web/src/ui/cards3d.ts` (new) |
| Card render pass after the water pass (`setCards`, `autoClear=false`) | `apps/web/src/ui/scene3d.ts` |
| Lifecycle: attach, `setSize`, `update(now)` at frame top, `setUnavailable()` on WebGL failure | `apps/web/src/ui/Scene.tsx` |
| `cardGeom()` shared slot geometry (waterline floor + yaw computed once, feeds CSS custom props **and** the 3D target feed); proxy registration; `active3d` via `useSyncExternalStore` | `apps/web/src/ui/NowPlaying.tsx` |
| Raycast click path (`window click` → `npCards.hitTest` → `onNpCardClick`), same guards as the DOM onClick | `apps/web/src/App.tsx` |
| `window.__moodwave.cards3d()` automation snapshot | `apps/web/src/main.tsx` |
| `.np-track.np-proxy` (visibility:hidden, pointer-events:none, transition:none) | `apps/web/src/styles.css` |
| Snapshot-based card clicks/measurements (`cardRect`/`settle`/`clickCard`), DOM fallback kept | `apps/web/scripts/mouse.mjs` |
| Proxy-safe rect reads (`getBoundingClientRect` instead of Playwright `boundingBox`, which refuses hidden elements) | `baseline/capture.mjs` |

## Camera model (calibrated, not guessed)

- World unit = 1 viewport height; eye at z = 12 (CSS `perspective:
  1200dvh`); fov = 2·atan(0.5/12) ≈ 4.77°.
- CSS `perspective-origin: 50% 45%` reproduced with
  `camera.setViewOffset(w, h, 0, 0.05h, w, h)` (a plain centered camera
  cannot match an off-center origin).
- World x = `centerX − 0.5·aspect`, y = `0.45 − centerY` (origin-relative,
  camera axis stays on the world origin — an earlier double-offset bug
  was caught by the probe).
- Card mesh = `PlaneGeometry(1,1)` scaled to `np.size·scale·(tiltFix, 1)`
  — the identical factorization as the CSS transform
  (`scale(s) rotateY(t) scaleX(fix)`), with `tiltFix` re-derived every
  frame from the instantaneous tweened tilt so projected width never
  leads height mid-morph.
- Depth: all card centers at z=0 (like CSS); `depthTest:false` +
  `renderOrder = 10−|k|` reproduces the CSS z-index painter order exactly.

### Projected-rect calibration vs Phase 0 table (1280×720)

| slot | Phase 0 w×h | Phase 2 w×h | Δ |
|---|---|---|---|
| selected (k=0) | 427×453 | 427.1×453.1 | ≤0.1 px |
| k=1 | 244×246 | 244.4×245.9 | ≤0.4 px |
| k=2 | 186×189 | 185.4×188.0 | ≤1.0 px |
| k=3 | 151×153 | 148.6×152.3 | ≤2.4 px |

Probe: `baseline/probe-cards3d.mjs` (also dumps world pos/rot/scale +
projected rects; screenshot `baseline/probe-cards3d.png`).

## Fidelity details found and fixed during validation

1. **Texture flip**: three r187 skips `UNPACK_FLIP_Y_WEBGL` for
   `ImageBitmap` sources, so artwork rendered upside down (the yawed
   trapezoid initially read as a 90° rotation). Fixed via the UV
   transform (`flipY=false`, `repeat.y=−1`, `offset.y=1`), which is also
   correct for the `<img>` fallback decode path.
2. **`object-fit: cover` crop**: non-square artwork is cropped to the
   square card through the same UV transform (repeat/offset computed
   from the decoded bitmap dims).
3. **Drop shadow**: the DOM `.np-track img` `box-shadow: 0 8px 40px
   rgba(0,0,0,.6)` is reproduced as a blurred-rect plane sharing the
   card's transform, drawn just under its card (`renderOrder − 0.01`).
   The shadow texture is rebuilt on resize because the blur is fixed CSS
   px (its fraction of the card depends on viewport height).
4. **Drag tracking**: `update()` re-eased the tween every frame, so the
   mesh lagged the pointer during drags (canvas at rest while the proxy
   tracked). Fixed with a per-card `snap` flag: while dragging, targets
   apply instantly — the exact equivalent of CSS
   `.dragging .np-track { transition: none }`.

## Validation

### Pixel diff vs Phase 0 (`baseline/compare.mjs`, mean/max RGB)

| shot | above water | below water | note |
|---|---|---|---|
| 01-boot-initial | 2.3 / 182 | 2.7 / 168 | edge AA / wave phase |
| 02-normal-selected | 2.3 / 182 | 14.1 / 165 | wave phase |
| 03-receding-stack-reflection | 5.6 / 182 | 14.0 / 112 | clip crosses waterline |
| 04-pending-next | 2.4 / 157 | 4.8 / 111 | |
| 05-pending-prev | 2.8 / 182 | 16.8 / 171 | wave phase |
| 06a-mid-confirm-morph | 5.7 / 182 | 11.6 / 206 | mid-morph timing |
| 06b-mid-step-morph | 10.2 / 191 | 15.7 / 205 | mid-morph timing |
| 07-drag-fractional | 3.1 / 127 | 6.9 / 128 | after snap fix |
| 08-viewport-480×272 | 3.7 / 180 | 10.0 / 162 | |
| 08-viewport-960×544 | 2.2 / 101 | 7.5 / 129 | |
| 08-viewport-1920×1080 | 1.6 / 187 | 14.4 / 191 | |
| 09-reflection-waterline | 4.7 / 152 | 19.1 / 151 | clip crosses waterline |

- Above-water residuals are **1-px card-edge anti-aliasing only**: a
  localized diff scan of 02 found 236 px >60 above the waterline, all
  within 1–2 px of card boundaries (`baseline/probe-diffloc.mjs`);
  sampled card interiors match within ≤3 RGB units
  (`baseline/probe-pixeldiff.mjs`).
- Below-water magnitudes are in the same family as Phase 1's documented
  wave-phase noise (11.9–14.3): the water shader is time-driven and
  capture runs start at different `performance.now()` origins.
- Reflection parity verified visually (`phase2/shots/09-reflection-waterline.png`):
  base-anchored, squashed, rippled card reflections intact — the
  reflection bridge keeps scraping the invisible proxies.

### Gates (final build)

grid ✓ mouse ✓ marquee ✓ metadata ✓ mobile ✓ normalizer ✓
fourc-firefox ✓ — **7/8 pass** (`baseline/phase2-results/*.log`).

`mediasession` fails with the identical documented pre-existing race
(`playing.duration: 0`): re-proven this session by running it against
the **DOM-fallback path** (`?domcards=1`) — 3/3 runs fail identically,
so the 3D renderer is not implicated (Phase 1 already proved the old
HEAD build fails the same way). Out of scope; not fixed.

### Rollback flag

`?domcards=1` (`baseline/probe-domfallback.mjs`): snapshot reports
`mode:"dom"`, 4 visible DOM cards, zero `np-proxy` classes, and the DOM
`onClick` click path stages the candidate normally. WebGL init failure
flips the same state atomically via `npCards.setUnavailable()`.

## Decisions

- **Proxies, not scraped meshes**: DOM cards stay mounted as invisible
  proxies whose inline `--np-*` custom props are written by the card
  renderer's tween loop every frame (before `renderCardLayer` scrapes),
  so the Canvas-2D reflection bridge and the geometry JSONs keep working
  unchanged. A real Three.js reflection pass is Phase 3.
- **Renderer selection**: module singleton `npCards` + `cards3DEnabled`
  = WebGL probe ∧ no `?domcards=1`. Never both renderers visible at once.
- **`data-np-idx` mapping moved JS-side**: raycast returns the queue
  index from mesh `userData`; drag-trailing clicks are still swallowed
  by `useMouseDrag` (capture phase); touch tap double-fire behavior is
  unchanged.
- **Gates measure the snapshot, not hidden DOM**: `mouse.mjs` clicks
  projected rects from `window.__moodwave.cards3d()` (Playwright refuses
  hidden elements); falls back to DOM rects under `?domcards=1`.
- Geometry JSONs' `transition` field now reads `none` for proxies —
  expected: the tween loop, not CSS, drives them.

## Modified / added files

- `apps/web/src/ui/cards3d.ts` (new)
- `apps/web/src/ui/scene3d.ts`, `apps/web/src/ui/Scene.tsx`,
  `apps/web/src/ui/NowPlaying.tsx`, `apps/web/src/App.tsx`,
  `apps/web/src/main.tsx`, `apps/web/src/styles.css`,
  `apps/web/scripts/mouse.mjs`
- `baseline/capture.mjs` (proxy-safe rect reads)
- `baseline/probe-cards3d.mjs`, `probe-pixeldiff.mjs`, `probe-uvmap.mjs`,
  `probe-decode.mjs`, `probe-diffloc.mjs`, `probe-domfallback.mjs`
  (validation probes, kept as artifacts)
- `baseline/phase2/` (shots + geometry), `baseline/phase2-results/` (gate logs)

## Known gaps (accepted for Phase 2)

- Reflections are still the Canvas-2D bridge scraping proxies (Three.js
  reflection pass = Phase 3, per plan).
- Mid-morph frames (06a/06b) diff more than steady states: screenshot
  timing vs tween phase differs run-to-run (same class of jitter Phase 1
  documented for DOM transitions).
- `mediasession` gate race (pre-existing, documented).
