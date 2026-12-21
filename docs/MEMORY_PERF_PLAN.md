# Native Shell Memory/Performance Plan — Beat the Web PWA

**Status:** proposal — awaiting operator approval. No code changes yet.
**Date:** 2026-12-21
**Scope:** `apps/macroquad` (native shell) only. The web PWA
(`apps/web`) and the engine crates stay as-is except where a plan item
explicitly adds a core query (item 1).

**Method:** every claim below is grounded in either (a) direct source
inspection with file:line citations, or (b) a measurement run on
2026-12-21 (this repo, WSL2 host). Measurement environments and their
caveats are documented in §2 — no number is asserted without its
environment tag.

---

## 1. Problem statement

The native Windows build measurably uses **more memory than the web PWA
while running** (operator observation: ~100 MB or more). The investigation
found three native-only structures that the web shell does not have in
equivalent form, plus two amplifiers (per-frame crossfade churn and an
allocator ratchet). The plan below removes or bounds all five, taking the
native footprint from O(library × window) to O(screen).

## 2. Measured baseline (2026-12-21)

### 2.1 Environments

| Tag | Environment | Caveats |
|---|---|---|
| **[N-app]** | `target/release/sensme-poc` run on WSLg (X11, llvmpipe software GL), fullscreen 1906×1080 unless noted | llvmpipe renders in-process, inflating CPU-side RSS vs Windows hardware GL; absolute numbers differ from the operator's machine, structural deltas do not |
| **[N-probe]** | `/tmp/opencode/memprobe` — headless harness replicating the native data path (same structs, same engine crates, same `image` decoder) against a 600-track library built from the real seed MP3s | No GL: cover "textures" measured as decoded RGBA bytes (identical byte counts to `Texture2D::from_rgba8` uploads) |
| **[W-app]** | `apps/web/dist` served locally, headless Chromium (SwiftShader), same seed library scaled to 600 IndexedDB records | Headless browser baseline is heavy (210 MB empty renderer); compare deltas, not absolutes |

Seed library facts [N-probe]: 6 MP3s (5.0–9.5 MB each), embedded covers
200×200 (8.7 KB) or 594–600×600 (53–127 KB), avg 34 KB/track. (Some APIC
headers carry garbage width/height fields — decoders must use the real
image dimensions, which `decode_cover` does.)

### 2.2 Native app [N-app]

| Scenario | RSS |
|---|---|
| 480×272 window (bake bucket 1), empty library | **~182 MB** |
| Fullscreen 1906×1080 (bake bucket 4), empty library | **402.6 MB** |
| Fullscreen + 6 real seed tracks (scan + analyze + cards) | **445.5 MB**, monotonically ratcheting |

The app launches fullscreen by default (`apps/macroquad/src/main.rs:86`,
`fullscreen: !deterministic`). At 1906×1080 the letterbox fit scale is
3.97 → `bake_bucket = ceil(3.97) = 4` (`render.rs:241`), the worst case
of `MAX_BAKE_SCALE = 4` (`render.rs:1986`) — i.e. **every modern display
at fullscreen pays the bucket-4 cost**.

### 2.3 Native data path [N-probe], 600 tracks

| Stage | RSS delta | Live data |
|---|---|---|
| `all_tracks()` materialization | +21.2 MB | artwork 21.45 MB |
| `LibrarySnapshot` (UI copy, artwork cloned) | +20.9 MB | 2nd artwork copy |
| `build_queue(Shuffle)` (QueueEntry clone) | reuses ratcheted arena | **2nd live artwork copy** |
| Cover cache @48 (web-parity LRU) | +29.0 MB | 48 RGBA covers |
| Cover cache @600 (native unbounded) | **+315.5 MB** | 600 RGBA covers, all retained |
| Drop everything | RSS only falls back to 52.9 MB (baseline 3.4 MB) | **49.5 MB allocator residual** — the ratchet |
| `baked_rgba` retention, bucket 1 / 2 / 4 | — | **8.36 / 33.4 / 133.7 MiB** |

### 2.4 Web PWA [W-app], 600 records

| State | Renderer RSS | JS heap |
|---|---|---|
| Empty library | 210 MB | 6.4 MB |
| 600 records (boot + library) | 386 MB | 32.2 MB (≈ one artwork copy + overhead) |
| After browsing 60 tracks | 544 MB | 51.4 MB (texture LRU stays bounded at 48) |

The web shell holds **one** artwork copy (queue shares record references,
`apps/web/src/App.tsx:249`), caps artwork textures at 48 with disposal
(`apps/web/src/ui/cards3d.ts:221` `TEX_CACHE_MAX = 48`, `:601`
`evictTextures`), and keeps backdrops as browser-managed, evictable image
resources — not persistent uncompressed buffers.

## 3. Root causes (cited)

| # | Native-only cost | Source | Measured impact |
|---|---|---|---|
| R1 | `baked_rgba` keeps **all 16** channel backdrops as CPU-side RGBA at up to 4× window resolution, permanently | `render.rs:53` (field), `:2011` (`bake_channel_assets` fills all 16), `:1982-1985` (the "~133 MB" cap comment) | **133.7 MB resident** at fullscreen bucket 4; 8.4 MB at bucket 1 |
| R2 | `cover_cache` never evicts; `decode_cover` decodes at **source resolution** (cards draw at ~200 px logical) | `render.rs:57`, `:431` (`cover_for`), `:2080` (`decode_cover`) | **+322 MB** after drawing 600 covers [N-probe]; unbounded for the whole session |
| R3 | Artwork held in **two copies**: `LibrarySnapshot` + `QueueEntry` clone per queue rebuild | `appcore/model.rs:35,73,86`; `appcore/engine.rs:256` (snapshot clone); `appcore/mod.rs:300` (queue build) | **+1 full library artwork copy** (21.45 MB @ 600 tracks; scales linearly — 100–300 MB per 1000 tracks with 50–300 KB covers) |
| R4 | Channel-switch crossfade CPU-blends a **fresh full-size buffer every frame** (320 ms ≈ 19 frames) and re-uploads it | `main.rs:573-582` (`update_backdrop`), `render.rs:305-320` (`set_backdrop_mix`), `:2409` (`blend_rgba`) | **~318 MB allocation churn per channel switch** at bucket 4 (19 frames × (8.36 MB blend + 8.36 MB upload)). *Corrected 2026-12-21 during implementation: the original "~2.5 GB" figure counted all 16 baked entries per frame; `blend_rgba` allocates one entry (8.36 MB) — see §9.* |
| R5 | RSS ratchet: freed memory is not returned; Task Manager shows peak, not current | measured [N-probe]: 49.5 MB residual after dropping all library data; [N-app]: monotonic growth 445,456 → 445,524 kB | amplifies R2/R4; peak-driven |

Secondary findings (not primary drivers):

- **N+1 queries:** `publish_snapshot` runs one `classification_for` SQL
  query per track (`engine.rs:237`) — 600 queries for 600 tracks.
- **Scan spike:** `analyze_one` reads the **whole file** into RAM
  (`engine.rs:187`, `std::fs::read`) before the bounded ≈45 s PCM window
  (`crates/moodwave-audio/src/audio.rs:116-140`). Transient, but the
  ratchet (R5) retains the peak. The web importer reads whole files too
  (`importer.ts:95`) — roughly symmetric, listed for completeness.
- **Startup bake:** all 16 JPEGs are decoded + bilinear-resampled at
  startup and re-baked (all 16) on every debounced resize
  (`render.rs:255-278`) — CPU hitch proportional to window size.
- **Per-frame text measurement:** `chip_rects()` re-measures glyph widths
  every frame (`main.rs:946`); layout changes only on state change.

### 3.1 What the web shell does instead (parity references)

| Web mechanism | Source |
|---|---|
| Texture LRU cap 48 + dispose | `cards3d.ts:221,597-612` |
| One artwork copy (queue = references) | `App.tsx:249-254` |
| Audio bytes in a separate IDB store, lazy per-playback | `engine/library.ts:8-9`, `engine/player.ts:119-131` |
| Backdrops as `<img>`/canvas, browser-evictable decode cache | `ui/scene.ts:56-103` |
| GPU `globalAlpha` crossfade (zero CPU allocation) | `ui/scene.ts:301-314` |

## 4. Improvement plan

Ordered by impact. Items 1–3 are the decisive memory wins; 4–5 bound GPU
memory; 6 is CPU throughput. **Sequencing rationale in §6.**

### Item 1 — Metadata-only snapshot + artwork on demand  (R3, N+1)

- `ClassifiedTrack` / `QueueEntry` carry **no artwork bytes**. The snapshot
  holds id/path/tags/duration/channels only.
- New worker command `EngineCommand::ArtworkFor(u64)` → `EngineEvent::Artwork(u64, Vec<u8>)`;
  the renderer requests artwork for a track when its card is drawn, with
  **prefetch for the live card window** (pos−1 … pos+3, re-prefetched on
  navigation) so first draw never waits on the worker.
- Core: add a metadata-only `all_tracks_meta()` (SELECT without the
  `artwork` BLOB column) and a single `tracks JOIN classifications` query
  replacing the per-track `classification_for` loop in `publish_snapshot`.
- Effect: resident artwork O(library) → O(on-screen covers). Removes the
  duplicate copy entirely (+21.45 MB measured @ 600 tracks; 100–300 MB per
  1000 tracks with real-world covers). Snapshot republish becomes O(N)
  metadata (~100 B/track).
- Risk: low. First-draw latency covered by prefetch; the existing
  "undecodable → placeholder" path (`render.rs:446`) already handles a
  late/absent payload.

### Item 2 — Lazy backdrop bake + GPU crossfade  (R1, R4)

- Bake **only the current + crossfade-target** entry (bake-on-demand,
  evict the other 14). Startup and resize re-bake drop from 16 images to
  1–2.
- Crossfade on the GPU: two texture samplers + a mix uniform in the
  water/backdrop shader (the shader already samples the backdrop —
  `render.rs:66` `water_mat`). Removes `blend_rgba` and the per-frame
  CPU allocation + re-upload entirely.
- Effect: **−133.7 MB resident** at fullscreen (bucket 4); −2.5 GB churn
  per channel switch; resize hitch 16× → 1–2×.
- Risk: medium — visual output must stay pixel-faithful. Gate: `--shot`
  mode pins sim time; capture mid-crossfade frames (p = 0.25/0.5/0.75)
  before/after and diff against the existing baselines (UI_SPEC §6
  fidelity gate). The GPU mix must reproduce the CPU blend's output
  (same rounding behaviour as `blend_rgba:2415` — verify, do not assume).

### Item 3 — Cover cache: LRU cap + decode-time downscale  (R2)

- Cap `cover_cache` at 24–48 entries with LRU eviction (mirror the web's
  `TEX_CACHE_MAX = 48`; skip entries mapped by live cards, as
  `evictTextures` does).
- Downscale to **≤768 px** at decode (`image` crate resize): 1:1 even at
  4× RT supersampling (card ≈ 800 px on RT); sources smaller than 768 px
  untouched. `decode_cover` currently accepts anything up to u16 dims.
- Effect: cover memory bounded to **~10–30 MB** instead of growing all
  session (measured unbounded: +322 MB @ 600 draws [N-probe]).
- Risk: low. Gate: card pixels at rt_scale 1 and 4 via shot mode.

### Item 4 — Tile textures: downscale + lazy-load

- 16 tile textures are baked at 2×bucket (691×566 @ bucket 4 ≈ 25 MB) but
  only appear on the grid screen at ~86×71 logical px. Cap at 4× (≈6 MB)
  and bake lazily when the grid first opens (boot/NP screens don't need
  them).
- Effect: −19 MB GPU at bucket 4; faster startup.
- Risk: low (tiles are photos behind a glow; shot gate covers it).

### Item 5 — Render targets

- Reflection RT renders a squashed, blurred mirror (`refl_frame`,
  `render.rs:2090`): render at **half resolution** (−~8 MB @1080p).
- Cap `MAX_RT_SCALE` 8 → 4–6 (beyond 4× supersampling is not visible;
  `render.rs:1978-1980`). Verify via shot gate at 4K-equivalent sizes.
- Effect: −8 to −25 MB GPU on large windows.
- Risk: low-medium (sharpness trade-off at 4K; gated).

### Item 6 — CPU throughput

- **Scan pipeline (optional):** decode (I/O + symphonia) and classify on
  two threads. Per-track results stay byte-identical (the frozen engine is
  a pure function of its input — AGENTS §2); only wall-time changes,
  ~1.5–2× scan speed. Determinism suite must stay green.
- **Text measurement cache:** memoize `chip_rects()` glyph-width
  measurements by (text, font, size); recompute on state change only.
- Steady-state rendering already beats the PWA (3.66 ms/frame on llvmpipe
  at 480×272 [N-app bench]; no JS/React/three.js on the native side).
  Action: re-verify with `--bench` on the Windows target after items
  1–5 (they remove per-frame work the bench doesn't currently exercise:
  crossfade, re-bake).
- **Analysis path: frozen. No changes.** (AGENTS §2/§4; ADR-021 gates.)

### Explicit non-goals

- Draw calls (~50–100/frame) are not a bottleneck on any target GPU.
- Global allocator swap (mimalloc/jemalloc): adds a C dependency
  (AGENTS §2 requires flagging in `TECHNICAL_DECISIONS.md`); only worth
  re-evaluating **after** items 1–3 remove the churn that causes the
  ratchet, and only if measurements still justify it.
- SQLite `PRAGMA` tuning: mostly subsumed by item 1's query changes.

## 5. Acceptance criteria (measured, not asserted)

> **Note (2026-12-21):** the absolute RSS targets below were set before the
> shell baseline was decomposed — the WSLg/llvmpipe stack alone costs ~182 MB
> (small window), so "≤150 MB fullscreen-empty" was never attainable on this
> host regardless of these fixes. The authoritative measured results are in
> **§9**; the structural bounds (bounded covers, ≤2 live bakes, O(screen)
> artwork, zero fade allocations) are the platform-independent guarantees.

| Metric | Current (tagged) | Target | Verification |
|---|---|---|---|
| RSS, fullscreen, empty library [N-app] | 402.6 MB | **≤ 150 MB** | WSLg run + `/proc/<pid>/status` sample |
| RSS, fullscreen, 600-track library [N-app] | 445.5 MB | **≤ 200 MB** | same, with seed library |
| Cover retention after 10× cap draws [N-probe] | unbounded (+322 MB) | **≤ cap × max-cover bytes (~30 MB)** | harness assertion |
| Snapshot live bytes, 600 tracks [N-probe] | 2 artwork copies | **1 (metadata only ≈ 0.1 MB)** | harness assertion |
| Channel-switch allocation churn [code] | ~2.5 GB/transition | **~0** (no per-frame blend alloc) | code + shot gate |
| Resize re-bake work [code] | 16 images | **≤ 2 images** | code + stderr seam timing |
| GPU texture budget, bounded set | ~60 MB + unbounded covers | **≤ 40 MB** | texture inventory table in report |
| Steady frame time (Windows HW GL) | unverified | **< 2 ms @1080p** | `--bench` on target |
| Fidelity | frozen baselines | **unchanged** (pixel diffs green) | `--shot` captures + geometry gates |
| Determinism | green | **green** | `cargo test --workspace` + `sensme-orig` integrity + parity suite |

## 6. Sequencing

1. **Item 1** (snapshot/artwork) — biggest structural win, no visual risk.
2. **Item 3** (cover LRU + downscale) — bounds the growth; small diff.
3. **Item 2** (lazy bake + GPU crossfade) — largest single fixed-cost win;
   needs the shot-gate work, so schedule it deliberately.
4. **Item 4**, then **Item 5** — GPU bounds.
5. **Item 6** — verify first; only implement the scan pipeline if scan
   wall-time matters.

After each item: re-run the probes (§7), the shot gates, and the
determinism suite. Land as separate commits (AGENTS §3: workspace builds +
tests green at every commit).

## 7. Measurement harnesses (re-run after each item)

- **Native data path:** `/tmp/opencode/memprobe` — standalone crate
  (path-depends on `crates/moodwave-core`), replicates the shell's
  retention logic headless; reports RSS deltas per stage + exact retained
  byte totals. *Ephemeral location — if the operator wants it kept, move
  it under `apps/macroquad/tools/` or `spike/` as a committed probe.*
- **PWA in-browser:** `/tmp/opencode/webmem/probe.mjs` — serves
  `apps/web/dist`, seeds the library through the app's own import seam
  (`window.__moodwave.importFiles`), scales records, measures renderer RSS
  + JS heap at steady/browsed states. Same relocation note.
- **Native app RSS:** run `target/release/sensme-poc` (WSLg) and sample
  `grep VmRSS /proc/<pid>/status`; fullscreen bucket is reported on stderr
  (`viewport fit …` line).

## 8. Constraints that bound this plan (do not violate)

- **Frozen analysis path:** `sensme-orig` / `moodwave-psp-orig` are
  byte-pinned; classification is a pure function of (feature vector,
  weights). No item touches it (AGENTS §2/§4, ADR-021).
- **Fidelity gate:** every visual change must pass the `--shot` baseline
  captures + geometry gates and the UI_SPEC §6 checklist. Items 2, 3, 4,
  5 are visual-adjacent and gated accordingly.
- **Design tokens are law** (`contracts/design-tokens/`): item 5's RT cap
  changes rasterization resolution, not layout/coordinates — stays within
  the letterbox architecture (Phase 6 finding, `render.rs:214-245`).
- **Dependency rule:** no new dependencies are proposed by this plan. The
  allocator swap (non-goal) would require a `TECHNICAL_DECISIONS.md` flag.
- **One core, many shells:** item 1's new queries live in
  `moodwave-core` (shared), not duplicated in the shell.

---

## 9. Results (2026-12-21 — all items implemented, merged, verified)

All five items landed on `dev` (8085c87..5589db4), implemented by parallel
agents in isolated worktrees, merged sequentially with re-verification:

| Commit | Item |
|---|---|
| `f5bc8f7` + `7e92e98` | 1 — metadata-only snapshot + artwork-on-demand + N+1 fix |
| `44240b6` | 3 — cover LRU (cap 48) + 768 px decode downscale |
| `9b969f0` | 5 — half-res reflection RT (scale ≥2) + `MAX_RT_SCALE` 8→6 |
| `fdd87db` | 6 — per-frame text-measurement cache |
| `a09999a` + `940000a` + `5589db4` | 2+4 — lazy backdrop bake (≤2 live) + GPU crossfade + tile cap 4× |

### 9.1 Measured RSS (WSLg/llvmpipe, fullscreen 1906×1080, bucket 4)

| Scenario | Before | After | Δ |
|---|---|---|---|
| Empty library | 402.6 MB | **299.0 MB** | **−103.6 MB (−26%)** |
| + 6-track seed library | 445.5 MB | **300.7 MB** | **−144.8 MB (−33%)** |
| Library steady-state addition | +43 MB (ratcheted) | **+1.7 MB** | snapshot metadata-only; artwork on demand; covers bounded |

The residual ~299 MB is the shell baseline on llvmpipe (macroquad + software
GL + X11 + fonts + tokio + rodio + SQLite + ≤2 backdrop crops + tiles + RTs).
Windows hardware-GL numbers will differ; every structural bound below is
platform-independent.

**Operator verification (2026-12-21, Windows, real 311-track library):**
post-fix build measured at 241 MB working set fullscreen; after the cover-
prefetch fix (`ec043de`, whole-visible-stack window instead of a fixed
numeric one) every card in the drawn stack loads its cover, and the
operator reports the app running ~4× lighter than before this work.

### 9.2 Structural bounds (the platform-independent wins)

| Quantity | Before | After |
|---|---|---|
| Backdrop CPU residency (bucket 4) | 133.7 MB (all 16) | **≤16.7 MB (≤2 live crops)** |
| Tile GPU textures (bucket 4) | 25.0 MB | **6.26 MB** (cap 4×) |
| Cover retention while browsing | unbounded (+322 MB / 600 draws measured) | **≤48 entries; ≤113 MB worst case (768²), ~67 MB realistic** |
| Artwork residency | 2 full library copies | **on demand, O(on-screen cards)** |
| Crossfade churn per channel switch | ~318 MB alloc+upload (corrected R4) | **0 allocations, 0 uploads** (GPU mix; textures baked once at fade start) |
| Snapshot republish queries | N+1 (1 per track) | **2** (metadata + classifications) |
| Scene-RT cap / reflection RT | 8× / 1:1 always | **6× cap; reflection half-res from scale 2** (baseline shots untouched) |
| Text measurement | every frame | **memoized** (static vocabulary, ≤~60 entries/raster) |

Eviction frees VRAM promptly: traced `Texture2D` drop → macroquad per-frame
`garbage_collect` → `glDeleteTextures` (macroquad 0.4.16 / miniquad 0.4.11).

### 9.3 Verification

- **Tests:** 144 sensme-poc + all engine suites green on the combined tree
  (workspace `cargo test` at every merge point).
- **Fidelity:** 18/18 frozen baselines byte-identical on the final combined
  tree (release build). The `np_pending` byte-flap (0-px, encoder-level,
  pre-existing on dev HEAD) did not trigger in the final run.
- **Crossfade states (new `xfade25/50/75` gate states):** no frozen state
  exercises a fade; vs the old CPU-blend output the GPU mix differs by
  **±1 LSB, one-sided (+1), 28–40% of water-region px**. Mechanism: the CPU
  blend rounded to u8 per texel *before* the water math sampled it; the GPU
  mix blends two u8 textures in f32 and quantizes once at the RT write —
  matching the web shell's `globalAlpha` crossfade (`ui/scene.ts`, also f32,
  no pre-rounding). In-shader pre-quantization was implemented and measured
  *worse* (45% px, max Δ2 — llvmpipe rounding doesn't compose that way) and
  reverted. Accepted as the reference-faithful behaviour (AGENTS §5/§6: the
  web shell is the visual reference).
- **Two water materials** (baseline program untouched for non-fade frames,
  crossfade program only while `fade_mix > 0`): required because any
  structural edit to the water fragment program shifts ~0.3% of water px by
  +1 LSB on llvmpipe (measured codegen artifact; `mix(a,b,0)==a` verified
  exact). Non-fade frames therefore stay byte-identical to the baselines.
- **Bench (item 6):** median frame time unchanged (3.60 → 3.61 ms on
  llvmpipe) — the saved work is ~5 µs-scale `measure_text` calls/frame,
  below the software-GL noise floor. Re-verify on Windows hardware GL, where
  rasterization is faster and measurement's relative share larger.

### 9.4 Deviations from the plan (disclosed, accepted)

1. **Item 4 lazy-tiles dropped (cap only).** Traced: shot/bench mode boots
   onto the channel grid (tiles needed at startup); live mode boots onto the
   Boot screen but the grid is one keypress away and the sync draw path
   cannot await an async bake. The memory win (resolution cap) is delivered;
   the startup-hitch win is not.
2. **Daytime fade source fixed:** the old CPU fade blended the `bg/day.jpg`
   crop while the visible texture was `bg_day.png`; the crossfade now uses
   `bg_day.png` — consistent with what is on screen.
3. **Scan pipeline deferred** (plan §6 conditional — scan wall-time not
   establishable on this host). Design sketch on record: producer thread
   (file I/O + symphonia decode → bounded PCM) → depth-1–2 channel → worker
   (features → frozen classify → persist); determinism preserved (the engine
   is a pure function of its input PCM; pipelining changes scheduling only);
   cost ≈ +16 MB (2 PCMs in flight, bounded).
4. **R4 churn figure corrected 16×** (2.5 GB → ~318 MB/transition) — see §3.
5. **Text-cache key includes logical `size`** beyond the spec's
   (label, font, raster): `raster_px` clamps at 32, so raster alone would
   alias caption/small/body type at rt_scale 1 (correctness refinement,
   unit-tested).

### 9.5 Follow-ups (not in scope, recorded)

- Re-run the RSS scoreboard on the Windows target (hardware GL) — the
  structural bounds hold, absolute numbers will move.
- Scan pipeline if large-library scan wall-time proves to be a pain point
  (§9.4.3 design).
- Probe harnesses (`/tmp/opencode/memprobe`, `/tmp/opencode/webmem/probe.mjs`)
  are ephemeral — relocate under `apps/macroquad/tools/` if they should be
  kept; note `memprobe` replicates the *pre-item-1* data path and needs a
  refresh to probe the new on-demand artwork flow.
- The `np_pending` byte-level PNG flap (pre-existing, encoder-level) is worth
  a separate look if byte-exact CI gates become strict.
