# Phase 7 — Channel Selection Fidelity Completion Report

Date: 2026-12-09. Scope: corrective completion of the Channel Selection
screen in the standalone Macroquad PoC (options menu / settings sidebar,
missing interface text, text-rendering quality). No redesign, no new
screens, no Phase 8 work.

## 1. Executive summary

**Verdict: PASS** (with documented limitations, §18).

- The **options menu (settings sidebar)** is implemented end-to-end:
  six pages (root / view / sound / database / help / about), item
  labels, notes and toggle semantics transcribed verbatim from the
  production `Options.tsx`; open/close/navigation/toggle/click behavior
  validated on native Windows (17 new probe checks, 38/38 total).
- The **clock furniture** ("12:00", top-right) is restored on both
  screens, with the production z-order (menu 50 < clock 60) and the
  production rule that the menu owns the screen (caption chips hidden
  while the menu is open, clock stays visible).
- The **text blur root cause** was identified and fixed: glyphs were
  rasterized at a fixed 96 px (× rt_scale) but drawn at the much
  smaller on-target size, and macroquad's glyph atlas has no mipmaps —
  bilinear undersampling of ~6× produced the blur. Raster size now
  tracks the on-RT pixel size (1:1 sampling). Sharp at 480×272,
  960×544 and 1904×1043 on both platforms.
- **No regressions**: the frozen Now-Playing baselines (`shots/poc_*.json`)
  are byte-identical; the geometry gate shows the same documented
  mid-transition deltas as Phases 5/6; the Phase 6 channel-screen text
  ink boxes are unchanged.
- 78 automated tests green on WSL and native Windows (was 66);
  `cargo fmt --check` clean; clippy shows only the 3 pre-existing
  warnings.
- One macroquad 0.4.16 rendering quirk was found and worked around
  (§10): a second `set_camera` after a custom-material draw in the
  same frame silently drops the later content.

## 2. Initial Phase 6 gaps

From the Phase 6 report and the Phase 7 audit of the PoC state:

1. **No settings sidebar** — production opens an Options menu (△/O);
   the PoC had nothing.
2. **Missing interface text** — the clock furniture (styles.css
   `.clock`) was never drawn; the menu's labels/notes/help/about text
   did not exist.
3. **Blurry text** — all drawn text (channel name, caption chips) was
   visibly soft, worst at large window sizes.
4. Action-button coverage was limited to the two caption chips
   (Esc/Enter) — correct per evidence, but the audit had to confirm
   nothing else is evidenced on this screen (§4).

## 3. Evidence sources inspected

- Production (read-only): `apps/web/src/ui/Options.tsx` (menu item
  tables, notes, toggle labels, help/about text), `apps/web/src/App.tsx`
  (menu open/close semantics, settings state + defaults, All-Day
  channel-set rebuild), `apps/web/src/styles.css` (`.menu-*`, `.clock`,
  `.captions` visual specs), `contracts/design-tokens/tokens.json`
  (menu/clock colors, type scale, motion).
- Frozen PSP reconstruction (read-only) + PSP reference photos
  `IMG_7501…IMG_7521` (converted to PNG for inspection): the channel
  grid, caption buttons and clock are PSP-confirmed; **no PSP photo of
  the options menu itself is available** — menu visuals therefore follow
  the Three.js implementation (Three.js-confirmed), and the PSP △-button
  entry point is PSP-confirmed via the help text.
- `docs/UI_SPEC.md` (menu/clock spec sections), `docs/PHASE6_…REPORT.md`.
- macroquad 0.4.16 sources (`text.rs`, `texture/atlas.rs`) for the
  typography root cause.

Classification tags used below: **[PSP]** PSP-confirmed,
**[3JS]** Three.js-confirmed, **[PoC]** PoC implementation decision,
**[UV]** unverified.

## 4. Button inventory and coverage matrix

Evidenced interactive buttons on the Channel Selection screen:

| Button / control | Evidence | Status |
|---|---|---|
| Caption chip "Esc Back" (bottom-left) | [PSP]+[3JS] `.captions` | implemented (Phase 6), unchanged, sharp text now |
| Caption chip "Enter Select" | [PSP]+[3JS] | implemented (Phase 6), unchanged |
| Menu open (△ / O key) | [PSP] help text, [3JS] App.tsx | implemented (Phase 7) |
| Menu rows — root: View Settings, Sound Settings, Music Scan, Metadata Lookup, Favourites Setting, Block List Settings, Database Settings, Help, About Moodwave channels (9) | [3JS] Options.tsx | implemented; library actions are faithful no-ops (§6) |
| Menu rows — view: Time and Battery, Button Caption, All Day Channels, Back (4) | [3JS] | implemented, live toggles |
| Menu rows — sound: Dynamic Normalizer, Back (2) | [3JS] | implemented |
| Menu rows — database: Clear and Rebuild, Delete All Music, Back (3) | [3JS] | implemented, no-ops |
| Menu rows — help/about: Back (1 each) | [3JS] | implemented |
| PSP ✕/Esc close, scrim click close | [3JS] App.tsx | implemented |

Coverage: **100% of evidenced buttons**. No additional buttons appear
in any PSP reference photo of this screen; none were invented.

## 5. Settings sidebar — reference analysis

- Entry: △/O opens from either screen (production `App.tsx`); the PSP
  help text names △ as the options button [PSP].
- Overlay, not a shift: a full-screen scrim `rgba(8,10,14,.72)`
  (`color.menuScrim`) fades in; the panel `rgba(10,12,18,.66)`
  (`color.menuPanel`) slides in from the right (translateX 30%→0) with
  a 220 ms CSS `ease-out` (`motion.menuOpenMs`). Panel left edge at
  45% of the viewport width. [3JS]
- The menu **owns the screen**: caption chips are hidden while it is
  open; the clock (z 60) stays above the menu (z 50). [3JS]
- Close: Esc/✕ from any page, scrim click, or Back row. No close
  animation (the DOM unmounts). [3JS]
- Navigation: the web shell is mouse-only; the PSP navigates with the
  D-pad. Keyboard model (Up/Down/Enter/Left) is a **[PoC]** decision
  implementing the PSP interaction philosophy.
- Exact PSP menu visuals: **[UV]** — no PSP menu screenshot exists in
  the references; the Three.js rendering is the fidelity target.

## 6. Sidebar implementation and behavior

- `src/options.rs` (new, pure logic): `Page`, `Settings`, `Item`,
  `Action`, `SettingKey`, per-page `items()` tables (labels/notes
  verbatim), `HELP_TEXT`/`ABOUT_TEXT` verbatim, `OptionsState`
  (open/close/progress/move_sel/activate/back/click), `wrap_lines`.
- `src/main.rs`: O opens (no toggle), Esc/X close from any page,
  Up/Down move, Enter activates, Left = back-to-root on subpages /
  close on root, row click activates, scrim click closes.
  `apply_action`: the four real settings flip live; **All Day Channels**
  additionally rebuilds the channel set (`ChannelState::new(all_day,
  POC_HOUR)`) preserving the selection — production semantics. Library
  actions (Music Scan, Metadata Lookup, Favourites/Block clearing,
  Database rebuild/wipe) are **faithful no-ops**: the PoC has no
  library or persistence; the interface and interaction are preserved,
  no external operation is claimed.
- Settings are in-memory **[PoC]** (production persists to
  localStorage). Defaults match production: clock/captions/normalizer
  ON, all-day OFF.
- Automation seam: `M` prints `menu open=… page=… sel=… clock=…
  captions=… allday=… normalizer=… panel=… rows=[…]` to stderr
  (panel + per-row hit rects in logical px) — consumed by the Windows
  probe.

## 7. Text inventory and coverage matrix

| Text | Source | Position | Style | Status |
|---|---|---|---|---|
| Clock "12:00" | [PSP] photo, [3JS] `.clock` | top-right, margins 5vw/5dvh | `type.clock` 5.9dvh Semibold, `textPrimary`, 1px black shadow | implemented (Phase 7); hour pinned to `POC_HOUR=12` **[PoC]** for determinism |
| Channel name ("Daytime") | [PSP], [3JS] | centered under grid | Phase 6 | unchanged |
| "Esc Back" / "Enter Select" chips | [PSP], [3JS] | bottom-left | Phase 6 | unchanged; hidden while menu open [3JS] |
| Menu row labels + notes | [3JS] Options.tsx | panel rows, pitch 8.8dvh | body 2.4dvh (Regular `textSecondary` .72 / Semibold `textPrimary` selected), note 1.85dvh .45 | implemented |
| Help / About paragraphs | [3JS] verbatim | panel text block | wrap at 80% panel width, line-height 1.6 | implemented; PSP glyph names (◯ ✕ △) rendered as key-cap words **[PoC]** (font has no PSP glyphs) |
| About engine-meta line | [3JS] | — | — | omitted: production omits it when `meta` is null, and the PoC has no backend **[3JS-conditional]** |

Coverage: **100% of evidenced text**. No text was translated,
paraphrased or invented.

## 8. Typography investigation and root cause

Pipeline audit (macroquad 0.4.16 `text.rs`/`atlas.rs` + PoC
`render.rs`):

- The PoC rasterized every glyph at a fixed `FONT_RASTER = 96` px
  (× rt_scale, up to 768) but drew it at `size × rt_scale` RT px —
  e.g. a 16 px clock glyph drawn from a 96→768 px atlas cell.
- The glyph atlas has **no mipmaps** and is sampled bilinearly, so
  drawing a 96 px raster at 16 px is a ~6× undersample → blur.
  (Secondary: large rasters churn the 2048 px atlas, flushing it
  mid-frame.)
- Not a DPI/framebuffer issue: `high_dpi: false`, the scene RT is
  window-sized, and the blur scaled with draw size, not window size.

**Fix**: raster each glyph at its on-RT pixel size —
`raster_px(size, rt_scale) = clamp(round(size·rt_scale), 32, 1024)` —
giving 1:1 atlas-to-target sampling at every window size.

## 9. Typography implementation and comparisons

- `render.rs`: `raster_px` replaces `FONT_RASTER` (MIN 32 / MAX 1024);
  all text draws (name, chips, menu, clock) go through the same
  `draw_text` path with the corrected policy.
- Tests: `text_raster_tracks_the_rt_pixel_size` (policy math),
  `menu_easing_matches_css_ease_out` (bezier solver vs CSS ease-out).
- Visual comparison at 1904×1043 (`p7_ch_idle_1904x1043.png` vs the
  Phase 6 `ch_idle_1904x1043.png`): name, chips and clock glyphs are
  crisp — edges defined, no halo; at 480×272 and 960×544 text is
  sharp and unclipped. WSL (llvmpipe) and native Windows (RTX 5070)
  results match; no platform-specific rasterization difference was
  observed at the inspected sizes.
- Clock baseline calibration: macroquad's `draw_text` y is the glyph
  baseline at this raster size; the draw origin is margin + size so
  the CSS box top (5dvh) lands correctly (verified by ink-bbox scan:
  glyph ink spans x 420–454, y 3–13 at 480×272).

## 10. Full-screen visual fidelity results

Shots (all `shots/p7_*.png`; Phase 6 `ch_*`/`poc_*` baselines kept):
`p7_ch_idle`, `p7_ch_idle_960x544`, `p7_ch_idle_1904x1043`,
`p7_ch_menu` (root), `p7_ch_menu_view`, `p7_ch_menu_help`,
`p7_ch_menu_about`, `p7_np_menu`.

- Menu composition matches the production spec: right panel (left edge
  0.45·W), scrim dimming the grid behind, selected row Semibold white,
  unselected Regular ~72%, notes small and dim, clock above the scrim.
- Draw order: grid → scrim → furniture (menu z50 → clock z60) → blit.
- **macroquad 0.4.16 finding**: a second `set_camera` after a custom
  material draw in the same frame starts a new scene-RT pass whose
  content never lands on the target — the clock vanished whenever the
  menu was open. Fixed by drawing all furniture (menu + clock) in one
  camera block (`draw_furniture`). The menu scrim/panel are drawn
  through the scrim **material** (now parameterized with a `uColor`
  vec4 uniform), not `draw_rectangle`, which also mis-ordered against
  later text in the default-material batch.
- No regressions in tiles, glow, water, reflections, backdrop
  crossfade (frozen NP baselines byte-identical, §12).

## 11. Window resizing and viewport results

- Fit logging (`viewport fit x= y= w= h=`) unchanged; aspect always
  preserved (probe check), letterbox/pillarbox intact.
- Post-resize hit-testing: tile clicks select the right tile; bar
  clicks ignored (probe, unchanged from Phase 6).
- Menu hit-testing after resize: probe clicks menu rows via
  `fit`-scaled logical rects from the `M` seam — row click activates,
  scrim click closes (both PASS on native Windows).
- Text sharp at 480×272, 960×544, 1904×1043 (captured); 640×480 and
  1280×720 letterbox captures exist from Phase 6 and re-render through
  the same corrected path (shot mode exercised at 960×544 and
  1904×1043 this phase).

## 12. Regression results against Phase 6

- Frozen NP geometry baselines `shots/poc_{idle,nav25,nav50,nav100,
  pending,final}.json`: **byte-identical** after all Phase 7 changes.
- `tools/compare_snapshots.mjs` gate vs the Three.js reference: same
  documented mid-transition deltas as Phases 5/6 (worst nav50
  `rect.x` 24.90 — progress-matched mid-flight, unchanged).
- Channel-screen text ink boxes (name, chips) at 480×272: identical
  bounding boxes to the Phase 6 `ch_idle.png` baseline.
- No reference captures were regenerated to pass a gate. New shots are
  saved as `p7_*`; the old `ch_*` shots remain (their text pixels
  differ by design — the raster fix changes glyph rasterization, which
  is the point of the phase).
- Now-Playing behavior untouched (probe section C all PASS).

## 13. Automated test results

- `cargo test`: **78 passed, 0 failed** on WSL and on native Windows
  (was 66; +12: 10 in `options.rs` — page tables, toggle labels,
  navigation, wrap, animation clock; 2 in `render.rs` — raster policy,
  CSS ease-out equivalence). The tokens drift-guard test gained 10
  menu/clock reference checks inside the existing test.
- `cargo fmt --check`: clean. `cargo clippy --all-targets`: only the
  3 pre-existing warnings (`channels.rs:641`, `slotmodel.rs:274/311`).
- Shader contract test extended for the new `uColor` vec4 scrim
  uniform (GLSL ↔ MaterialParams ↔ MSL struct order).

## 14. Native Windows RTX 5070 validation

- Sync: `rsync -a --delete --exclude target --exclude .git --exclude
  shots --exclude snapshot.json` → `C:\Users\bruno\projects\sensme-macroquad-poc-win`.
- `build_win.bat`: clean. `test_win.bat`: 78/78 green.
- `tools/input_probe_win.ps1` extended with section **E** (options
  menu): O opens (root, sel 0), 9 root rows reported, Down/Up
  navigation, library Noop keeps page/sel, Enter navigates to view,
  toggle flips clock off/on, All-Day toggle flips setting and rebuilds
  the grid, Left returns to root, Esc closes, row click activates,
  scrim click closes, X closes. Result: **38/38 PASS** (17 new checks)
  on the RTX 5070, process alive through all interactions.
- Probe fixes this phase: correct Win32 scan codes (O=0x18, M=0x32,
  X=0x2D — the first attempt reused C/D/A codes) and the seam regex
  capture-group indexing. The documented Miniquad `WM_MOUSEMOVE`
  prerequisite and the Win11 window/client size distinction were
  respected unchanged.

## 15. WSL validation

- Renderer: llvmpipe (software) — the documented WSL2 hardware-GL
  limitation stands (Phase 4); not attempted to fix.
- All 78 tests green; shot mode exercised for every new state
  (`ch_menu`, `ch_menu_view`, `ch_menu_help`, `ch_menu_about`,
  `np_menu`) plus idle at 480×272 / 960×544 / 1904×1043.
- No llvmpipe-specific artifacts observed in the new elements; text
  quality matches Windows at the inspected sizes.

## 16. Performance and stability

Conditions: native release builds, default 480×272 window, boot state
= channel screen, 240-frame `--bench` loop (frame 1 includes warm-up;
wall-times, not raw GPU cost).

| Run | Renderer | avg | median | p95 | p99 |
|---|---|---|---|---|---|
| WSL | llvmpipe | 3.49 | 3.37 | 3.63 | 3.83 |
| Win #1–#3 | RTX 5070 | 13.26–13.31 | 13.34 | ~13.4 | ~13.6 |

- WSL is identical to Phase 6 (3.49 ms) — no cost regression from the
  menu/clock/text changes (the bench boots with the menu closed).
- The Windows loop is **again pinned at ~13.3 ms** (≈ 75 Hz panel
  refresh), the Phase 5 symptom; Phase 6 measured an unpinned 0.50 ms
  on the same machine. Bisect: disabling the new clock draw
  (temporary `DBG_NOCLOCK` experiment, since reverted) did **not**
  change the pacing — the pin is a presentation-path/DWM state
  difference in this session, not a code regression. Raw GPU frame
  time remains unmeasured (no reliable method; miniquad has no vsync
  control). The menu-open path adds two material quads + ~10 text
  draws per frame — negligible against the pinned interval.
- Stability: the probe exercised repeated navigation, menu open/close
  cycles, toggles, resizes and focus loss/restoration with the process
  alive at the end; no progressive artifacts in any captured shot.

## 17. Metal compatibility status

- The only shader change: the scrim material gained a `uColor` vec4
  uniform (GLSL + MSL updated together; the MSL `Uniforms` struct
  layout is prefix + `float4 uColor` @144, verified by the contract
  test). Explicit Metal backend selection untouched.
- Metal runtime: **NOT TESTED** (no macOS host). No Metal claim is
  made anywhere in this report.

## 18. Remaining limitations and unverified behavior

- PSP options-menu visuals are **[UV]** (no PSP menu reference photo);
  the sidebar reproduces the Three.js implementation, which is itself
  a clean-room interpretation.
- Library actions (scan, metadata, favourites/block clearing, database
  rebuild/wipe) are interface-faithful **no-ops** — no backend exists
  in the PoC.
- Settings are in-memory (production persists to localStorage); the
  clock hour is pinned to 12:00 for deterministic shots.
- Keyboard menu navigation (Up/Down/Enter/Left) is a **[PoC]** mapping
  of PSP D-pad semantics; the web shell is mouse-only, so no
  third-party keyboard reference exists.
- Help text PSP glyph names (◯ ✕ △) are rendered as key-cap words —
  the PoC font has no PSP button glyphs (asset rule: no Sony assets).
- Windows bench pacing is panel-refresh-pinned this session (§16);
  raw GPU cost unmeasured on all platforms.
- Metal runtime NOT TESTED; WSL hardware GL remains BLOCKED (Phase 4).

## 19. Final acceptance matrix

| Criterion | Status |
|---|---|
| Every evidenced action button implemented (chips + all menu rows) | PASS |
| Settings sidebar implemented and validated (WSL shots + Win probe) | PASS |
| All evidenced visible text present (clock, name, chips, menu, help/about) | PASS |
| Text sharp at 480×272 / 960×544 / 1904×1043, both platforms | PASS |
| Full-screen composition faithful to references | PASS (menu visuals Three.js-based; PSP menu [UV]) |
| Window resizing + hit-testing (tiles, bars, menu rows, scrim) | PASS |
| Now-Playing behavior unchanged (frozen baselines byte-identical) | PASS |
| Automated tests (78) green WSL + Windows | PASS |
| Native Windows RTX 5070 validation (probe 38/38) | PASS |
| WSL validation within llvmpipe limits | PASS |
| No production / frozen repo modifications | PASS |
| Metal runtime | NOT TESTED |
| Raw GPU frame time | NOT TESTED (no reliable method) |
| WSL hardware GL | BLOCKED (Phase 4, unchanged) |
| PSP menu visual fidelity | UNVERIFIED (no reference photo) |
