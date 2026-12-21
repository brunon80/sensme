# Phase 8 — The screen after Channel Selection: evidence, identification, and Now Playing (MainView) implementation

Date: 2026-12-09. Scope: identify the next screen in the original PSP
SensMe user flow immediately following Channel Selection, then spec,
implement, test, and visually validate it in the standalone Macroquad
PoC. Production Moodwave and the frozen PSP reconstruction were treated
as read-only throughout. No commits were made (the PoC is not a git
repository; working-tree state only).

---

## 1. Identifying the next screen (evidence first)

### 1.1 Reference media re-scan (complete)

Every reference video was re-scanned frame-by-frame (contact sheets at
2 fps for all 19 live `IMG_75xx.MP4` captures, 1 fps for
`demo_ref_video.MOV` 0–22 s and 4 fps for 59–69.6 s):

| Reference | Content |
|---|---|
| `demo_ref_video.MOV` 0–22 s | PSP XMB (music section, "SensMe channels" entry), PSP logo boot, dark, SensMe logo splash. No app screen. |
| `demo_ref_video.MOV` 22–49 s | Boot splash: logo + wave + cycling channel-color backgrounds. |
| `demo_ref_video.MOV` 50–58 s | Channel grid (6 tiles, photo thumbnails, name label). |
| `demo_ref_video.MOV` 59.2–59.6 s | **Channel confirm → direct crossfade to Now Playing.** The grid tiles fade out while the NP caption bar is already up; no intermediate screen. |
| `demo_ref_video.MOV` 59.6–69.6 s | Now Playing: card stack, text block, caption bar; SELECT opens the grid as an overlay on top of NP (64.5–65.75 s), ✕ confirms a new channel, grid closes back to NP (66 s). |
| `IMG_7501–7507` | Channel grid, caption `✕ Select  ◯ Back`. |
| `IMG_7508–7519` | Now Playing screens (various channels/backgrounds), text block + caption chips. |
| `IMG_7520–7521` | PSP options menu (Phase 7 reference). |

No frame anywhere shows a playlist/list screen.

### 1.2 Binary evidence (`EBOOT_dec.bin` strings)

Scene/caption-set names mined from the decrypted binary:
`SelectChannel, MainView, MainViewPause, MainViewFav, MainViewFavPause,
PlayList, PlayListFav, OptionTop, OptionSub, Notification, Agreed,
OkCancel, YesNo, Return, Pause, ErrorExit, Boot`.

- `MainView` + its `Pause`/`Fav` caption variants = the Now Playing
  screen with **state-dependent caption sets** (confirmed by the
  caption-key schema `NumCaption%s` / `Caption%sIcon%d` /
  `Caption%sText%d`).
- `ChannelSelectorOpenTime/CloseTime`, `ChannelSelectorInputEnableDelay`
  and `ChannelChangeEffectTime` parameter names confirm the
  grid→MainView transition is a timed crossfade, not a new screen.
- **`PlayList` / `PlayListFav`**: caption-set strings exist in the
  binary, but there is **zero visual evidence** for such a screen in
  any reference photo or video, and the caption table itself is
  data-driven from `ms0:/PSP/SENSME/*.gim` resources that are not part
  of the frozen reconstruction. Per the phase rules (do not invent
  screens), **PlayList is not implemented**; it is recorded here as an
  evidence gap. If reference media for it is ever captured, it becomes
  a candidate for a future phase.

### 1.3 Conclusion

The next screen in the PSP flow immediately following Channel
Selection is **Now Playing (binary scene `MainView`)**. The PoC already
implements its 3D card-stack scene (Phases 1–5), but the full PSP
screen — the furniture the PSP draws on top of the stack — is missing:
the right-aligned text block and the caption chip bar. **Phase 8
completes the Now Playing screen** with a new, separate state module
(`src/npview.rs`) — the card-stack state model (`scene.rs`) and the
channel-grid state model (`channels.rs`) are untouched.

---

## 2. Element inventory and provenance

| Element | PSP-confirmed | Three.js reference | PoC status after Phase 8 |
|---|---|---|---|
| Card stack + reflections + water | ✔ (video/photos) | ✔ | already (Phases 1–5) |
| Clock furniture (top-right) | system bubble only | ✔ (app furniture) | already (Phase 7) |
| **Text block**: right-aligned title, 1px rule, "Artist / Album" second line, floor reflection | ✔ (IMG_7510/7511/7513, demo 59.6–69.6 s) | ✔ | **new** |
| **Caption chips**: `[SELECT] Change Channels · [START] Pause · [↑] Add to Favourites` | ✔ (IMG_7510/7511/7513, demo) | variant (7 keyboard chips) | **new** (keyboard-adapted labels, §4.3) |
| Caption idle collapse to `△ Options` | ✔ (IMG_7510 t≈2 s, IMG_7513, demo 62–65 s) | ✘ (no collapse) | **new** |
| State-dependent caption sets (Pause↔Play, Favourite↔Unfavourite) | ✔ (binary `MainViewPause`/`MainViewFav`; PSP text unknown) | ✔ (state-aware desc) | **new** (production wording) |
| NP furniture dims with the stack while the grid is open | ✔ (demo 64.5–65.75 s: text visible dimmed under grid) | ✔ (`.nowplaying.dim`) | **new** |
| Dot grid (channel membership, top-right) | ✘ (absent in every PSP photo) | ✔ | **new** (fabricated membership, §4.5) |
| Play tag `▶` (top-left when playing) | ✘ | ✔ | **new** (triangle approximation) |
| Marquee scroll for overlong lines | ✘ (not observed) | ✔ | ellipsis truncation instead (§4.4) |
| `PlayList` screen | ✘ (strings only) | ✘ | **not implemented** (§1.2) |

---

## 3. Transition evidence (grid → Now Playing)

- Demo 59.2 s: ✕ press on the grid; 59.6 s: grid tiles mid-fade, NP
  caption bar already visible; 60 s: NP settled. The crossfade is a
  single timed transition (binary `ChannelChangeEffectTime`); the PoC
  already reproduces it (`motion::ENTER_NP_MS` 240 ms dim +
  `CHANNEL_SWITCH_MS` 320 ms backdrop crossfade, Phase 6).
- On entry the **text block and caption bar are present immediately**
  (59.6 s), with the production `fadeUp` (1.2 dvh rise,
  `enterNowPlayingMs` 240) — PoC reproduces the fadeUp.
- SELECT from NP opens the grid **as an overlay on top of the still
  mounted, dimmed NP** (demo 64.5–65.75 s; production
  `.nowplaying.dim` scale 0.78 / opacity 0.3) — the PoC's Phase 6
  dim already does this for the cards; Phase 8 extends it to the
  furniture.

---

## 4. Specification

All values come from `reference/tokens.json` / production `styles.css`
(design tokens are law, AGENTS §6); derivations are documented.

### 4.1 Text block (`.np-text`, `layout.title`, `type.npTitle`/`npBody`)

Production CSS box model, transcribed to the 480×272 logical screen:

- Box: `right = title.rightMargin·W = 0.95W`;
  `top = (title.baselineY − type.title.sizeH)·H = (0.74 − 0.0295)·H =
  193.2` (CSS uses `type-title-sizeH`, not `npTitle`, in the `top`
  calc — transcribed verbatim); `max-width = 44dvw = 211.2`;
  shrink-to-fit width; right-aligned.
- Title: `type.npTitle` sizeH 0.059 (16.05 px), weight 600
  (`name_font`), text-shadow `0 1px 8px rgba(0,0,0,.8)` → one offset
  dark pass (documented PoC approximation, same as name/clock).
  Baseline = `box_top + 0.9·size` (line-height 1.2: half-leading 0.1
  + ascent 0.8) = 207.7 — matches the reference shot measurement
  (ink baseline ≈ 208 at 480×272 scale).
- Rule: 1 px, `color.rule` rgba(255,255,255,0.55), margins 0.4 dvh
  (1.088 px) top/bottom → y = 213.6 (measured 213.5 ✔); width = box
  width.
- Second line: `type.npBody` sizeH 0.048 (13.06 px), weight 400
  (`body_font`), `color.textSecondary`; baseline = rule bottom +
  margin + 0.9·size = 227.5 (measured ≈ 227.5 ✔; the
  `layout.artistAlbum.baselineY` 0.81 token is the design-intent
  anchor, the rendered flow lands at 0.836 — the PoC mirrors the
  rendered flow, as in the reference shots).
- Reflection (`.np-text-reflect`): title+second mirrored about the box
  bottom, `scaleY(−1)`, opacity 0.14, mask fade (PoC: constant alpha,
  documented approximation like the grid name reflection).
- Overlong lines: the production marquee is implemented (Phase 8
  follow-up): a line whose inner width overflows the shrink-to-fit box
  by more than 1 px scrolls left — `--marquee-px = overflow + 8`, cycle
  `1.5 s + px·0.01 s`, keyframes `0%,12% → 0` / `88%,100% → −px`
  (12% pause at each end), phase origin = the track-change time (the
  web pins every animation to one `DocumentTimeline` at the `.np-text`
  remount), so the reflection copies scroll in lockstep. Lines within
  1 px of fitting (and all fitting lines) keep the static ellipsis
  path. An overflowing nowrap line rests at the box's LEFT edge —
  `text-align: right` does not flip overflowing inline content (the
  overflow goes right; verified in Chromium) — and its clip is a
  fragment-discarded rect (macroquad 0.4 has no public scissor API;
  `shaders::TEXTCLIP_*`), horizontal-only (the CSS line-box vertical
  clip is a sub-pixel no-op for these fonts — documented approximation).
  Math lives in `src/marquee.rs` (pure, tested); capture gate:
  `--shot np_marquee` / `np_marquee_end` (pinned phases, offsets printed
  to stderr).

### 4.2 Caption chips (PSP-confirmed structure)

- Full set (shown on entry and for `CAPTION_FULL_MS` = 2000 ms after
  any action — PoC-chosen timeout bounded by the demo: full at +1.8 s,
  collapsed at +2.8 s):
  `[Esc] Change Channels · [Space] Pause|Play · [F] Add to
  Favourites|Unfavourite`
- Collapsed set (idle): `[O] Options`.
- Chips are real buttons (hover/pressed styles as the grid chips),
  click actions: change / play-pause / favourite / open menu.
- Hidden while the options menu is open or the grid is open (the grid
  shows its own chips) — production `captionSegs = []` behavior.

### 4.3 Keyboard adaptation (PoC decision)

The PSP chips use PSP icons (SELECT/START/stick-up/△). The PoC is a
desktop shell and follows the Phase 6 precedent (grid chips carry
keyboard labels): the PSP 3-chip structure + idle collapse is kept,
labels are the PoC's keys. The production web shell instead shows a
7-chip keyboard set (adds Prev/Next/Add Music) — a production design
decision, not PSP behavior; recorded here, not adopted.

### 4.4 State model (`src/npview.rs`, new module)

- `playing: bool` — Space (when no pending candidate) toggles; PoC has
  no audio, playback is simulated (documented). Caption desc follows.
- `favourite: bool` — F toggles for the current track; caption desc
  follows (production wording; the PSP's `MainViewFav` caption text is
  unknown).
- Caption timer: any action (nav, confirm, toggle, entry) re-shows the
  full set for 2000 ms, then collapses to `[O] Options`.
- Track change (`scene.pos` change) replays the text-block fadeUp
  (production keyed crossfade).
- Screen entry replays fadeUp on text block + dot grid
  (`motion::ENTER_NP_MS`).
- Grid-open dim: furniture scales about the viewport center by
  `np_dim::SCALE` and fades to `np_dim::OPACITY` with the cards.

### 4.5 Dot grid + play tag (Three.js-confirmed furniture)

- `.dotgrid`: 4 columns, dot 1.6 dvh (4.35 px), gap 1.2 dvh (3.26 px),
  top = clock.topMargin + 4 dvh, right = clock.rightMargin. 13 dots =
  the 13 `color.channelHues` channels in token order. On = channel hue
  [0]; off = rgba(255,255,255,0.12). Glow skipped (documented).
- Membership is **fabricated deterministically** (PoC decision): the
  PoC has no classification data; the current channel's dot plus two
  id-derived dots are on. This is furniture, not classification.
- Play tag: filled triangle at `left = clock.rightMargin·W`,
  `top = clock.topMargin·H` (production CSS position), shown while
  `playing`.

### 4.6 Track metadata

The reference capture library (`/tmp/reflib/t1..t6.mp3`) is gone; the
metadata visible in the frozen reference shots is transcribed:
pos 0 `I'm Gone (Album Version)` / `3 Doors Down` / `3 Doors Down`
(ref_idle), pos 1 `Test Track 3` (ref_nav100), pos 2 `Test Track 6`
(ref_final). Positions 3–5 are PoC-chosen from the remaining reference
tag names (`Test Track 2/4/5`) — documented PoC decision.

---

## 5. Implementation

All new screen state lives in a dedicated module — nothing was added to
the Channel Selection or Now-Playing card state models (§ rule).

- **`src/npview.rs` (new)** — `Track`/`QUEUE` (§4.6) and `NpView`:
  `playing`, `favourite`, caption full/collapsed timer
  (`CAPTION_FULL_MS = 2000`), enter/text fade timers; `chips(now)`
  returns the state-dependent caption set (§4.2); `caption_full(now)`;
  `note_action(now)` re-shows the full set on any action; `dots()`
  deterministic membership (§4.5). 8 unit tests.
- **`src/tokens.rs`** — new `np_text` module (baseline 0.74, right
  margin 0.05, max width 0.44, rule alphas, reflection alpha 0.14,
  shadow alpha 0.8, baseline inset 0.9, line-height 1.2), `dotgrid`
  module (top extra 0.04, dot 0.016, gap 0.012, 4 columns, off-alpha
  0.12), the 13-entry `CHANNEL_HUES` table, and
  `type_::NP_TITLE_SIZE_H` / `NP_BODY_SIZE_H`. The
  `tokens_match_reference_json` guard now also pins the new values
  against `reference/tokens.json`.
- **`src/render.rs`** — `draw_np_furniture`: right-aligned text block
  (shadow pass + title + 1px rule + body + floor reflection through a
  mirrored camera), dot grid tinted by the selected channel's hue, and
  the play-tag triangle; all scale/fade about the viewport center with
  the grid-open dim (`np_dim::SCALE`/`OPACITY`). `draw_np_chips` +
  `chip_layout_groups` + `np_chip_rects` (hit rects),
  `truncate_ellipsis`, and `np_text_layout_from` with the reference
  calibration test (§6).
- **`src/main.rs`** — `App.npv`; input wiring: Space = pause (only when
  no pending card), F = favourite, nav keys also `note_action`, Esc =
  grid (unchanged), caption-chip clicks per screen
  (`press_np_chip`: Esc chip → grid, Space chip → pause, F chip →
  favourite; collapsed set: O chip → options menu). Automation seam:
  `np playing=… favourite=… caption=… chips=[…] rects=[…]` on stderr
  (Space/F and S). New shot states `np_full`, `np_collapsed`,
  `np_pause`, `np_fav`, `np_enter`, `np_track2`, `np_dim`;
  `--bench np` benches the now-playing screen.

Layer order (production z-order, §4): water → cards → **NP furniture
(z 20)** → scrim → grid → caption chips (z 60) → menu (z 50) → clock
(z 60) → blit. The furniture is drawn above the cards but **below**
the grid scrim, so the grid-open dim + scrim apply to the whole
`.nowplaying` layer exactly like production's `.nowplaying.dim`.
Chips are drawn **after** the water pass into the scene RT — like the
production DOM furniture, they stay crisp while the water distorts
only the backdrop and card reflections beneath them (verified with a
debug-marker experiment: a scene-RT rect below the waterline renders
crisp; the warped band at the bottom is the card's water reflection,
which is correct).

## 6. Automated tests

- `cargo test`: **87 passed, 0 failed** on WSL and on native Windows
  (msvc). New: 8 `npview` tests (caption sets per state, collapse and
  re-show timing, fades, dot membership) plus the render calibration
  test `np_text_layout_matches_reference_measurements` (title baseline
  ≈ 207.7, rule ≈ 213.6, second line ≈ 227.5 at 480×272, measured from
  `shots/ref_idle.png`) and the extended tokens guard.
- Determinism: repeated `--shot np_full` runs are **byte-identical**
  (PNG + JSON); all 7 NP states captured twice, identical.
- Regression gates: the frozen Now-Playing geometry JSONs
  (`poc_{idle,nav25,nav50,nav100,pending,final}.json`) are
  **byte-identical** on WSL and Windows; all 9 `ch_*.json` grid
  snapshots unchanged. The grid PNG diff vs the approved Phase 7
  baseline (`p7_ch_idle_960x544.png`) is 927 px > 8 (of 522k), located
  exactly in the play-tag, dot-grid and text-block regions — the new
  furniture dimmed behind the scrim, as intended.
- `cargo clippy` clean; `cargo fmt --check` clean.

## 7. Visual validation (WSL + Windows)

- WSL shots: `shots/p8_np_{full,collapsed,pause,fav,enter,track2,dim}`
  at 480×272 (+ JSON), and `p8_np_{full,pause,collapsed,fav}` at
  960×544; `p8_np_{full,pause}` at 640×480, 1280×720, 1920×1080.
- Caption states verified at 960×544 (4px text at 480×272 matches
  production's 1.5dvh scale): full set
  `[Esc] Change Channels · [Space] Pause · [F] Add to Favourites`;
  paused → `Space Play`; favourited → `F Unfavourite`; idle →
  `[O] Options` only. Text block: title + rule + `Artist / Album`
  right-aligned, reflection below — matches `shots/ref_idle.png`
  geometry within the calibration test's tolerance.
- `np_dim` shows the furniture dimmed with the cards under the scrim;
  `np_enter` shows the entry fade mid-flight.
- Windows native (RTX 5070): `tools/input_probe_win.ps1` extended with
  11 Phase 8 checks (seam parse, pause/resume labels, favourite
  labels, idle collapse, action re-show, Space-chip click pauses,
  Esc-chip click returns to channels): **48/48 PASS**.
- Cross-platform: NP shot JSONs byte-identical WSL↔Windows; PNGs
  differ only at AA edges — mean Δ 0.09–0.17/channel, **max Δ 3**,
  zero pixels Δ > 16 (better than the Phase 5 gate).
- WSL interactive: `tools/x_input_probe.py` updated for the Channels
  boot and extended with 11 Phase 8 steps (seam + chip clicks):
  **19/19 OK, RESULT: PASS**.
- Metal: **NOT TESTED** (no macOS host available).

## 8. Performance and stability

- WSL (llvmpipe, software): `--bench` 3.60 ms/frame
  (median 3.46, p95 3.79, p99 4.14); `--bench np` 3.28 ms/frame
  (median 3.17, p95 3.44, p99 3.75) — the NP furniture costs slightly
  less than the grid pass.
- Windows native (RTX 5070, driver vsync at 75 Hz): 13.31 ms/frame
  for both benches — presentation pacing, identical to Phase 5
  (13.33–13.38). Raw GPU frame time remains **BLOCKED** by the
  driver-enforced vsync (Phase 5 §10 limitation unchanged); the NP
  furniture adds no measurable pacing delta.
- Stability: Windows `stress_win.ps1` 3 start/render/stop cycles,
  RSS 130–134 MB, no leftover processes; the 48-check probe process
  alive at the end. WSL interactive 65 s: RSS flat at 184 MB
  (llvmpipe overhead), no growth, no progressive artifacts in any
  captured shot.

## 9. Fidelity checklist and deviations

| Element | Provenance | Status |
|---|---|---|
| Text block (title / rule / `Artist / Album`) | [PSP] photos + binary; [3JS] `.np-text` | implemented, calibrated to ref-shot measurements |
| Text floor reflection | [PSP] photos | implemented (constant-alpha approximation, below) |
| Caption chips, 3-chip structure + state sets | [PSP] photos + binary caption sets | implemented |
| Idle collapse → `[O] Options`, re-show on action | [PSP] video timeline | implemented; 2000 ms threshold is [PoC] |
| Dot grid (4 dots, channel hues) | [3JS] `.np-dots` | implemented; membership is deterministic [PoC] |
| Play tag (top-left triangle) | [3JS] `.np-playtag` | implemented |
| Grid-open dim of the whole NP layer | [3JS] `.nowplaying.dim` | implemented (furniture under the scrim) |
| Transition grid → NP | §3 evidence | unchanged (Phase 6 enter animation) |
| Marquee for long titles | [3JS] marquee | implemented (overflow+8 px scroll, 12% end pauses, shared phase origin; clip via fragment discard — §4.1) |
| Reflection mask fade | [3JS] gradient mask | **deviation**: constant alpha 0.14 |
| Dot glow | [3JS] | **deviation**: skipped (dots flat) |
| Chip corner radius | [3JS] 0.7vmin | **deviation**: plain rect (≈1.9px at 480×272) |
| Keyboard labels `Esc/Space/F/O` | Phase 6 precedent | [PoC] adaptation; PSP shows button glyphs |
| `PlayList` / `PlayListFav` screen | binary strings only | **not implemented** — zero visual evidence (§1.2 evidence gap) |
| Audio playback | — | not in scope; playback simulated (no audio in the PoC) |
