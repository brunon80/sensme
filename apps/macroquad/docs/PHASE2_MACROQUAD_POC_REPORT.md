# Phase 2 — Macroquad SensMe Now-Playing Scene PoC: Report

Scope: isolated proof of concept of the SensMe now-playing album stack in
Macroquad (480×272), evaluated against the production Three.js renderer
(`sensme` @ `2531aea`, unmodified). This is a technology experiment, not a
migration. Phase 2 stops here; Phase 3 requires explicit authorization.

All claims below are labeled **[measured]** (reproducible from this repo),
**[source-verified]** (checked against macroquad 0.4.16 / miniquad 0.4.11
vendored sources), or **[judgment]** / **[pending]**.

---

## 1. Implemented architecture

Nine modules under `src/`, rendering logic isolated from scene math:

| Module | Responsibility |
|---|---|
| `tokens.rs` | Design-token constants mirrored from `reference/tokens.json`; a test guards drift against the JSON. |
| `slotmodel.rs` | Pure port of `slotChain`/`slotFor`/`slotForFrac`/`cardGeom` (NowPlaying.tsx). No Macroquad dependency. |
| `tween.rs` | Port of the `cubic-bezier(0.45,0,0.25,1)` solver from `cards3d.ts` (Newton + bisection), f64 internals. |
| `scene.rs` | Queue position, two-step pending selection, per-card target feed, 520 ms eased tweens, painter's order, tiltFix. |
| `camera.rs` | Two `Camera` trait impls: `NdcCamera` (identity, fullscreen passes) and `CardCamera` (the calibrated perspective frustum reproducing CSS `perspective: 1200dvh` + `perspective-origin: 50% 45%`). |
| `shaders.rs` | GLSL **and** MSL sources for three materials (water, card/shadow/reflection, clear) + pipeline params. |
| `render.rs` | Texture baking (backdrop crop, shadow), CPU mesh rebuilds for card transforms, the three passes, mouse hit-test. |
| `snapshot.rs` | Deterministic JSON snapshot (see §10). |
| `main.rs` | Window, interactive loop, `--shot` deterministic capture mode, `--bench`. |

Frame passes (mirroring `scene3d.ts` + `cards3d.ts`):

1. **Reflection pass** into a 480×272 render target: explicit clear quad
   (Macroquad never auto-clears RTs — `PassAction::Nothing`), then the
   mirrored+squashed card clones, far-first, painter's order.
2. **Water/backdrop pass**: one fullscreen NDC quad with the ported water
   shader, sampling the backdrop photo (`Texture`) and the reflection
   layer (`uCards`). Above the waterline it is the photo; below, animated
   water with the composited card reflections.
3. **Card pass**: per card (far-first), shadow plane then card plane.

Per-card transforms are applied by rebuilding each quad's four vertices
on the CPU every frame (agreed PoC strategy; ~12 quads). All transform
logic is isolated in `card_frame`/`refl_frame`/`shadow_frame` so a
uniform-matrix strategy can be evaluated later without touching scene or
shader code. **[measured]**

Window resize is handled the way the reference handles viewport resize:
the backdrop crop is rebaked at the new size, the reflection render
target is recreated, water uniforms (`uW/uH/uWaterY`) and the camera
aspects track the live framebuffer, the shadow texture is rebaked with
the height-relative blur, and the slot chain re-chains for the new
aspect. Validated deterministically with `--shot idle --size 960x544`
and `--size 640x480` (`shots/poc_idle_960x544.png`,
`shots/poc_idle_640x480.png`): correct crop fit, waterline at 55%,
cards sized in viewport heights, no stretching. **[measured]**

## 2. Slot-model port and test coverage

- The port reproduces the reference calculation order exactly (anchor
  `0.23·aspect`, overlap 0.3, token scales 1.0→0.24 with geometric decay
  ratio 0.24/0.28 floored at `minScale` 0.09, right-edge stop condition).
- Reference values were extracted mechanically: `tools/gen_slotmodel_reference.mjs`
  copies the TS functions verbatim from `NowPlaying.tsx` @ 2531aea and
  emits `reference/slotmodel_expected.json` (11 slots at 480×272, plus a
  16:9 chain, pending chain, fractional samples, prev slot).
- Unit tests compare every slot's `centerX`/`scale`/`opacity` and every
  card's `centerY`/`tilt` against those values with tolerance 2e-6 —
  the only numerical difference is f32 (Rust/Macroquad) vs f64
  (JavaScript); the reference itself hands f32 to the GPU. **[measured]**
- Edge cases covered: single-card stack (token `centerY` reproduced
  exactly at scale 1), far-slot floor (`minScale`), yaw ramp
  (+31.5° → −42° at slot 6, clamped beyond), `k=−2` nonexistence,
  transition continuity across slot boundaries, pending candidate
  (`pendingScale` 0.72 at slot 0, slot-1 yaw angle).
- Total suite: **28 tests, all passing** (slot model, tween, camera,
  scene/navigation, render frames, snapshot, tokens drift guard). **[measured]**

## 3. Rendering implementation by layer

- **Background** — `renderBackdropTexture` ports `renderBackdropPhoto`
  (scene.ts): token crop band (0.2–0.7 of photo height) into the region
  above the waterline, bilinear resampling, same aspect-fit rules. The
  PoC uses `assets/bg_day.png` (the production day backdrop). **[measured]**
- **Album cards** — textured quads through the calibrated `CardCamera`;
  transform factorization identical to the CSS/Three chain
  `scale(s) rotateY(t) scaleX(tiltFix(t))`; painter's order
  `sort(10−|k|, k)` reproducing three's stable-sort tie (k=−1 before
  k=+1); no depth test (like the reference). **[measured]**
- **Shadows** — geometry separate from cards: a baked 256² Gaussian
  texture (σ ≈ 20.6px at viewH 272, fill rgba(0,0,0,0.6)) reproducing the
  DOM box-shadow `0 8px 40px rgba(0,0,0,.6)`, drawn on a quad enlarged by
  the blur margin (pad = 40/272/0.62) and offset down by 8px·scale. No
  hard edges, no stacking artifacts at any slot. **[measured]**
  (One real bug found and fixed here — see §12, L2.)
- **Individual card reflections** — each card gets a clone mirrored and
  squashed about its own base (`y′ = (1+cr)·yb − cr·y`, cr = 0.55),
  rendered into the reflection RT with the same camera and painter's
  order, then sampled by the water shader with the reference's 5-tap
  blur and 0.4/0.15 weights. Reflections follow their card's transforms
  exactly (same `CardFrame`). **[measured]**
- **Water** — the `scene3d.ts` fragment shader ported verbatim (see §4):
  slope-based displacement (central differences), depth-warped wave
  coordinates, compressed backdrop mirror, premultiplied composite of
  the card layer, specular glints, crest/trough shading, depth opacity.
  Not a static gradient: two `--water-t` frames differ in the water
  region (mean pixel diff 11.0) and are identical above the waterline
  (diff 0.0). **[measured]**

## 4. Shader architecture and backend-specific implementations

`src/shaders.rs` maintains **one GLSL (ES 100) and one MSL implementation
per material** — GLSL is never translated. A language-independent
algorithm spec is documented at the top of the module; the two
implementations differ only in the documented backend conventions:

- **Coordinate convention**: the shader works in device pixels with `sy`
  measured from the top edge. GLSL derives it as `uH − gl_FragCoord.y`
  (GL frag coords are bottom-origin); MSL uses `in.position.y` directly
  (Metal's fragment position is top-origin). All other math is identical.
- **Uniform packing**: macroquad packs `Projection` @0, `Model` @64,
  `_Time` @128, then custom uniforms in `MaterialParams` order; the MSL
  `Uniforms` structs declare fields in exactly that layout (water: 16
  Float1 scalars @144..208, `float4 uWaves[6]` @208). **[source-verified]**
- **Texture indices**: fixed order `Texture` @0, reserved
  `_ScreenTexture` @1, custom textures from @2 — `uCards` binds at
  `texture(2)`/`sampler(2)` in MSL. **[source-verified]**
- **Attributes**: bound by name — `position`/`texcoord`/`color0`
  (exactly these names); `color0` arrives as raw bytes (÷255 required).
  **[source-verified + measured]**
- **Blend states**: water `(ONE, ONE_MINUS_SRC_ALPHA)` (the reference's
  premultiplied composite); card material `(SRC_ALPHA,
  ONE_MINUS_SRC_ALPHA)` (three.js NormalBlending equivalent — this is
  what makes the RT accumulation premultiplied); clear quad `(ZERO, ZERO)`
  over transparent black. All expressible via
  `MaterialParams.pipeline_params.color_blend`. **[measured on GL]**
- **Render-target orientation**: Metal stores RT row 0 at NDC y=+1,
  OpenGL at y=−1. `CardCamera::flip_y` (set only on Apple targets when
  rendering the RT) left-multiplies diag(1,−1,1,1) so the reflection
  layer is GL-oriented on both backends and the water shader samples it
  identically. **[source-verified; runtime pending macOS]**
- **Backend selection**: macroquad does not expose the live backend to
  user code and miniquad panics on a mismatched source variant, so
  selection follows the supported platform configuration:
  `miniquad::window::apple_gfx_api()` on Apple targets, GLSL elsewhere.
  **[source-verified]**

## 5. Metal compatibility assessment

- Every custom material (water, card, clear) has a complete MSL
  implementation with the verified uniform/attribute/texture binding
  contracts above. **[source-verified]**
- No application-level rendering path depends on OpenGL-only
  functionality: cameras use macroquad's public `Camera` trait, render
  targets use `render_target_ex`/`render_pass`, blending and clear
  semantics are backend-neutral miniquad APIs. The only backend-specific
  code is the documented shader pairs, the RT y-flip, and the source
  selection — all behind cfg/platform queries. **[source-verified]**
- miniquad's Metal backend is the default on Apple targets
  (`AppleGfxApi::Metal`), so a macOS binary gets Metal without extra
  configuration. **[source-verified]**
- **Not runtime-validated**: no macOS machine in this environment. The
  MSL sources compile-checkable only on macOS (macroquad embeds them as
  strings; miniquad passes them to `MTLDevice newLibraryWithSource`).
  See §6 for the pending validation list.

## 6. Native macOS build/runtime validation status

**[pending]** — not attempted (no macOS environment available; faking it
is explicitly disallowed). Pending items, in order:

1. `cargo build` on macOS (aarch64-apple-darwin) — macroquad/miniquad
   Metal backend compiles the embedded MSL at runtime, so shader
   compile errors surface at first frame, not build time.
2. Smoke run: window + the six `--shot` states.
3. Verify the RT y-flip assumption by comparing `poc_idle.png` against
   the GL capture (the water shader samples the reflection layer with
   identical math on both backends; a flip bug would mirror the card
   reflections).
4. Confirm `apple_gfx_api()` reports Metal under the default `Conf`.

Everything Metal-related in this PoC is therefore *implemented and
source-verified*, not *runtime-proven*.

## 7. Navigation and transition behavior

- Two-step pending selection ported from `App.tsx`: `→`/`←` stage a
  candidate (base = pending ?? pos, clamped at queue ends), Enter/Space
  confirms, Esc cancels; card click stages a side card / confirms the
  current one (`onNpCardClick` semantics). Mouse hit-test raycasts the
  card planes front-first. **[measured (unit tests + interactive)]**
- 520 ms morphs with the exact reference easing: the bezier port matches
  the TS solver at sampled points to <1e-6. Retargeting mid-transition
  restarts from the current tweened values (no discontinuity — unit
  tested). Tween endpoints are exact. **[measured]**
- Staged candidate renders the whole chain re-rooted at the candidate
  with slot-0 scale 0.72 and the slot-1 yaw angle; the outgoing card
  glides out at k=−1 fading to 0. **[measured]**
- Deterministic simulation time drives all tweens, so `--shot` captures
  exact transition fractions (25/50/100%). **[measured]**

## 8. Native build and runtime results

**[measured]** on Linux (WSL2), macroquad 0.4.16 / miniquad 0.4.11:

- `cargo fmt --check` — clean.
- `cargo test` — 28 passed, 0 failed.
- `cargo check` / `cargo build` (debug + release) — clean, zero warnings.
- Window smoke test under Xvfb — runs indefinitely, no errors.
- `--shot` mode — all six states captured at 480×272 (see §11).
- Water animation determinism — see §3.

## 9. WASM compilation results

**[measured]** `cargo check --target wasm32-unknown-unknown` passes with
no target-specific code changes (no native-only APIs used; asset loading
is macroquad's own, which has a browser path). Runtime browser behavior
was not exercised (out of scope per the phase brief).

## 10. JSON snapshot format

`shots/poc_<state>.json` — purpose-compatible with the production
`window.__moodwave.cards3d()` seam: same field names (`queueIdx`, `k`,
`position`, `rotationY` (rad), `scale`, `opacity`, `rect`), plus PoC
extras (`tilt` (deg), `reflection.{squash,baseY}`, `pos`, `pending`,
`transitionProgress`, `simTimeMs`). Rects are the projected four-corner
bounds in canvas px (480×272; the reference rects at 960×544 are halved
for comparison). Reference captures: `shots/ref_<state>.json`
(`{t, snap}` where `snap` is the verbatim `cards3d()` output).

## 11. Screenshot comparison results

Protocol: PoC `--shot` at 480×272; reference app (`pnpm preview`,
read-only) under Playwright at 960×544, seeded via the
`window.__moodwave.importFiles` seam with the six tagged MP3s, driven
with the same key sequence (`tools/ref_capture.mjs`). Six states:
idle, nav25, nav50, nav100, pending, final.

**Geometry gate** (`tools/compare_snapshots.mjs`, threshold 0.01
half-scale px):

| State | Result |
|---|---|
| idle | **all 6 cards, all fields OK** (world pos, rotationY, scale, opacity, projected rect) |
| nav100 | **all OK** |
| pending | **all OK** |
| final | **all OK** (5 cards, k=−1..3) |
| nav25 / nav50 | fields match the same interpolation law at a slightly later progress — see below |

**Transition-equivalence gate** (`tools/easing_gate.mjs`): for each
mid-transition reference snapshot, the eased progress `e` is solved from
the k=0 card's scale; every card's every field (pos.x, pos.y, rotY,
scale, opacity) then equals `from + (to−from)·e` between the reference's
own idle/pending endpoints with **max Δ = 0.00000** (both nav25 and
nav50). This proves the reference's interpolation law and the PoC's are
identical; the raw nav25/nav50 deltas are purely capture timing — the
reference's rAF-poll capture overshoots the progress threshold by ~1
frame on the steep part of the easing curve (frame-quantized, not an
implementation difference). Classification: **exact** (static states),
**minor numerical difference — capture timing** (mid-transition raw
deltas).

**Visual inspection** (`shots/cmp_<state>.png` side-by-sides,
`shots/cmp_water.png` water close-up):

- Perspective, card alignment, overlap, yaw, reflection placement and
  squash, waterline position: **visually equivalent**.
- Wave character (frequency growth, slope displacement, blur, specular):
  **visually equivalent**; wave *phase* differs because the PoC pins
  water time (`--water-t 12`) while the reference runs wall-clock —
  expected, time-dependent.
- Shadow softness and strength: **visually equivalent** after the
  color0 fix (§12 L2).
- Backdrop photo differs (PoC: day lake; reference session entered a
  channel whose background is the night/ferris-wheel photo): **material
  difference — asset selection**, not rendering; channel→background
  selection is out of PoC scope.
- Track caption + button-hint overlays in the reference: React DOM UI,
  **out of scope** by design.
- No transition discontinuities observed across the 25/50/100% triple.

## 12. Known visual and technical limitations

1. **JPEG not decodable by default** — macroquad 0.4.16 enables only
   PNG/TGA in its `image` dependency. PoC assets were converted to PNG
   (no new dependency). A real app would add the `image` crate with the
   jpeg feature or pre-convert. **[measured]**
2. **`color0` raw-byte trap** — custom shaders receive vertex color as
   0..255; using it directly clamps alpha to 1 (this made shadows render
   as opaque black squares until fixed with ÷255). Documented in
   `shaders/README.md`. **[measured]**
3. **Render targets are never auto-cleared** (PassAction::Nothing) —
   handled with an explicit clear-quad pass; easy to forget, a footgun
   for porting. **[source-verified + measured]**
4. **No per-object model matrix API** — CPU mesh rebuild per frame
   (agreed for the PoC; fine at ~12 quads, would need a uniform-matrix
   material strategy at scale). **[judgment]**
5. **MSL runtime-unvalidated** (§5/§6) — the single largest open item.
6. **Shadow is a baked-texture approximation** of the DOM box-shadow
   (Gaussian σ from the CSS blur radius), not a live blur; visually
   equivalent at all slots, but exactness vs CSS is pixel-approximate.
   **[judgment]**
7. **Backdrop selection, caption UI, audio, channel grid** — out of
   scope by design; the PoC is the now-playing scene only.
8. **WASM runtime not exercised** (compile-only gate). **[measured]**

## 13. Performance observations

**[measured, conservative]** Release build under Xvfb (llvmpipe
*software* GL, no GPU): 240 frames in 0.494 s = **2.06 ms/frame** at
480×272 with 12 card quads + 12 shadow quads + 12 reflection quads +
2 fullscreen passes + a 480×272 render target. On any real GPU this
scene is trivial; PSP-target framerates are not at risk from the
rendering side. No optimization work was needed or done.

## 14. Recommendation

**Macroquad merits further exploration — proceed to a scoped Phase 3
proposal, but do not migrate now.** Evidence against the phase's
decision criteria:

- *Album stack fidelity*: **yes** — static geometry is exact to the
  production renderer (≤0.01 px at half scale), transitions provably
  identical (Δ=0 at matched progress).
- *Water/reflections without significant compromises*: **yes** — the
  reference shader ports verbatim; the only adaptations are documented
  backend conventions (frag-coord origin, RT orientation).
- *One design for OpenGL and Metal*: **structurally yes** (public
  `Camera` trait, backend-neutral pipelines, shader pairs), **runtime
  unproven on Metal** — this is the gating unknown.
- *GLSL+MSL maintainability*: **manageable but doubled** — two sources
  per material must be kept in lockstep; the algorithm-spec +
  convention-table pattern in `src/shaders.rs` keeps it reviewable.
- *Slot model portability*: **yes** — pure math, ported and pinned by
  reference-value tests.
- *Transition equivalence*: **yes** (proven above).
- *Maintainability/simplicity*: **good** — ~2.5k lines of Rust including
  tests, no unsafe, small API surface; the footguns found (color0, RT
  clears, JPEG) are documentation-level, not architectural.
- *Native macOS binary realistic*: **plausible, unproven** — Metal path
  exists by default in miniquad; needs one macOS session to validate.
- *Advantages over the current renderer*: the measurable one so far is
  **distribution** (a native offline binary without a browser shell),
  consistent with the project's offline-first mission. Rendering
  capability is at parity, not ahead.

Recommended next step (requires authorization): a short **macOS
validation spike** (items in §6) before any broader Phase 3. If the MSL
path validates, a Phase 3 could evaluate the remaining UI surfaces
(channel grid, transitions between screens) and the uniform-matrix
rendering strategy; if it doesn't, the experiment ends with a clean,
cheap negative result. Three.js remains the production implementation.

---

### Artifacts

- PoC screenshots: `shots/poc_{idle,nav25,nav50,nav100,pending,final}.png`
- Reference screenshots: `shots/ref_{…}.png` (960×544)
- Side-by-sides: `shots/cmp_{idle,nav50,nav100,final}.png`, `shots/cmp_water.png`
- Snapshot JSONs: `shots/poc_*.json`, `shots/ref_*.json`
- Gates: `tools/compare_snapshots.mjs`, `tools/easing_gate.mjs`,
  `tools/ref_capture.mjs`, `tools/gen_slotmodel_reference.mjs`
- Production repo state at completion: HEAD `2531aea`, working tree
  unmodified (only the 4 pre-existing untracked `docs/integration/`
  files); no commits made anywhere.
