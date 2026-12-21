# Phase 1 — Macroquad UI/UX exploration report

Date: 2026-12-08
Status: Phase 1 complete (reconnaissance + setup only; no prototype implemented)
Reference app: `brunon80/sensme` @ `main` `2531aea` (Moodwave)
PoC project: `/home/bruno/projects/sensme-macroquad-poc` (standalone, outside the production repo)

---

## 1. Repository structure inspected

Confirmed identity: working directory `/home/bruno/projects/sensme`, remote
`git@github.com:brunon80/sensme.git`, branch `main`. This is the Moodwave
production repository — **not** the frozen reconstruction repository (which
remains untouched and was not used).

- `crates/` — Rust workspace (`members = ["crates/*"]`): `moodwave-audio`,
  `moodwave-core`, `moodwave-cli`, `moodwave-ffi`, `moodwave-psp-orig`,
  `moodwave-wasm`; `sensme-orig` is vendored and workspace-excluded.
- `apps/web/` — the shell under study: React 18.3 + Vite 6 + TypeScript 5.7,
  **three 0.187** (`@types/three` 0.187), `moodwave-wasm` (local wasm-pack
  package), Playwright for gates.
- `contracts/design-tokens/` — `tokens.json|css|ts`: single source of truth
  for all visual values (canvas 480×272, layout ratios, colors, type scale,
  motion durations, water parameters).
- `contracts/generated/` — ts-rs generated types (not relevant to rendering).
- `docs/UI_SPEC.md` — per-screen spec (§0 design language, §1 channel grid,
  §2 now playing, …) with the fidelity gate; `docs/UI_REFERENCES/` —
  provenance + interaction model. `references-local/` (untracked) holds the
  R-6 PSP photo/video captures.
- `spike/rn-spike/` — unrelated React Native spike.

## 2. Relevant Three.js components and files

All in `apps/web/src/ui/` (≈2 000 LOC):

| File | Responsibility |
|---|---|
| `Scene.tsx` | One full-screen `<canvas>`; single rAF loop; DPR clamp ≤2; backdrop crossfade orchestration (320 ms); attaches `Scene3D` + `Cards3D`; perf ring buffer. |
| `scene3d.ts` | `Scene3D`: fullscreen-quad water pass (GLSL ES 100, ported bit-for-bit from the old hand-written renderer). Above `waterlineY` samples the backdrop photo; below: slope-based wave displacement (6 wave trains), perspective-compressed mirror, 5-tap depth-growing blur, fake-normal specular glints, depth opacity fade. Composites the card-reflection layer (`uCards`) from a `WebGLRenderTarget`. Premultiplied blend `(ONE, ONE_MINUS_SRC_ALPHA)`, no depth buffer, painter's order. WebGL context-loss handling. |
| `cards3d.ts` | `Cards3D` (module singleton `npCards`): album cards as 3D planes (`PlaneGeometry(1,1)`, `MeshBasicMaterial`, `depthTest:false`, `renderOrder` = CSS zIndex). `PerspectiveCamera` calibrated to CSS `perspective: 1200dvh` (fov = 2·atan(0.5/12), eye z = 12 world units, world unit = 1 viewport height) and `perspective-origin: 50% 45%` via `setViewOffset`. JS tweens reproduce the CSS easings: 520 ms step morph `cubic-bezier(0.45,0,0.25,1)`, 240 ms screen transitions `cubic-bezier(0.25,0.1,0.25,1)`, fadeUp `ease-out`. Drop shadows: blurred-rect texture planes reproducing `box-shadow 0 8px 40px rgba(0,0,0,.6)`. Reflections: mirrored clones per card, matrix mirrored + squashed about the card's **own bottom edge** (`water.cardReflect` 0.55), rendered into the RT before the water pass. LRU artwork cache (48), object-fit-cover UV crop, placeholder textures (radial channel gradient + glyph), raycast `hitTest`, automation `snapshot()`. |
| `NowPlaying.tsx` | The **slot model** (geometry source of truth, shared by DOM and 3D paths): `slotChain` (anchor `np.anchorX·aspect`, overlap 0.3, geometric scale decay past the token slots, floor `minScale` 0.09), `slotFor`/`slotForFrac` (pending candidate scale 0.72, k=−1 glide-out), `cardGeom` (waterline floor: card bottom = `waterlineY + (npCenterY + size/2 − waterlineY)·scale^floorExp`, `floorExp` 2.0; yaw: front card gentle mirrored tilt `tiltDeg·tiltFront`, receding stack ramps to −42° at slot 6; staged candidate keeps slot-1 angle). Marquee titles, channel dot grid. |
| `scene.ts` | Backdrop photo crop (vertical band 0.2→0.7 of the photo above the waterline), procedural backdrop fallback, Canvas-2D water fallback, DOM-mode card scrape layer, crossfade. |
| `Carousel.tsx` | Channel-selection grid screen (globe-curved tile carousel, `layout.carousel` tokens) — second screen, out of PoC scope. |
| `controls.ts`, `mouse.ts`, `touch.ts` | Caption strips + action vocabulary (`ActionId`), mouse drag/click (fractional `dragFrac`), touch gestures. |
| `App.tsx` | Screen state machine (boot/empty/carousel/nowplaying) + PSP key map: `←/→` (col/prev-next), `↑/↓`, `,`/`.` (L/R staging), `Enter` select, `Esc` back, `Space` play/confirm, `C` add, `O` menu, `F` favourite. Two-step selection: L/R stages a *pending* candidate at `pendingScale`, Space confirms. |
| `main.tsx` | `window.__moodwave` automation seam: `importFiles`, `cards3d()` (geometry JSON), `scene()`, `perf()`. |

## 3. Existing visual behaviors identified

Now-playing screen (the PoC target):

1. **Stack geometry**: current card big at left (`anchorX` 0.23·aspect, size
   0.62·H), receding stack to the right chained with 30% overlap; token slot
   scales 1.0/0.55/0.42/0.34/0.28/0.24 then geometric decay to floor 0.09;
   bottom edges converge onto the waterline (`floorExp` 2.0), top edges
   serrate.
2. **Perspective**: real 3D yaw per card (front +31.5°, ramping to −42° by
   slot 6) under a calibrated perspective camera; `tiltFix` scaleX
   compensation (fraction of 1/cos, max 1.35) keeps covers square-ish.
3. **Reflections**: per-card mirror about its own base, squashed 0.55×,
   composited into the animated water (wave displacement + blur shared with
   the backdrop mirror), premultiplied.
4. **Shadows**: soft blurred-rect drop shadow per card (0 8px 40px
   rgba(0,0,0,.6) at 720p reference), scaled with the card.
5. **Selection animation**: 520 ms eased morph of x/y/scale/tilt/opacity
   between slots on next/prev; outgoing card glides out at k=−1 fading to 0;
   pending candidate scales 1.0→0.72 staging; screen transitions scale+fade
   the whole group (dim 0.78/0.3).
6. **Water**: continuous-time directional wave trains (2 active), slope-based
   displacement, depth-growing frequency/blur/amplitude, specular glints,
   opacity 0.85→0.70.
7. **Depth ordering**: painter's order only (`renderOrder = 10−|k|`), no
   depth buffer anywhere.

## 4. Macroquad version and API findings

**Version: macroquad 0.4.16** (crates.io, published 2026-07-30; latest
stable), built on **miniquad 0.4.11**. Verified against the vendored sources
in `~/.cargo/registry`, not from memory. Local toolchain: rustc 1.100.0.

| Capability | Verdict | Evidence |
|---|---|---|
| Logical 480×272 window | **Confirmed** | `Conf { window_width, window_height, high_dpi }` (miniquad `conf.rs`); PoC builds and links. |
| Textured geometry | **Confirmed** | `Texture2D::from_image/from_rgba8/from_file`; `draw_mesh(&Mesh)`, `draw_plane(center, size, texture, color)`; `Vertex { position, uv, color }` (`models.rs`). |
| Perspective & depth | **Confirmed (camera)** | `Camera3D { position, target, up, fovy (rad), aspect }` + `set_camera` (`camera.rs`). `Camera2D` has no perspective. |
| Per-object model rotation (yaw) | **Gap — workaround needed** | 0.4.16 has **no `Model`/`draw_model`** (that was 0.3.x). `draw_plane` is axis-aligned; `push_model_matrix` exists in `QuadGl` but is not exposed at the macroquad API level. Phase 2 options: custom material with per-card uniform matrix, or rebuild card meshes on CPU each frame (~10 cards — trivial). |
| Reflections (render-target layer) | **Confirmed** | `render_target(w,h)`, `render_target_ex` (`RenderTargetParams`: depth, format, filter), `render_target_msaa`; `Camera2D/3D.render_target = Some(rt)` (`texture.rs`, `camera.rs`). |
| Water shader port | **Confirmed feasible** | `load_material(ShaderSource{vertex,fragment}, MaterialParams)`; GLSL ES 100; metadata block with `Model`/`Projection`/`_Time` + custom uniforms; `gl_use_material`. The reference FRAG is pure GLSL ES 100 — direct port. |
| Alpha blending (incl. premultiplied) | **Confirmed** | `MaterialParams.pipeline_params.color_blend = Some(BlendState::new(Equation::Add, …))` (miniquad `PipelineParams`); `(ONE, ONE_MINUS_SRC_ALPHA)` expressible. |
| Render targets | **Confirmed** | see Reflections row. |
| Animation/interpolation | **Confirmed (DIY)** | `get_frame_time()`, `get_time()`, `next_frame()`; no tween library — port the reference's cubic-bezier solver (~40 lines, already exists in `cards3d.ts`). |
| Keyboard input | **Confirmed** | `is_key_down/is_key_pressed(KeyCode)` incl. arrows, Enter, Escape, Space, letters (`input.rs`). |
| **Gamepad input** | **NOT available** | No gamepad API in macroquad 0.4.16 (`input.rs`: "gamepads soon") and none in miniquad 0.4.11 (grep: zero hits). Would need `gilrs` (native) / `web-sys` Gamepad API (wasm) — extra dependencies, deferred. |
| Native desktop | **Confirmed** | `cargo build` succeeds on Linux (this machine). |
| WebAssembly | **Confirmed (compile)** | `cargo check --target wasm32-unknown-unknown` succeeds; miniquad ships web glue (`js/`). Browser run not yet exercised. |
| Text | **Confirmed** | `load_ttf_font_from_bytes`, `draw_text_ex`, `measure_text`; default font is bitmap ProggyClean (ASCII only) — PSP-like typography needs a TTF (e.g. Source Sans 3). |
| Audio | Available, unused | `quad-snd` behind the `audio` feature; not needed for the visual PoC. |

## 5. Native and WebAssembly feasibility

- **Native**: proven — the Phase 1 skeleton compiles, links and **runs**
  against macroquad 0.4.16 with system OpenGL (miniquad uses glut-sys/GL on
  Linux; the binary ran for 4 s on this WSL2 machine with DISPLAY set, no
  panic, clean exit). No screenshot CLI is installed here, so no window
  capture was taken in Phase 1.
- **WASM**: `cargo check --target wasm32-unknown-unknown` passes. Running in
  a browser needs miniquad's JS glue (`js/gl.js`) + an HTML shell; no
  wasm-bindgen ceremony required. Not exercised in Phase 1 (risk R-4).
- Android/iOS: miniquad supports them, but out of scope for this PoC.

## 6. Proposed standalone project structure (created)

```
/home/bruno/projects/sensme-macroquad-poc/
├── Cargo.toml            # standalone; macroquad 0.4.16 only; NOT in the Moodwave workspace
├── Cargo.lock
├── README.md             # build/run instructions + boundary rules
├── src/main.rs           # Phase 1 skeleton: 480×272 window, bgBase clear, waterline marker
├── shaders/              # water shader porting notes + skeletons (Phase 2 starting point)
├── assets/               # bg_day.jpg (copy of the default backdrop) + cover plan
├── reference/tokens.json # read-only copy of contracts/design-tokens/tokens.json
└── docs/PHASE1_MACROQUAD_EXPLORATION.md   # this report
```

Coupling check: the PoC lives outside the production repo; the Moodwave
workspace (`members = ["crates/*"]`) is untouched; no production file,
manifest, or Three.js component was modified; no commits were made anywhere.

## 7. Reference screenshot strategy

Goal: comparable evidence without changing the production app.

- **Resolution**: capture the web app at viewport **960×544** (exactly 2×
  the 480×272 logical canvas; all layout is viewport-ratio based, DPR 1).
  The PoC renders at native 480×272 and is compared at 2× upscale.
- **Deterministic state**: reuse the existing Playwright harness pattern
  (`apps/web/scripts/*.mjs`): `pnpm preview` (port 4173), seed the library
  via `window.__moodwave.importFiles([{file: tone.mp3}])`, drive navigation
  with real key events, then `page.screenshot()`.
- **Numeric geometry comparison** (stronger than pixels):
  `window.__moodwave.cards3d()` returns per-card world position, rotationY,
  scale, opacity and projected screen rect. The PoC will expose an
  equivalent JSON (same field names) for a diff gate.
- **Reference states to capture** (both renderers):
  1. idle stack (channel = Relax, ≥6 covers, no selection);
  2. mid-morph at t = 260 ms after `→` (520 ms step, half-way);
  3. pending candidate staged (`,`/L staging, scale 0.72);
  4. dim phase (channel grid open, group scale 0.78 / opacity 0.3).
- **Texture parity**: same `bg_day.jpg` backdrop; extract fixed square cover
  JPEGs from the repo-root MP3s into `assets/` (Phase 2 task).
- **Water time**: the shader is continuous-time; pixel-exact water parity is
  not a gate — compare geometry/stack/reflection placement with
  `?noreflect=1`-style isolation only for diagnosis (the flag exists in the
  app already; the PoC mirrors it).

## 8. Prototype implementation plan (Phase 2 preview)

1. Port the slot model (`slotChain`/`slotFor`/`cardGeom`) from
   `NowPlaying.tsx` to Rust — pure math, ~100 lines, unit-testable against
   the token values.
2. Card rendering: one quad mesh per card; per-frame CPU vertex transform
   (position, yaw, tiltFix, scale) — ~10 cards, no perf concern; painter's
   order by draw order (macroquad has no depth-buffer requirement here).
3. Camera: `Camera3D` reproducing the CSS calibration (eye z = 12,
   fovy = 2·atan(0.5/12), aspect 480/272, projection-center offset +0.05H —
   verify against `snapshot()` rects).
4. Reflections: second pass rendering mirrored+squashed clones into a
   `render_target`, fed to the ported water shader as `uCards`.
5. Water: port `scene3d.ts` FRAG verbatim as a macroquad material.
6. Shadows: blurred-rect texture (pre-baked PNG in `assets/`) under each
   card, matching the reference transform rules.
7. Animation: port the bezier solver + 520 ms step tween; keyboard `←/→`
   navigation with the two-step pending semantics.
8. Automation: expose a `cards3d()`-compatible JSON dump for the diff gate.

## 9. Risks and unknowns

- **R-1 (medium)**: no per-object model-matrix API in 0.4.16 → CPU mesh
  rebuild or custom-material uniforms. Both viable; pick in Phase 2,
  benchmark later.
- **R-2 (low)**: macroquad's shader metadata/uniform packing differs from
  raw WebGL; the water FRAG port needs a metadata-block rewrite (math
  unchanged). Skeletons in `shaders/` document the deltas.
- **R-3 (medium)**: gamepad input is absent from macroquad/miniquad. If the
  PSP-faithful controller mapping is required, add `gilrs` (native) +
  `web-sys` (wasm) — extra dependencies to justify per AGENTS.md §2.
- **R-4 (low)**: WASM browser run untested (compile-only evidence); miniquad
  web glue is mature, risk is integration plumbing.
- **R-5 (low)**: text fidelity — ProggyClean default is ASCII bitmap; a TTF
  (Source Sans 3, already the token family) via `load_ttf_font_from_bytes`
  is needed for PSP-like type. Hinting/rasterization will differ from the
  browser; acceptable for a rendering-tech evaluation.
- **R-6 (low)**: pixel-exact water parity is unattainable (continuous time);
  gates must be geometry/structure based, not pixel-diff on the water.
- **R-7 (open)**: sRGB handling — the reference app deliberately bypasses
  color management for the reflection path; macroquad/miniquad texture
  format handling must be checked in Phase 2 to avoid a dark-reflection bug.

## 10. Exact scope proposed for Phase 2

Implement in the PoC (nothing in production):

1. Slot-model port + unit tests against `reference/tokens.json`.
2. Now-playing album stack: ≥6 textured cards (fixed test covers), correct
   perspective/yaw/tiltFix, painter's order, waterline floor.
3. Backdrop (static `bg_day.jpg` above the waterline) + ported water shader
   with the card-reflection render-target layer.
4. Per-card drop shadows.
5. `→`/`←` keyboard navigation with the 520 ms eased step morph and the
   pending-candidate staging state (Space confirms, Esc cancels).
6. `cards3d()`-compatible JSON dump + screenshot script (480×272) for the
   comparison gate against the reference app at 960×544.

Explicitly **out** of Phase 2: channel grid screen, audio playback, library
import, gamepad, WASM browser run, mobile/touch, options menu, marquee text.
