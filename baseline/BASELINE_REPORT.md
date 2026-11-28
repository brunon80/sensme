# Phase 0 baseline — now-playing album carousel (pre-Three.js)

Captured 2026-11-27 against the unmodified app (`dist` built from HEAD
`e463597`, served by `pnpm preview` at `http://127.0.0.1:4173/`).
No application source, token, or existing reference file was modified.
All artifacts live in `baseline/` (this directory).

## How to reproduce

```bash
cd apps/web && pnpm preview &            # serves dist/ on :4173
node baseline/capture.mjs                # regenerates shots/ + geometry/
for g in grid mouse marquee mediasession metadata mobile normalizer fourc-firefox; do
  (cd apps/web && node scripts/$g.mjs)   # behavior gates; logs in results/
done
```

`capture.mjs` imports the real tagged fixture
`fixtures/formats/03 Ghost Of Days Gone By.mp3` (embedded APIC artwork) 4×
under distinct paths via a throwaway CORS server on :4174 (nothing copied
into `dist/`), scores it for Morning, fixes the clock at 07:30, and drives
the carousel through real keyboard/mouse input. Import + WASM analysis of
the 4 full tracks takes ~45 s.

## 1. Existing test results (recorded, not fixed)

All 8 gates PASS on this machine — **no pre-existing failures**:

| Gate | Result | Checks |
|---|---|---|
| grid.mjs | OK | 6 |
| mouse.mjs | OK | 12 |
| marquee.mjs | OK | 3 |
| metadata.mjs | OK | 7 |
| mobile.mjs | OK | 9 |
| normalizer.mjs | OK | 4 |
| mediasession.mjs | ok:true (JSON asserts) | — |
| fourc-firefox.mjs | ok:true (Firefox, 4 tracks) | — |

Full logs: `results/*.log`.

## 2. Artifact inventory

- `shots/` — 12 golden screenshots: boot, normal stack, receding-stack+reflection
  clip, pending-next, pending-prev, mid-confirm-morph, mid-step-morph,
  fractional drag, viewports 480×272 / 960×544 / 1920×1080, reflection+waterline clip.
- `geometry/` — per-state card measurements (rect, transform matrix, `--np-*`
  custom props, opacity, zIndex, declared transition) + full `--moodwave-*`
  token dump; plus rAF traces of both morphs.
- `results/` — gate logs.
- `capture.mjs` — the capture tool itself (new file, baseline-only).

## 3. Geometry baseline (1280×720, dpr 1, queue pos 0 of 4)

Container `.nowplaying`: `perspective: 8640px` (=1200dvh),
`perspective-origin: 640px 324px` (50% 45%), z-index 10.

| card (np-idx) | rect x,y,w,h (px) | --np-scale | --np-tilt | opacity | zIndex |
|---|---|---|---|---|---|
| 0 (big) | 78, 141, 427, 453 | 1.0 | 31.5deg | 1 | 10 |
| 1 | 445, 209, 244, 246 | 0.55 | -7deg | 1 | 9 |
| 2 | 635, 242, 186, 189 | 0.42 | -14deg | 1 | 8 |
| 3 | 776, 266, 151, 153 | 0.34 | -21deg | 1 | 7 |

Notes for the Three.js port:
- Card plane size = `np.size` 0.62 × viewport height (446.4 px at 720); the
  rects above are the *projected* boxes (yaw 31.5° + CSS `scaleX` tiltFix
  compensation), not the plane size.
- Yaw pattern: front card +31.5° (= `tiltDeg`·`tiltFront` = 42·0.75),
  receding slots −7°, −14°, −21° (= ramp to −42° over `tiltRamp`=6).
- Bottom edges converge to the waterline: bottom = `waterlineY +
  (centerY+size/2 − waterlineY)·scale^floorExp` (floorExp 2).
- Pending state: staged card sits at `pendingScale` 0.72 in the big slot,
  old current card sits at the prev slot (scale 0.55, x −51.2px, opacity 0).
- Fractional drag (≈0.45 slot): slots blend linearly; the incoming card
  grows (0.83) while the outgoing card shrinks toward prev (0.72, fading).

## 4. Animation baseline

Declared (also embedded per-card in every geometry JSON):
`--np-x, --np-y, --np-scale, --np-tilt, opacity` each transition
**520 ms cubic-bezier(0.45, 0, 0.25, 1)** (`motion.npStepMs`).

Measured rAF traces (`geometry/06a-*.json`, `06b-*.json`):

- **Step morph** (←/→ stages a candidate): current card exits LEFT to the
  prev slot (scale 1→0.55, x 294.4→−51.2px, opacity 1→0); the next card
  advances slot 2→staged-big (scale 0.55→0.72, x 566.7→294.4px). Last value
  change at **t≈603 ms** (520 ms transition + start/rAF granularity).
- **Confirm morph** (Enter/START): staged card scales up in place
  (scale 0.745→1.0, tilt −3.57°→31.5°, y 338.8→367.2px, x constant).
  Last change at **t≈585 ms**.
- Drag mode disables transitions entirely (cards track the pointer 1:1);
  release re-enables them and the snap animates with the same 520 ms step.

## 5. Reflection + waterline baseline

- Waterline at `layout.waterlineY` = **0.55** → 396 px at 720 px height.
- Album-card reflections are NOT DOM elements: `renderCardLayer()`
  (`apps/web/src/ui/scene.ts`) scrapes each `.np-track img` bounding rect
  per frame, draws it mirrored about its own bottom edge, squashed by
  `water.cardReflect` = **0.55**, uploads it as the `uCards` WebGL texture;
  the water shader (`ui/water.ts`) samples it with the same wave
  displacement + 5-tap blur as the backdrop mirror.
- Water params (token dump in every geometry JSON): backdrop mirror
  `compress` 0.82, opacity near/far 0.85/0.70, blur 3→5 px, displacement
  amp near/far 75→300 px, two wave trains (amp .68/.32, ky .095/.055,
  speed 1.5/1.0), specular pow 40 amp 0.05.
- Visual: strongly compressed, rippled mirror below each card's base
  (see `shots/09-reflection-waterline.png`); backdrop photo mirrors below
  the waterline; text has its own DOM reflection (out of Three.js scope).

## 6. Limitations of this capture

1. **DPR 1 only** — headless Chromium defaults to `deviceScaleFactor: 1`;
   the app's DPR clamp (≤2) is not exercised. Re-capture with
   `deviceScaleFactor: 2` if pixel-level parity matters.
2. **Autoplay allowed** in headless (boot reached `playing`); on real
   browsers boot may stay stopped until START — visual states unaffected.
3. **Identical artwork ×4** — only one tagged fixture exists, so the
   receding stack shows the same cover 4×; per-card visual distinction is
   limited (geometry unaffected).
4. **Drag state is approximate** (~0.45 slot, not exactly 0.50) — the
   pointer pitch estimate differs slightly from App's `slotChain` pitch.
5. **Morph traces** sample at rAF granularity (~16 ms); measured settle
   times include ~60–80 ms of transition-start latency.
6. **No GPU readback** — the scene canvas has no `preserveDrawingBuffer`,
   so reflection pixels are recorded visually (screenshots) + by token
   values, not by pixel sampling.
7. `09-reflection-waterline.png` clip overlaps the caption row (bottom of
   frame) — cosmetic, kept as-is.
8. Viewport shots were taken at queue pos 1 (sequence state after the
   morph/drag sections) — steady states, but not pos 0.

## 7. Parity contract for later phases

Every Three.js phase must reproduce, within capture noise:
- the §3 geometry table (projected rects at 1280×720 and the 3 viewports),
- the §4 timing (520 ms, cubic-bezier(0.45,0,0.25,1), two-morph semantics),
- the §5 reflection (base-anchored mirror, 0.55 squash, wave distortion),
- all 8 behavior gates (`results/` must stay green).
