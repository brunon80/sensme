# Phase 4 — Performance, Resource Lifecycle and Hardening

Status: **complete, awaiting approval.** Nothing committed.

Scope: stabilization of the Phase 1–3 rendering architecture — profiling,
resource lifecycle audit + fixes, WebGL context-loss handling, fallback
validation, regression. No visual changes, no token changes, no new
shaders or effects.

All artifacts live in `baseline/phase4/` (probes + JSON + screenshots +
gate logs).

## 1. Profiling methodology and environment

Probes:

| probe | what it measures | artifact |
|---|---|---|
| `probe-gpu.mjs` | which GL renderer headless Chromium actually gets | stdout |
| `probe-perf4.mjs` | frame time × CPU time × memory: 4 viewports × 3 motion states × reflection on/off | `perf.json` |
| `probe-dpr2.mjs` | DPR-2 (2560×1440 device px) frame/CPU/memory | `dpr2.json` |
| `probe-lifecycle.mjs` | texture-cache bounds, resize/phase churn, JS heap (TRACKS env) | `lifecycle.json`, `lifecycle-60.json` |
| `probe-context.mjs` | WebGL context loss → watchdog restore → visual recovery | `context.json`, `ctx-*.png` |
| `probe-fallback.mjs` | 3D / `?domcards=1` / WebGL-blocked modes | `fallback.json`, `fallback-*.png` |
| `probe-strict.mjs` | React StrictMode dev remount cycle | `strictmode.json`, `strictmode.png` |
| `probe-diffgrid.mjs` | spatial localization of screenshot diffs | stdout |

App-side instrumentation added (cheap, always-on):

- `Scene.tsx`: per-frame CPU time of the scene pipeline (tween update +
  texture upload + GL submission) in a fixed 300-sample ring buffer,
  exposed as `window.__moodwave.perf()`. Two `performance.now()` calls
  per frame, no steady-state allocation.
- `Scene3D.debugInfo()` via `window.__moodwave.scene()`: three.js GPU
  object counts (`renderer.info.memory`), program count, draw calls,
  `contextLost` flag, RT dimensions.
- `?noreflect=1` — diagnostic-only flag that skips the reflection
  render-target pass (measurement A/B, not a product feature).

### Hardware GPU availability

`probe-gpu.mjs`: headless Chromium on this WSL2 machine reports
`ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero)), SwiftShader
driver)` — **software rasterization only**; forcing
`--use-gl=angle --use-angle=d3d11` still lands on SwiftShader. No
hardware GPU is exposed to the test environment, so **no hardware GPU
performance is claimed anywhere in this report**. What the measurements
DO support:

- frame-time scaling with pixel count (raster-load proxy),
- the reflection-pass A/B delta (a lower bound: software raster is
  slower than any real GPU),
- CPU-side pipeline time, which is hardware-independent.

## 2. Performance measurements

### Frame time (rAF deltas, dpr 1, SwiftShader, final build)

| viewport | static | transition | drag | refl OFF static | CPU ms/frame (refl on → off) |
|---|---|---|---|---|---|
| 480×272 | 16.0 | 16.0 | 16.0 | 16.0 | 0.54 → 0.43 |
| 960×544 | 24.6 | 24.3 | 24.3 | 22.9 | 0.30 → 0.23 |
| 1280×720 | 33.8 | 33.8 | 33.7 | 33.4 | 0.28 → 0.26 |
| 1920×1080 | 72.3 | 69.8 | 71.0 | 69.4 | 0.36 → 0.25 |

### DPR 2 (1280×720 CSS → 2560×1440 device px)

| config | static | transition | CPU ms/frame | RT |
|---|---|---|---|---|
| refl on | 125.8 | 126.6 | 0.69 | 2560×1440 |
| refl off | 128.0 | 124.0 | 0.68 | — |

Observations:

- Frame time is dominated by the fullscreen water shader (scales
  ~linearly with device pixel count under software raster): ~60 fps at
  480×272, ~14 fps at 1920×1080 **under SwiftShader only**. On hardware
  this is a light fragment load (one textured pass + 5-tap blur below
  the waterline).
- Card motion (continuous transitions, fractional drag) adds **no
  measurable frame cost** at any viewport: the card + reflection passes
  are ≤ ~25 quads each.
- Reflection RT pass: refl-on vs refl-off frame time is within run
  noise at every viewport in this matrix (the pass is small next to the
  fullscreen shader). The Phase 3 A/B measured its cost directly:
  ~2 ms/frame at 720p, ~9 ms at 4× pixels under software raster —
  a lower bound on hardware savings, and it replaced Phase 2's
  per-frame DOM scrape + full-texture re-upload.
- CPU pipeline time (JS tweens + texture upload + GL submission):
  **0.23–0.69 ms/frame** — hardware-independent, ~2–4% of a 16.7 ms
  budget.
- GPU time: not directly measurable — Chromium does not expose
  `EXT_disjoint_timer_query`, and under SwiftShader GPU work runs on
  the CPU anyway (frame time already includes it).
- CPU submission vs raster split: CPU pipeline ≤ 0.7 ms vs 16–126 ms
  frame time confirms the pipeline is raster-bound in this environment.

### Texture / render-target memory (analytic + measured counts)

| resource | size |
|---|---|
| backdrop texture (`uTex`) | w·h·4 bytes (device px) |
| reflection RT (`uCards`, 3D mode) | w·h·4 bytes |
| scrape canvas texture (`uCards`, DOM mode) | w·h·4 bytes |
| artwork cache | ≤ 48 decoded bitmaps (LRU, §3) |

At 1920×1080: backdrop 8.3 MB + RT 8.3 MB ≈ 16.6 MB — bounded, reused
across frames (`setSize` on resize, no per-frame allocation). At DPR-2
1280×720: 2560×1440 → 14.7 MB each.

## 3. Resource lifecycle audit

Audit of every GPU/DOM resource:

| resource | allocation | reuse | disposal |
|---|---|---|---|
| card plane geometry | 1× shared `PlaneGeometry` | all cards + refl clones + shadows | `Cards3D.dispose()` |
| card materials | per card (main + refl + shadow) | per card across target updates | on card removal + `clear()` |
| artwork textures | per record (main + refl pair sharing one GPU `Source`) | LRU cache (fixed, below) | LRU eviction + `dispose()` |
| placeholder textures | per CarouselEntry (bounded set) | shared | `dispose()` |
| shadow texture | 1× shared | rebuilt only on viewport-height change (**was: every `setSize` — fixed**) | old one disposed on rebuild |
| reflection RT | 1× `WebGLRenderTarget` | reused; `setSize` on resize; realloc on context restore | `Scene3D.dispose()` |
| backdrop / scrape textures | 1× each | reused; full re-upload only on size change | `dispose()` |
| DOM proxies | per card (automation anchors only) | driven by tween loop | unregistered on unmount (`setProxyFor(id, null)`) |
| rAF loop | 1× per Scene mount | — | `cancelAnimationFrame` on unmount |
| resize listener | 1× per Scene mount | — | removed on unmount |
| context-lost/restored listeners | 2× per Scene3D | — | removed in `dispose()` |
| watchdog timer | ≤1 pending per Scene3D | — | cleared on restore + `dispose()` |

### Fix: unbounded artwork texture cache → bounded LRU

Audit finding: `Cards3D.textures` (keyed by record id) grew with every
distinct album ever displayed — unbounded GPU memory for large
libraries. Fixed with an LRU cache (cap 48 pairs):

- Map insertion order = recency; cache hits re-insert (touch).
- On overflow, least-recently-used pairs are disposed — pairs still
  referenced by a live card are never evicted (a visible card can never
  lose its texture; worst case the cache exceeds the cap by the live
  window, bounded by the slot chain: 11 live cards measured at 16:9).
- Cap 48 ≈ 4× the live window: scrubbing back and forth never thrashes
  decode/upload; worst-case GPU cost 48 × decoded artwork
  (typ. 500²–1200² RGBA ≈ 1–5.8 MB) ≈ 48–280 MB bounded.

### Stress results (`probe-lifecycle.mjs`, 40 APIC-tagged tracks)

| stage | GPU textures (three counter) | JS cache | live cards | JS heap |
|---|---|---|---|---|
| after boot | 25 | 11 | 11 | 6.7 MB |
| after 40× next (lap 1) | 29 | 40 | 2 (queue end) | — |
| after 40× prev (lap 2) | 29 | 40 | 11 | — |
| after 18× resize/DPR churn | 29 | 40 | 11 | 9.1 MB |
| after 10× enter/exit phase churn | 75 | 40 | 11 | 8.9 MB |

Interpretation: the JS cache is what owns texture memory — it stayed at
40 (below the 48 cap, so no eviction yet; see the 60-track run below).
The GPU counter climbing 29 → 75 with a FLAT cache is three.js lazily
uploading already-cached pairs as more of the 40 records get displayed
(main + refl variants are counted separately; the RT texture is not in
this counter). Geometries (2), programs (5) and the RT are constant;
JS heap is flat (6.7 → 9.1 → 8.9 MB). Zero errors.

60-track run (`lifecycle-60.json` — exceeds the cap, exercises eviction):

| stage | GPU textures (three counter) | JS cache | live cards | JS heap |
|---|---|---|---|---|
| after boot | 25 | 11 | 11 | 8.1 MB |
| after 60× next (lap 1, queue end) | 7 | **48** | 2 | — |
| after 60× prev (lap 2) | 25 | **48** | 11 | — |
| after 18× resize/DPR churn | 25 | **48** | 11 | 9.0 MB |
| after 10× enter/exit phase churn | 99 | **48** | 11 | 10.0 MB |

The cache pins at exactly 48 once more than 48 records are touched —
eviction works (lap 1's counter drop to 7 shows disposed off-screen
textures releasing GPU memory). The final 99 is the bounded steady
state: 48 cached pairs × 2 counted texture objects (main + refl
variants share one GPU `Source` but are counted separately) + backdrop
+ scrape ≈ 99. Actual GPU artwork footprint = 48 decoded bitmaps,
never more. JS heap flat (8.1 → 10 MB), geometries/programs/RT
constant, zero errors.

### StrictMode / mount-unmount (`probe-strict.mjs`)

The dev build runs React StrictMode's double-effect (Scene3D
create → dispose → create on mount). Result: valid scene after the
cycle — RT allocated (1280×720), 4 live cards, reflection pixels
non-blank (160,137,243 / 111,90,68), **zero console/page errors**
(`strictmode.json`, `strictmode.png`). Production builds run effects
once; `Scene` is an app-level component that never unmounts during a
session. `npCards` is a module singleton by design: its GPU objects are
renderer-scoped and re-upload lazily on the next render after a
renderer swap (verified by the StrictMode cycle).

## 4. WebGL context lifecycle

three.js already: preventDefaults `webglcontextlost` (enabling restore),
early-returns from `render()` while lost, and on `webglcontextrestored`
rebuilds **all** GL bookkeeping (`initGLContext()` recreates
properties/textures/geometries/binding states/programs), so every
texture, RT, geometry and program re-uploads lazily.

Phase 4 additions in `Scene3D`:

- `webglcontextlost` / `webglcontextrestored` listeners (removed on
  `dispose()`); `draw()` skips all GL work while lost.
- On restore: canvas textures re-primed (`needsUpdate` + size reset)
  and the reflection RT is dropped so `draw()` reallocates it fresh.
- **Watchdog**: manual context losses have no automatic restore; after
  3 s still-lost, the app calls `WEBGL_lose_context.restoreContext()`.
  Bug found by `probe-context.mjs`: the extension must be fetched while
  the context is ALIVE (`getExtension` returns null once lost) — the
  first watchdog iteration never fired; fixed by caching the extension
  at `create()` time.

### Probe results (`probe-context.mjs`)

| stage | sampled pixels (card / reflection band / backdrop mirror) | `contextLost` | errors |
|---|---|---|---|
| before loss | 160,137,243 / 106,87,64 / 235,235,235 | false | none |
| lost (1 s) | 0,0,0 / 0,0,0 / 0,0,0 (canvas transparent over page bg) | true | none |
| restored (watchdog, ~5 s) | 160,137,243 / 161,149,137 / 229,217,198 | false | none |

Full recovery: the card pixel is identical; the reflection band and
backdrop mirror differ only by wave phase (time-driven shader); the RT
is reallocated (1280×720); the card snapshot is still valid (3 cards);
zero console/page errors. Screenshots: `ctx-before.png`,
`ctx-lost.png`, `ctx-restored.png`.

Renderer recreation (new Scene3D on the same canvas) is exercised by
the StrictMode cycle above; texture re-upload and RT recreation are
exercised by the context-restore path.

Limitation: if the browser never restores the context and
`WEBGL_lose_context` is unsupported (`loseExt` null), the scene stays
frozen (audio + DOM UI keep working). Switching to the Canvas-2D
renderer after a loss is not possible on the same canvas (a canvas
cannot host two context types); a canvas-replacement recovery path was
deliberately not added — destabilizing for a rare case (see §9).

## 5. DOM fallback and feature detection (`probe-fallback.mjs`)

| check | 3D (default) | `?domcards=1` | WebGL blocked at init |
|---|---|---|---|
| renderer mode (`cards3d()`) | `three` | `dom` | `dom` |
| visible DOM cards / proxies | 0 visible / 4 proxies | 4 visible / 0 | 4 visible / 0 |
| duplicate visible cards | none | none | none |
| scene diagnostics | WebGL, RT 1280×720 | WebGL, no RT (scrape feeds `uCards`) | null → Canvas-2D `drawScene` |
| reflection pixels (2 samples) | 146,127,108 / 114,43,24 | 167,151,134 / 112,43,23 | 109,96,84 / 81,28,17 |
| keyboard navigation | ✓ | ✓ | ✓ |
| errors | none | none | none |

- Proxies are `visibility: hidden; pointer-events: none` (styles.css
  `.np-proxy`) — no duplicate visible cards in 3D mode; clicks raycast
  onto the 3D planes.
- WebGL-blocked case: `probeWebGL()` fails → `cards3DEnabled` false →
  visible DOM cards from boot; `Scene3D.create` returns null →
  Canvas-2D fallback draws backdrop + water + scrape reflections. The
  atomic mid-session switch (`npCards.setUnavailable()`) was verified
  in Phases 1–2.
- Rollback flag stays operational; DOM-mode reflection pixel-correctness
  against Phase 0 was re-proven in Phase 3 (`baseline/phase3-dom/`).

## 6. Regression validation

### Gates (final build, logs in `baseline/phase4/gates/`)

grid ✓ mouse ✓ marquee ✓ metadata ✓ mobile ✓ normalizer ✓
fourc-firefox ✓ — **7/8 pass**.

`mediasession` ✗ — the identical documented pre-existing race
(`playing.duration: 0`: the gate snapshots before the audio element
reports duration). Proven pre-existing in Phase 1 (old HEAD build fails
the same) and Phase 2 (DOM-fallback path fails the same). Unchanged by
this phase; tracked separately.

### Visual comparison vs Phase 0 (`baseline/phase4/shots`, 4 viewports)

| shot | above water | below water |
|---|---|---|
| 01-boot-initial | 2.3 / 182 | 5.8 / 168 |
| 02-normal-selected | 2.3 / 182 | 15.1 / 165 |
| 03-receding-stack-reflection | 5.6 / 182 | 15.1 / 140 |
| 04-pending-next | 2.4 / 157 | 4.5 / 111 |
| 05-pending-prev | 2.8 / 182 | 16.8 / 171 |
| 06a-mid-confirm-morph | 4.0 / 182 | 7.6 / 201 |
| 06b-mid-step-morph | 9.1 / 191 | 12.1 / 202 |
| 07-drag-fractional | 3.1 / 127 | 6.1 / 128 |
| 08-viewport-480×272 | 10.6 / 184 * | 15.1 / 172 |
| 08-viewport-960×544 | 2.2 / 101 | 7.2 / 129 |
| 08-viewport-1920×1080 | 1.6 / 185 | 14.3 / 162 |
| 09-reflection-waterline | 4.3 / 114 | 19.1 / 178 |

Below-water numbers sit in the documented wave-phase noise band
(time-driven shader, different `performance.now()` origins per capture
run) — same magnitudes as Phases 1–3.

\* The 480×272 above-water outlier was investigated and is **capture
timing jitter, not a regression**: the card geometry JSONs are
identical to Phase 0 (≤0.1 px on every card rect), and a back-to-back
second capture run (`baseline/phase4/capture-b/`) diffs **0 / 0**
above water at that viewport against the first run. The diff grid
(`probe-diffgrid.mjs`) localized the outlier to the card region —
a frame caught mid-reflow-tween after the viewport change.

### Phase 2 → Phase 4 isolation

Above water: **0 / 0** in every steady state (identical card render);
below water 2.8–9.1 (wave jitter). The only above-water movers are the
mid-morph frames (06a/06b, tween-phase jitter) and the 480×272
outlier above.

## 7. Modified files (Phase 4 delta on top of Phase 3)

- `apps/web/src/ui/cards3d.ts` — LRU artwork cache (cap 48, live-card
  protection); shadow texture rebuilt only on viewport-height change;
  `cacheSize` added to the automation snapshot (diagnostics).
- `apps/web/src/ui/scene3d.ts` — context-loss listeners + lost-state
  guard in `draw()`; restore re-priming (textures + RT); 3 s restore
  watchdog with cached `WEBGL_lose_context` extension;
  `setReflectionEnabled()` diagnostic; `debugInfo()`.
- `apps/web/src/ui/Scene.tsx` — per-frame CPU perf ring buffer +
  `__moodwave.perf()` / `__moodwave.scene()` diagnostics seams;
  `?noreflect=1` diagnostic flag wiring.
- `apps/web/src/main.tsx` — `__moodwave` typing for the new seams.
- Probes + artifacts: `baseline/phase4/*` (probes, `perf.json`,
  `dpr2.json`, `lifecycle*.json`, `context.json`, `fallback.json`,
  `strictmode.json`, `shots/`, `capture-b/`, `gates/`).

No legacy code removed: the Canvas-2D fallback, `renderCardLayer`
scrape, DOM proxies and `?domcards=1` all remain operational (proven
in §5).

## 8. Known limitations

- No hardware GPU in the test environment (SwiftShader only) — hardware
  frame times / GPU timestamps are NOT measured; only CPU-side times
  and software-raster proxies. Re-run `probe-perf4.mjs` on real GPU
  hardware for deploy numbers.
- `EXT_disjoint_timer_query` unavailable in Chromium → no direct GPU
  timestamps even on hardware.
- Context loss without `WEBGL_lose_context` support and without
  browser auto-restore → frozen scene (documented in §4).
- three.js `renderer.info.memory.textures` counts uploaded texture
  objects, not JS cache entries (main + refl variants count separately;
  the RT texture is not counted) — interpret counts accordingly.
- `performance.memory` is unavailable in headless Chromium; JS heap is
  read via CDP `Performance.getMetrics`.
- Capture runs occasionally catch mid-tween frames (06a/06b, and the
  480×272 outlier) — documented since Phase 0; use the second-run
  control (`capture-b/`) when a steady-state shot looks off.
- MediaSession gate race (`playing.duration: 0`) — pre-existing,
  unchanged, tracked separately (§6).

## 9. Recommended next steps

1. Re-run `baseline/phase4/probe-perf4.mjs` + `probe-dpr2.mjs` on a
   machine with a real GPU adapter (Windows Chrome / Linux with GPU
   drivers) to obtain hardware frame times; the SwiftShader A/B deltas
   give the expected ordering.
2. If the library can grow very large, consider a memory-budgeted
   cache (bytes instead of count) once real artwork sizes are known —
   the current cap (48) is a count bound with a documented worst case.
3. Optional hardening: canvas-replacement recovery if the context
   stays lost (recreate the canvas element + Scene3D, falling back to
   Canvas-2D if WebGL is truly gone). Deliberately deferred: rare path,
   higher destabilization risk.
4. Fix the pre-existing MediaSession gate race (await
   `durationchange` before snapshotting) as a separate, scoped change.
5. Await approval to commit Phases 1–4 (all uncommitted since
   `e463597`).
