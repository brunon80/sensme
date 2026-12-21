# Phase 6 — Macroquad Channel Selection Screen and Action Buttons: Report

Status legend: **PASS** / **FAIL** / **NOT TESTED** / **BLOCKED**.
Every claim below is backed by a command run this phase (recorded inline)
or by a file in this repository (`shots/`, `shots_win/` on the Windows
copy, `logs/` on the Windows copy).

Terminology used throughout (per the phase brief):

- **PSP behavior** — the original Sony PSP SensMe Channels behavior, as
  documented in the production repo (`docs/UI_SPEC.md`,
  `docs/UI_REFERENCES/interaction-model.md`).
- **Three.js behavior** — what the production Moodwave web app does
  (`apps/web/src/…`), our clean-room reference implementation.
- **PoC decision** — a choice made in this PoC where the references are
  silent or where a desktop port needs a mapping; always flagged.

## 1. Executive summary

**Verdict: PASS — Macroquad faithfully reproduces the Channel Selection
screen, and the window is now properly resizable with a letterboxed
480×272 logical screen.**

- The channel screen (two-row globe grid, channel name + floor
  reflection, caption action chips, dimmed water backdrop + scrim,
  per-channel backdrop crossfade) renders on WSL (llvmpipe) and on the
  native Windows RTX 5070 with 1:1 pixel agreement (mean diff ≤ 0.21,
  max ≤ 12/255 across all nine `ch_*` states) and byte-identical
  geometry snapshots.
- The six frozen Now-Playing baselines are unchanged: all six snapshot
  JSONs byte-identical; PNG residual mean 0.53–0.63, max 3, confined to
  the water band — proven to be the known llvmpipe float-drift, not the
  new letterbox pipeline (§9).
- Resizable window + letterbox: verified by captures at 960×544,
  640×480, 1280×720, 480×272 (correct bars, no distortion) and by a
  live-resize input probe on Windows: **21/21 PASS**, including tile
  click hit-testing after resize and bar clicks correctly ignored (§12).
- Two real cross-platform rendering bugs were found and fixed; one of
  them (custom-material leak) was invisible on llvmpipe and only
  reproducible on real NVIDIA hardware — the strongest argument yet for
  the Windows validation leg (§10).
- 66 unit tests pass on WSL and on Windows; 3-cycle start/render/stop
  stability clean; bench loop is no longer vsync-pinned this phase
  (§13).
- Metal runtime: still **NOT TESTED** (no macOS host). WASM:
  compile-only check **PASS**.

## 2. Scope and boundaries

- PoC: `/home/bruno/projects/sensme-macroquad-poc` (source of truth;
  not a git repo — all work is working-tree state, as in Phases 3–5).
- Windows copy: `C:\Users\bruno\projects\sensme-macroquad-poc-win`,
  rsync-synced from the PoC (excludes `target`, `.git`, `shots`;
  `shots_win/` kept). No divergent development on Windows.
- Production repo `/home/bruno/projects/sensme`: **read-only**. Verified
  at end of phase: HEAD `2531aea`, working tree clean except the four
  pre-existing untracked `docs/integration/` files. No commits or pushes
  anywhere.
- Out of scope (per brief, untouched): gamepad, touch, audio playback,
  analysis, network.

## 3. Environment and toolchain

| | WSL2 (Linux) | Windows 11 native |
|---|---|---|
| rustc | 1.100.0 | 1.100.1 |
| target | `x86_64-unknown-linux-gnu` | `x86_64-pc-windows-msvc` (VS BuildTools 18, vcvars64) |
| macroquad / miniquad | 0.4.16 / 0.4.11 | same |
| GL in-process | llvmpipe (software) | NVIDIA RTX 5070, driver 621.47, GL 3.1.0, GLSL 1.40 (`--glinfo`, §6) |
| new dependency | `image` 0.24 (default features off, `jpeg` only) for channel backdrop JPEGs — justified in `Cargo.toml` comment | same |

The WSL2 llvmpipe limitation from Phase 4/5 stands and was **not**
repaired (per brief): `bash tools/gpu_probe.sh` still shows no DRI/EGL.

## 4. Letterbox / responsive architecture

Design (PoC decision, documented): the logical screen is **always
480×272** (PSP resolution), independent of window size.

- The whole scene (water, scrim, tiles, glow, name, chips) renders into
  a fixed 480×272 `scene_rt` RenderTarget. `begin_scene` retargets
  `ndc_cam`, `card_cam`, `grid_cam` to it; the reflection camera
  `refl_cam` stays on its own RT with its own `uFlipY`.
- A dedicated `blit_mat` (GLSL + MSL, `uFlipY` uniform: 0.0 GL / 1.0
  Metal) blits `scene_rt` scaled and centered into the window per
  `viewport::fit` (uniform scale = min(w/480, h/272); letterbox/pillarbox
  bars stay the cleared background). No distortion, no cropping.
- Pointer input: `viewport::window_to_logical(fit, mx, my)` converts
  window px → logical px before any hit-test; `in_viewport` gates
  clicks so bar clicks do nothing.
- The app logs every fit change to stderr (`viewport fit x= y= w= h=`)
  as an automation seam for the Windows probe.

Verification: captures at 960×544 (exact 2×, zero bars), 640×480
(letterbox 58–59 px bars), 1280×720 (5 px pillarbox — 480/272 ≈ 1.765 ≠
16/9, correct), 480×272 (1:1, content diff vs `ch_idle` = 0.0).
**PASS.**

Small-window behavior (documented PoC decision): the scene keeps its
480×272 aspect and shrinks uniformly; at very small windows the caption
text becomes unreadable but layout and hit-testing stay correct. A
transient 1×1 client size observed by miniquad mid-resize is guarded
(`renderer.resize` ignores 0 sizes; fit recomputes next frame).

## 5. Channel screen implementation

State/geometry live in `src/channels.rs` (pure, unit-tested), rendering
in `src/render.rs`, tokens in `src/tokens.rs::carousel` (mirroring
`contracts/design-tokens/tokens.json` `layout.carousel`).

- Grid: two rows, columns on a globe — `STEP_DEG 25`, inward yaw
  `ANGLE_DEG 10`/column, `DEPTH 0.12` bow, row curve `0.045`, card
  0.18×0.26 of canvas, gaps 0.035/0.04, selected scale 1.12, corner
  radius 0.012, perspective `PERSP_VH 1.4` (three.js `Carousel.tsx`
  geometry port; unit test `globe_geometry_matches_carousel_tsx_at_rest`).
- Navigation semantics (Three.js behavior, `App.tsx`): ←/→ step a
  column keeping the row (falling back to the other row when the target
  column lacks it), ↑/↓ toggle the row within the column, wheel = one
  column step per notch, click on unselected tile = select, click on
  selected tile = enter, Enter = enter selected (only when populated),
  Esc = back to Now-Playing. All ported and tested.
- Selection is **per cell** (column AND row) — fixed this phase after
  visual review (previously the whole selected column glowed; production
  `Carousel.tsx` keys `tile-sel` on the single selected cell).
- Transitions: enter/exit 240 ms (`motion::ENTER_NP_MS`), tile fade-in
  and name crossfade per Three.js; boot state uses negative tween
  origins so the screen is fully settled at sim_t=0 (PoC decision for
  deterministic shots).
- Empty-channel path implemented (dimmed tile, Enter ignored) and
  unit-tested via `set_counts`, though the PoC populates all channels
  (PoC decision).

## 6. GPU and backend evidence (Windows)

`--glinfo` (renders ≥1 frame first, then prints live context strings
from the rendering process):

```
gl.vendor  = NVIDIA Corporation
gl.renderer = NVIDIA GeForce RTX 5070/PCIe/SSE2
gl.version  = 3.1.0 NVIDIA 621.47
gl.glsl     = 1.40 NVIDIA via Cg compiler
```

Same evidence standard as Phase 5. **PASS.** Metal: **NOT TESTED**
(§15).

## 7. Backdrop compositing

Channel screen composites over the unchanged water backdrop:

- Now-Playing scene drawn dimmed (scale 0.78, opacity 0.3, card+shadow
  pass only) + scrim at 0.35 — tokens from `tokens.json`.
- Per-channel backdrop photos: Daytime keeps `assets/bg_day.png` (the
  baseline source); other channels load `assets/bg/*.jpg` via a small
  `load_jpeg` helper (`image` 0.24, `jpeg` feature only).
- Backdrop switch crossfades over 320 ms by CPU-blending baked RGBA byte
  buffers (PoC decision: avoids two full-size textures on the GPU and
  keeps the water pass untouched).

## 8. Action buttons (caption chips)

The PSP's on-screen action affordances in the Three.js reference are the
bottom caption chips `[Esc] Back` and `[Enter] Select`
(`.cap.cap-btn` in `styles.css`). PoC mapping:

- Real behavior: Back chip = Esc action (→ Now-Playing), Select chip =
  Enter action (enter selected channel). No invented actions.
- States: normal / pressed (`.cap-btn:active` → key-cap bg 0.34) /
  hover (0.28) — hover included because the desktop mouse mapping needs
  it; the PSP itself has no hover (documented desktop mapping, not a
  redesign). Key-cap base 0.14.
- Hit area = the whole chip group rect (production `.cap-btn` padding
  is larger than the visual key cap; documented). `chip_layout_from` is
  pure and unit-tested (`chip_layout_is_ordered_and_on_canvas`).
- There are no separate bottom-right buttons and no per-tile utility
  glyphs in the reference; none were invented.

## 9. Now-Playing baseline regression

After every Phase 6 change (letterbox pipeline, material fixes,
selection fix), the six frozen NP states were re-captured:

- Snapshot JSONs: **all six byte-identical** to `shots/poc_*.json`.
- PNGs vs frozen baselines: mean 0.53–0.63, max 3 (of 255), residual
  confined to the water band.

Residual attribution (evidence chain, carried from mid-phase work):
the water fragment shader is a verbatim port of production
`apps/web/src/ui/scene3d.ts` FRAG; water tokens match
`reference/tokens.json`; a direct-to-window (no render-target) control
path shows the same residual; RT-vs-direct diff after the precision fix
is mean 0.0. Conclusion: llvmpipe float-precision drift on this box,
**not** the letterbox pipeline. Frozen baselines were **not**
regenerated. **PASS.**

## 10. Cross-platform render comparison + bugs found

1:1 captures (480×272), WSL llvmpipe vs Windows RTX 5070, final
binaries, all nine `ch_*` states: mean ≤ 0.21, max ≤ 12. Snapshot JSONs
byte-identical for all 13 states (6 NP + 7 channel). **PASS.**

Letterbox-size captures (960×544 / 640×480 / 1280×720): mean ≈ 0.3;
at non-integer scales ~0.1–0.3% of pixels differ > 60 at text/tile
edges — bilinear sampling phase differences between llvmpipe and the
NVIDIA sampler (documented, not a logic difference).

Bugs found and fixed this phase:

1. **Glow SDF quad-size bug**: the glow shader scaled its SDF by the
   card size while uv spanned the larger glow quad, so the selected-tile
   glow filled the whole quad as a washed white panel. Fixed with a
   `uQuadSize` uniform (GLSL + MSL) and a cubic falloff approximating
   CSS box-shadow (PoC decision, documented in shader comment).
   Production authority: `.tile img` shadow `0 0 8px 1px rgba(255,255,255,.35)`;
   `.tile-sel img` `0 0 10px 2px rgba(255,255,255,.85)` +
   `0 0 34px 8px var(--tileGlow)` (tileGlow is the global white token
   `rgba(255,255,255,0.55)`); borders 2px rgba(255,255,255,.7) /
   `--tileBorder`.
2. **Custom-material leak into text passes** (the big cross-platform
   finding): after the tile/glow passes, macroquad kept the last custom
   material active for `draw_text_ex`/reflection quads. llvmpipe
   rendered them anyway; the NVIDIA driver applied the glow SDF mask and
   **clipped all text/reflections** on Windows. Fixed with
   `gl_use_default_material()` before text/chip passes. Symptom was
   zero on Linux, total on Windows — only the hardware leg caught it.
3. `uReflect`/`uFlipY` set with f64 literals → miniquad
   "uniform sized 4 bytes value of 8 bytes" spam on Windows; fixed to
   f32 literals.
4. Boot-settled state (negative tween origins) so `ch_idle` is fully
   settled at sim_t=0.

## 11. Shader validation

- GLSL/MSL separation preserved for every material (water, card,
  reflection, scrim, glow, blit); MSL kept in lockstep with each GLSL
  change (uQuadSize, cubic falloff, highp).
- `BLIT_FRAG_GLSL` / `UV_VERT_GLSL` require `precision highp float`:
  `mediump` uv caused ~0.25-texel sampling error (max diff 15 at card
  edges) — fixed and re-verified (RT-vs-direct diff mean 0.0).
- `AppleGfxApi::Metal` selection preserved in Conf; MSL compiles are
  only exercised at runtime on macOS → **NOT TESTED**.

## 12. Input and interaction results (Windows native probe)

`tools/input_probe_win.ps1` extended this phase with channel-screen and
resize sections; run against the final Windows binary:
**21/21 PASS** (`logs/probe_stderr.log` kept):

- boot on channels, boot selection populated; Right/Left column steps;
  Down/Up row toggles (column kept);
- live resize → fit logged, uniform-scale invariant holds, snapshot ok;
- **tile click after resize selects the right tile** (click coords
  computed from snapshot logical rects × fit scale);
- click inside the letterbox bar ignored;
- keyboard still works after resize;
- Enter → Now-Playing; NP two-step pending regression (Right/Enter/
  Left/Esc); NP side-card click re-stages by card id;
- minimize/restore then input works; 10 rapid Rights settle; process
  alive throughout.

Probe methodology finding (documented): miniquad's button events read
`payload.mouse_x/y`, updated **only by WM_MOUSEMOVE**
(`miniquad-0.4.11/src/native/windows.rs`) — PostMessageW clicks must
post a WM_MOUSEMOVE first, otherwise the click lands at the stale
cursor position. Also: Win11 `SetWindowPos(642×507)` yields a
**626×468 client** (invisible borders + caption), so the probe asserts
the uniform-scale invariant instead of absolute bar geometry.
SendInput remains unusable from WSL-launched processes (Phase 5
finding, unchanged).

## 13. Performance measurements

Conditions: native release build, RTX 5070 / 621.47, default window,
240-frame `--bench` loop (boot state = channel screen, so this measures
the new screen).

| Run | Renderer | avg | median | p95 | p99 |
|---|---|---|---|---|---|
| Win #1 | RTX 5070 | 0.50 | 0.31 | 0.50 | 1.50 |
| Win #2 | RTX 5070 | 0.50 | 0.30 | 0.42 | 1.30 |
| Win #3 | RTX 5070 | 0.49 | 0.31 | 0.44 | 1.69 |
| WSL | llvmpipe | 3.49 | 3.36 | 3.56 | 3.91 |

Change vs Phase 5: the loop is **no longer pinned at 13.33 ms**
(vsync-locked there). The most plausible cause is the now-resizable
window changing the presentation path (DWM independent flip); this was
not isolated further. These are loop wall-times, not raw GPU frame
cost, but they are no longer refresh-paced, so the channel screen's
cost on the 5070 is comfortably sub-millisecond at 480×272. Raw GPU
frame time: still **BLOCKED** as a clean metric (no vsync control in
miniquad; no timing API used).

## 14. Stability and test results

- Unit tests: **66 passed** on WSL (`cargo test`) and on Windows
  (`test_win.bat`, 66/66). New this phase: channels state/geometry
  suite (globe geometry vs Carousel.tsx, grid composition vs
  channels.ts, navigation/clamping/fallback, name crossfade, painter
  order, empty channels, 300-op rapid-input stress), chip layout test,
  channels snapshot JSON-shape test.
- Existing 300-op scene stress and all Phase 2–5 tests remain green.
- `cargo fmt` clean; `cargo clippy` **0 warnings** (the two pre-existing
  warnings from earlier phases are gone).
- `cargo check --target wasm32-unknown-unknown --release`: **PASS**
  (compile-only).
- Windows stability (`tools/stress_win.ps1`): 3 start/render/stop
  cycles, RSS steady at 120 MB, window created every cycle, 0 leftover
  processes. **PASS.**

## 15. Platform-specific changes and Windows workflow

- `build_win.bat` / `run_win.bat` / `test_win.bat` restored (an rsync
  `--delete` had removed them mid-phase; recreated from the Phase 5
  spec and re-synced).
- rsync flow unchanged: PoC → Windows copy (exclude `target .git shots`),
  captures into `shots_win/`.
- No platform-conditional rendering logic was added beyond the existing
  `metal_active()` `uFlipY` switch and the `load_jpeg` helper (pure
  Rust, portable).

## 16. Known limitations and documented deviations

- Metal runtime: **NOT TESTED** (no macOS host). MSL sources are kept
  in lockstep by inspection only.
- WSL2 hardware GL: still BLOCKED (environment, per brief — not
  repaired).
- llvmpipe water residual (§9) is an environment artifact; frozen
  baselines untouched.
- Bilinear phase noise at non-integer letterbox scales across GPUs
  (§10).
- `ch_enter` and `ch_exit` shots render identically (both "Exiting at
  50%") — accepted; documents both entry paths.
- PoC decisions where references are silent: cubic box-shadow falloff;
  chip hit area = group rect; all channels populated; `POC_HOUR=12`
  pins the Daytime channel and water t=12 for determinism; hover state
  on chips (desktop mapping only).
- PSP vs Three.js: the PoC follows the **Three.js** reference for
  behavior (it is the project's source of truth); PSP-documented
  behavior matches it for this screen (channel grid, arrow navigation,
  Enter/Esc semantics per `interaction-model.md`).

## 17. Final recommendation

Macroquad reproduces a second, structurally different SensMe screen
(channel grid + furniture + compositing + transitions) faithfully, and
the resizable-window/letterbox architecture is validated end-to-end on
native Windows hardware including post-resize hit-testing. The
rendering architecture from Phases 2–5 scales to new screens without
restructuring.

Recommendation: **A — proceed.** The PoC is ready for a Phase 7
candidate scope (e.g., View Settings / library screens, or input-device
expansion), but Phase 7 was **not started** per this phase's boundary.
Metal runtime validation remains the largest open gap.

## 18. Post-review fixes (user-reported, same phase)

Interactive play on Windows surfaced two bugs; both fixed and
re-validated (probe now 22/22, all six NP baselines still
byte-identical, 66 tests green, fmt/clippy clean):

1. **Blurry at large window sizes.** The scene RT was fixed at
   480×272 and upscaled by the blit, so a maximized window showed a
   5× bilinear blow-up. Fix: `Renderer::resize` now recreates the
   scene RT (and the reflection RT) at the letterbox viewport's pixel
   size, capped at `MAX_RT_SCALE = 8`× the logical screen; the font
   raster scales with the RT (`FONT_RASTER × rt_scale`, scaled back
   down by `font_scale`, so logical metrics are unchanged). The
   logical 480×272 coordinate system, layout, hit-testing and the
   frozen 480×272 baselines are untouched (rt_scale = 1 at the
   default window). Side effect: the cross-platform letterbox
   captures (§10) now agree even better — 0% of pixels differ by >60
   at 960×544 / 640×480 / 1280×720 (was 0.1–0.3%), since the blit is
   effectively 1:1.
2. **Now-Playing animations missing in interactive mode.** The
   Phase 6 main-loop rewrite dropped the per-frame `scene.update()`
   call (only the bench/shot paths had it), so staging/confirm tweens
   never advanced — state changed instantly. Fix: the interactive
   loop calls `app.scene.update(sim_t)` every frame. The probe gained
   a direct regression check: the k=0 card's scale sampled ~200 ms
   into a confirm transition must differ from its settled value
   (`confirm transition animates` — PASS). Note: the snapshot's
   `transitionProgress` field is max-over-cards and pins at 1.0
   whenever any card's tween is unchanged (stale `t0`), so it is not
   a valid in-flight indicator; the probe checks card scale instead.
3. **Background blurred at large windows (follow-up to fix 1).** The
   supersampled scene RT fixed geometry and text, but the water
   shader samples the backdrop photo texture, which was baked once at
   480×272 — a 4–8× bilinear stretch read as heavy blur (deformation
   was fixed by `uRtScale`, sharpness was not). Fix: backdrop crops
   and tile textures are re-baked at a resolution bucket following the
   window's fit scale (`MAX_BAKE_SCALE` = 4× the logical screen,
   ~133 MB RGBA for all 16 photos at the cap). Startup bakes stay at
   1× so the frozen 480×272 baselines sample exactly the same bytes
   (all six re-verified byte-identical JSON, residual unchanged);
   the re-bake is debounced 300 ms after the last resize event (it
   decodes 16 JPEGs) and applied synchronously in `--size` shot mode.
   Verified: 1904×1043 capture is sharp (photo, water and tiles at
   native resolution); letterbox cross-platform diffs unchanged
   (960×544 mean 0.154, 640×480 mean 0.304 / 0.34% px>60, 1280×720
   mean 0.239 — same bilinear-phase noise as before); probe 22/22.
   Beyond fit scale 4 (e.g. 4K windows) the backdrop is mildly soft
   while everything else stays sharp — documented cap, raise
   `MAX_BAKE_SCALE` if needed.
4. **Water/card reflections too blurred at large windows (follow-up
   to fix 1).** The water shader's px-space parameters (wave vectors,
   displacement amps, the 3–5 px 5-tap blur) were passed in *logical*
   px (uW/uH = 480×272) while the shader ran on the supersampled RT —
   so at 4× the reflection blur was 12–20 device px, 4× stronger
   relative to screen than the production web app. Production
   (`scene3d.ts` lines 346/376–378) sets `uW/uH` to the **canvas pixel
   size** and runs the shader in device-px space: waves, displacement
   and blur are constant in screen px at any window size. Fix: the
   PoC now passes the scene-RT pixel dimensions as `uW/uH/uWaterY`
   (reverting the interim `uRtScale` uniform in GLSL + MSL — the
   shader is again a verbatim port of production FRAG). At rt_scale 1
   the math is identical, so all six frozen baselines re-verified
   byte-identical JSON with unchanged residual (mean 0.53–0.63,
   max 3); at large windows the reflection logo reads crisply (visual
   check at 1904×1043). Letterbox cross-platform diffs unchanged
   (960×544 mean 0.154, 640×480 mean 0.287, 1280×720 mean 0.239);
   probe 22/22. Note: the NP card art itself is bounded by the PoC
   cover sources (embedded MP3 artwork, 294/488 px) — production uses
   real album art from the user library; the reflection now matches
   the card's own resolution plus the intended water distortion.
