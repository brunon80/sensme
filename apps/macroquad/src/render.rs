//! Macroquad rendering layers for the now-playing and channel-grid scenes.
//!
//! Per-card transforms are applied by rebuilding each card's four vertices
//! on the CPU every frame (agreed PoC strategy: macroquad 0.4 has no
//! per-object model-matrix API; ~12 quads is trivial). All transform logic
//! lives in this module's `card_frame`/`refl_frame`/`shadow_frame`/
//! `tile_frame` helpers, isolated so a custom-material uniform-matrix
//! strategy can be evaluated later without touching the scene or shader
//! code.
//!
//! Phase 6 letterbox architecture: the whole scene is rendered into a
//! `scene_rt` sized to the letterbox viewport (480×272 logical units at
//! the default window, supersampled on large windows) and blitted
//! scaled/centered to the window (`blit`, `viewport::Fit`). Cameras and
//! coordinates stay in 480×272 logical units; backdrop/tile textures
//! re-bake at a resolution bucket following the window (debounced).
//!
//! Pass order per frame (mirrors scene3d.ts + cards3d.ts + Carousel.tsx):
//! 1. Reflection pass: clear the reflection RT (explicit clear quad —
//!    macroquad does not clear render targets), draw mirrored+squashed card
//!    clones far-first into it (same camera, painter's order, no depth).
//! 2. Water pass: one fullscreen quad with the ported water material,
//!    sampling the backdrop (`Texture`, crossfade-mixed with the
//!    `uBackB` target by `uMix` — item 2) and the reflection layer
//!    (`uCards`).
//! 3. Card pass: per card, shadow plane then card plane, far-first, with
//!    the grid-open dim applied to the elements (never to the water layer).
//! 4. Scrim pass (grid open): fullscreen dark layer, `carousel.scrim`.
//! 5. Grid pass: glow, tiles, floor reflections, channel name, caption
//!    chips (UI_SPEC §1 layer order).
//! 6. Blit: scene RT → window at the letterboxed viewport rect.

use macroquad::prelude::*;

use crate::camera::{CardCamera, GridCamera, NdcCamera};
use crate::channels::{ChannelState, Entry, TileGeom};
use crate::marquee;
use crate::npview::{self, NpView};
use crate::options::{self, OptionsState, Page, Settings as MenuSettings};
use crate::scene::{CardState, Scene};
use crate::shaders;
use crate::tokens::{
    self, caption, carousel as cb, clock as clk, dotgrid, empty, menu as mb, np, np_dim, np_text,
    type_, update, water, CANVAS_H, CANVAS_W, WATERLINE_Y,
};

pub struct Renderer {
    /// Visible backdrop texture (GPU slot A, sampled as `Texture` by the
    /// water shader).
    pub backdrop: Texture2D,
    /// Crossfade-target texture (GPU slot B, sampled as `uBackB` by the
    /// water shader and mixed A→B by `fade_mix` — MEMORY_PERF_PLAN item
    /// 2: no CPU blend, no per-frame upload). Outside fades it mirrors
    /// `backdrop` (uMix = 0 ⇒ the mix is exactly slot A).
    backdrop_b: Texture2D,
    /// On-demand backdrop bake cache: at most the visible crop plus the
    /// active crossfade target (was: all 16 backdrops as CPU RGBA —
    /// 133.7 MB resident at fullscreen bucket 4; MEMORY_PERF_PLAN item 2,
    /// root cause R1). Baked at `bake_bucket`× the 480×272 logical screen
    /// (1× at the default window; re-baked on window resize so the
    /// water/backdrop layer stays sharp on supersampled scene RTs).
    bake_cache: BakeCache,
    /// Crossfade mix the water shader samples (0 = no fade; set by
    /// `set_backdrop_mix`, cleared when the fade completes).
    fade_mix: f32,
    /// Per-track album-art textures (track id → decoded cover), filled on
    /// first draw from the on-demand artwork map (`AppCore::artwork`);
    /// tracks whose art has not arrived / does not exist draw the
    /// synthesized placeholder instead (see `placeholder`). Bounded by the
    /// [`COVER_CACHE_MAX`] LRU (see `cover_lru`).
    cover_cache: std::collections::HashMap<u64, Texture2D>,
    /// LRU ordering for [`cover_cache`]: track ids, most-recently-used
    /// first. A pure container (no GL types) so the eviction order is
    /// unit-tested headless.
    cover_lru: LruOrder,
    /// Synthesized no-art placeholders, cached per carousel entry (the web
    /// shell caches its placeholder texture per entry the same way).
    placeholder_cache: std::collections::HashMap<crate::channels::Entry, Texture2D>,
    /// Last logged furniture layout state (the `np-furniture` stderr seam).
    last_furniture_dbg: Option<String>,
    pub shadow: Texture2D,
    /// Tile photos, cover-cropped to the card aspect (2×bucket, capped
    /// at 4× for memory — see `tile_factor`).
    tile_tex: std::collections::HashMap<Entry, Texture2D>,
    pub water_mat: Material,
    /// Crossfade water material (MEMORY_PERF_PLAN item 2): identical
    /// program plus the `uBackB` sampler + `uMix`. Used only while a
    /// fade runs — non-fade frames draw with the untouched baseline
    /// `water_mat` (the crossfade program's extra sampler/mix shifts
    /// llvmpipe codegen by ±1 LSB even at uMix = 0; see the shaders.rs
    /// section doc for the measured isolation).
    pub water_mat_xfade: Material,
    pub card_mat: Material,
    pub clear_mat: Material,
    pub tile_mat: Material,
    pub glow_mat: Material,
    pub scrim_mat: Material,
    pub blit_mat: Material,
    /// Now-playing text with a fragment-discarded clip rect (the
    /// marquee container box; `shaders::TEXTCLIP_*`). In-box pixels are
    /// identical to the default material — only the scroll clipping is
    /// added.
    pub text_clip_mat: Material,
    /// Startup-splash backdrop (UI_SPEC §10): hue-cycling gradient +
    /// wave ribbons + crest flare + star specks, all procedural.
    pub splash_mat: Material,
    /// Card-reflection render target (GL-oriented on both backends).
    /// 1:1 with the scene RT below rt_scale 2 (the frozen 480×272
    /// baselines sample it exactly); half resolution per axis from
    /// rt_scale 2 up — the reflection is squashed + water-blurred and
    /// sampled by normalized uv, so the halving is invisible on large
    /// windows while bounding RT memory (see `rt_dims`).
    pub rt: RenderTarget,
    /// The full 480×272 logical scene, blitted to the window.
    pub scene_rt: RenderTarget,
    pub card_cam: CardCamera,
    pub refl_cam: CardCamera,
    pub ndc_cam: NdcCamera,
    pub grid_cam: GridCamera,
    name_font: Font,
    caption_font: Font,
    body_font: Font,
    /// Current window size (only the blit mapping depends on it; the
    /// scene itself is always 480×272 logical units).
    pub width: f32,
    pub height: f32,
    /// Scene-RT supersampling factor vs the 480×272 logical screen
    /// (follows the window's letterbox fit, capped at `MAX_RT_SCALE`;
    /// keeps text/edges crisp on large windows — the logical layout and
    /// all coordinates stay in 480×272 units).
    rt_scale: f32,
    /// Scene-RT pixel dimensions — the water/text-clip shaders' px space
    /// (see `draw_np`). Tracks the SCENE RT, never the (possibly
    /// half-resolution) reflection RT; equals 480×272 at rt_scale 1.
    rt_px: (u32, u32),
    /// Backdrop/tile bake resolution bucket (× the 480×272 logical
    /// screen). Follows the window's fit scale (capped at
    /// `MAX_BAKE_SCALE`) so the photo backdrop stays sharp; 1× at the
    /// default window keeps the frozen 480×272 baselines exact.
    bake_bucket: u32,
    /// Bucket awaiting re-bake (applied debounced from the main loop —
    /// re-baking decodes 16 JPEGs, so it must not run per resize event).
    pending_bucket: Option<u32>,
    /// Entry whose photo is currently the visible backdrop (used to
    /// rebuild the texture after a re-bake).
    cur_entry: Entry,
    /// Diagnostic seam: per-line marquee state from the most recent
    /// `draw_np_furniture` call — `(scroll offset, full distance)` in
    /// logical px; `(0.0, 0.0)` = static line. Title first, second line
    /// second. Printed by the `np_marquee*` shots so the pinned capture
    /// phase can be tuned deterministically.
    pub last_marquee: [(f32, f32); 2],
    /// Memoized text measurements (perf plan item 6): [`MeasureKey`] →
    /// width in logical px. Every cached label is `'static` by
    /// construction — chip keys/descriptions, the grid-chip literals,
    /// the empty-card constants, the 16 channel names, and the
    /// tracked-logo glyphs — so keys own no heap memory and **no
    /// eviction is needed**: the entry count is bounded by the static
    /// chip vocabulary (≤ ~60 entries per raster size, unit-tested)
    /// times the handful of distinct raster sizes a session sees (one
    /// per `rt_scale` a resize passes through; a resize simply adds
    /// new keys — stale ones stay bounded the same way). A cached
    /// width is exactly what `measure_text` returned for the same
    /// (text, font, raster, scale), so layout and pixels never change.
    text_widths: std::collections::HashMap<MeasureKey, f32>,
}

/// World-space frame of one card: center, half extents, yaw.
#[derive(Debug, Clone, Copy)]
pub struct CardFrame {
    pub center: Vec3,
    pub hx: f32,
    pub hy: f32,
    pub yaw: f32,
}

/// Base background (`color.bgBase` #0B0D12), used for the window bars and
/// the scene clear.
pub const BG_BASE: Color = Color::new(11.0 / 255.0, 13.0 / 255.0, 18.0 / 255.0, 1.0);

/// Hard cap on the decoded-cover cache (entries), evicting least-recently-
/// used beyond it — parity with the web shell's texture LRU
/// (`TEX_CACHE_MAX = 48`, apps/web/src/ui/cards3d.ts). Bounds cover memory
/// at `cap × max-cover bytes` (~48 × 2.25 MB worst case with the 768 px
/// decode downscale) instead of growing for the whole session.
const COVER_CACHE_MAX: usize = 48;

/// Which of the renderer's three fonts a measurement refers to.
/// macroquad's `Font` is `Clone`-only (no `Hash`/`Eq` — it wraps
/// `Arc<Mutex<..>>` internals), so measurement-cache keys carry this
/// small discriminator instead; [`FontId::resolve`] maps it back to the
/// loaded font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FontId {
    Name,
    Caption,
    Body,
}

impl FontId {
    fn resolve<'a>(self, name: &'a Font, caption: &'a Font, body: &'a Font) -> &'a Font {
        match self {
            FontId::Name => name,
            FontId::Caption => caption,
            FontId::Body => body,
        }
    }
}

/// Text-measurement cache key: everything that can change the measured
/// width of a label — the font, the glyph rasterization size, the
/// logical size (`measure_text` scales the raster by `size / raster`),
/// and the label itself. `size` is part of the key because `raster_px`
/// clamps to `MIN_RASTER` (32): at rt_scale 1, caption (≈4.1 px),
/// small (≈5.0 px), and body (≈6.5 px) type all rasterize at 32 with
/// different `font_scale`s — the raster alone would alias them.
#[derive(Debug, Clone, Copy, PartialEq)]
struct MeasureKey {
    font: FontId,
    /// Glyph rasterization size in px (the `raster_px` output).
    raster: u16,
    /// Logical text size in logical px (the `font_scale` numerator).
    size: f32,
    /// The measured label — `'static` by construction: every cached
    /// label is a literal, a const, an `Entry::name()`, or an
    /// `npview::Chip` field (all `&'static str`).
    text: &'static str,
}

// `f32` implements neither `Eq` nor `Hash`, so both are written by hand
// over `to_bits`: every call site derives `size` from the same token
// arithmetic (`type_::*_SIZE_H * CANVAS_H`), so bit-exact comparison is
// correct — and conservative: two call sites that ever disagreed by an
// ulp would simply get separate entries, each caching its own measured
// width (never a wrong one). Sizes are never NaN.
impl Eq for MeasureKey {}

impl std::hash::Hash for MeasureKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.font.hash(state);
        self.raster.hash(state);
        self.size.to_bits().hash(state);
        self.text.hash(state);
    }
}

/// Cache-memoized measurement (perf plan item 6): returns the stored
/// width on a hit; on a miss calls `measure()`, stores the result under
/// `key`, and returns it. Extracted as a generic helper so the cache
/// logic is unit-testable headlessly with a mock measurer — the real
/// path needs a font + GL context. The stored value is exactly the
/// measurer's return for that key, and `measure_text` is deterministic
/// in (text, font, raster, scale), so a cached width always equals a
/// fresh one (the fidelity gate verifies this empirically).
fn measure_cached<K: std::hash::Hash + Eq, F: FnOnce() -> f32>(
    map: &mut std::collections::HashMap<K, f32>,
    key: K,
    measure: F,
) -> f32 {
    if let Some(&w) = map.get(&key) {
        return w;
    }
    let w = measure();
    map.insert(key, w);
    w
}

impl Renderer {
    pub async fn new(aspect: f32) -> Self {
        let backdrop_img = load_image("assets/bg_day.png")
            .await
            .expect("assets/bg_day.png must exist (see assets/README.md)");
        // Bake the crop once: the same bytes are uploaded to the GPU
        // texture and kept in the cache's visible slot.
        let day_rgba = bake_backdrop_rgba(&backdrop_img, CANVAS_W as u32, CANVAS_H as u32);
        let backdrop = Texture2D::from_rgba8(CANVAS_W as u16, CANVAS_H as u16, &day_rgba);
        // No fade at startup: slot B mirrors slot A (uMix = 0).
        let backdrop_b = backdrop.clone();
        // Channel tile photos (scene.ts PHOTO_MAP names under assets/bg/).
        // Baked at startup: shot/bench mode opens on the channel grid
        // (App::new(false) → Screen::Channels), so the tiles are needed
        // on the first frame. Bucket 1 at startup: the frozen 480×272
        // baselines sample exactly these bakes. Only the BACKDROP bakes
        // are lazy now (MEMORY_PERF_PLAN item 2): the cache holds the
        // visible crop (Daytime → bg_day.png) and, during a crossfade,
        // its target — the other 14 backdrops never sit resident.
        let tile_tex = bake_tiles(1).await;
        let mut bake_cache = BakeCache::new();
        bake_cache.set_visible(BakedCrop {
            entry: Entry::Daytime,
            rgba: day_rgba,
        });
        let shadow = bake_shadow_texture(CANVAS_H);
        // Startup is always rt_scale 1: both RTs are 480×272 and the
        // reflection stays 1:1 (the frozen baselines sample exactly
        // these — see `rt_dims`).
        let ((scene_w, scene_h), (refl_w, refl_h)) = rt_dims(1.0);
        let rt = render_target(refl_w, refl_h);
        let scene_rt = render_target(scene_w, scene_h);
        // Typography: Source Sans 3 (the token family's clean-room
        // stand-in for the PSP font, SIL OFL — assets/fonts/LICENSE.md).
        // Glyphs rasterize at their on-RT pixel size (`raster_px`) for
        // crisp small text (Phase 7).
        let name_font = load_ttf_font("assets/fonts/SourceSans3-Semibold.ttf")
            .await
            .expect("assets/fonts/SourceSans3-Semibold.ttf must exist");
        let caption_font = load_ttf_font("assets/fonts/SourceSans3-Medium.ttf")
            .await
            .expect("assets/fonts/SourceSans3-Medium.ttf must exist");
        let body_font = load_ttf_font("assets/fonts/SourceSans3-Regular.ttf")
            .await
            .expect("assets/fonts/SourceSans3-Regular.ttf must exist");
        Self {
            backdrop,
            backdrop_b,
            bake_cache,
            fade_mix: 0.0,
            cover_cache: std::collections::HashMap::new(),
            cover_lru: LruOrder::new(COVER_CACHE_MAX),
            placeholder_cache: std::collections::HashMap::new(),
            last_furniture_dbg: None,
            shadow,
            tile_tex,
            water_mat: shaders::load_water_material(),
            water_mat_xfade: shaders::load_water_material_xfade(),
            card_mat: shaders::load_card_material(),
            clear_mat: shaders::load_clear_material(),
            tile_mat: shaders::load_tile_material(),
            glow_mat: shaders::load_glow_material(),
            scrim_mat: shaders::load_scrim_material(),
            blit_mat: shaders::load_blit_material(),
            text_clip_mat: shaders::load_textclip_material(),
            splash_mat: shaders::load_splash_material(),
            rt: rt.clone(),
            scene_rt: scene_rt.clone(),
            card_cam: CardCamera::new(aspect),
            refl_cam: CardCamera {
                aspect,
                view_h: CANVAS_H,
                render_target: Some(rt),
                // Metal stores render-target row 0 at NDC y=+1 (OpenGL at
                // y=-1); flipping the RT camera's projection makes the
                // reflection layer GL-oriented on both backends.
                flip_y: metal_active(),
            },
            ndc_cam: NdcCamera {
                render_target: Some(scene_rt),
            },
            grid_cam: GridCamera::new(aspect),
            name_font,
            caption_font,
            body_font,
            width: CANVAS_W,
            height: CANVAS_H,
            rt_scale: 1.0,
            rt_px: (scene_w, scene_h),
            bake_bucket: 1,
            pending_bucket: None,
            cur_entry: Entry::Daytime,
            last_marquee: [(0.0, 0.0); 2],
            text_widths: std::collections::HashMap::new(),
        }
    }

    /// Backdrop/tile bake dimensions for the current bucket.
    fn bake_dims(&self) -> (u32, u32) {
        (
            CANVAS_W as u32 * self.bake_bucket,
            CANVAS_H as u32 * self.bake_bucket,
        )
    }

    /// Bake one entry's backdrop crop at the current bucket (on-demand;
    /// see `bake_crop_sync`).
    fn bake_crop(&self, entry: Entry) -> BakedCrop {
        bake_crop_sync(entry, self.bake_bucket)
    }

    /// Window size changed: the blit mapping follows, and the scene RTs
    /// are recreated at the letterbox viewport's pixel size (capped at
    /// `MAX_RT_SCALE`× the logical screen; the reflection RT goes
    /// half-resolution from scale 2 up — see `rt_dims`) so large windows
    /// render at native sharpness. The logical scene stays 480×272:
    /// every camera maps logical units onto the full RT, so only
    /// rasterization resolution changes — never layout or coordinates
    /// (Phase 6 letterbox architecture, resolution bug fix).
    pub fn resize(&mut self, w: u32, h: u32) {
        self.width = (w.max(1)) as f32;
        self.height = (h.max(1)) as f32;
        let fit = crate::viewport::fit(self.width, self.height);
        let s = fit.scale.clamp(1.0, MAX_RT_SCALE);
        if (s - self.rt_scale).abs() > 0.01 {
            let ((sw, sh), (rw, rh)) = rt_dims(s);
            self.scene_rt = render_target(sw, sh);
            self.rt = render_target(rw, rh);
            self.refl_cam.render_target = Some(self.rt.clone());
            self.rt_scale = s;
            // The water/text-clip shaders' px space is the SCENE RT's —
            // never the (possibly half-resolution) reflection RT's.
            self.rt_px = (sw, sh);
        }
        // Backdrop/tile textures must follow the RT resolution too: the
        // water shader samples the backdrop photo by normalized uv, so a
        // 480×272 bake stretched over a 6× RT reads as heavy blur (the
        // reported fullscreen background blur). Queue a re-bake at the
        // ceil of the fit scale (debounced by the main loop — the
        // re-bake decodes 16 tile JPEGs + up to 2 backdrop crops, so it
        // must not run per resize event).
        let bucket = (fit.scale.ceil() as u32).clamp(1, MAX_BAKE_SCALE);
        if bucket != self.bake_bucket {
            self.pending_bucket = Some(bucket);
        }
    }

    /// True while a backdrop re-bake is queued.
    pub fn has_pending_bake(&self) -> bool {
        self.pending_bucket.is_some()
    }

    /// Apply a queued backdrop/tile re-bake (see `resize`). Re-bakes the
    /// 16 tile textures (the grid shows them together) and ONLY the live
    /// backdrop crops — the visible entry plus the crossfade target when
    /// a fade is in flight (MEMORY_PERF_PLAN item 2: the old code
    /// re-baked all 16 backdrops on every debounced resize). Rebuilds
    /// the visible backdrop texture at the new resolution; an in-flight
    /// crossfade re-uploads its target on the next frame.
    pub async fn apply_pending_bake(&mut self) {
        let Some(b) = self.pending_bucket.take() else {
            return;
        };
        self.tile_tex = bake_tiles(b).await;
        self.bake_bucket = b;
        // Re-bake the visible crop from source at the new bucket (the
        // Daytime → bg_day.png mapping lives in `bake_crop`).
        let crop = self.bake_crop(self.cur_entry);
        let (bw, bh) = self.bake_dims();
        self.backdrop = Texture2D::from_rgba8(bw as u16, bh as u16, &crop.rgba);
        self.bake_cache.set_visible(crop);
        // Re-bake the crossfade target too when a fade is live (its GPU
        // slot must follow the new resolution — the GPU path never
        // re-uploads per frame). With no fade, slot B mirrors slot A
        // (uMix = 0 ⇒ the shader's mix is exactly A).
        if let Some(te) = self.bake_cache.target_entry() {
            let crop = self.bake_crop(te);
            self.backdrop_b = Texture2D::from_rgba8(bw as u16, bh as u16, &crop.rgba);
            self.bake_cache.set_target(crop);
        } else {
            self.backdrop_b = self.backdrop.clone();
        }
    }

    /// Set the visible backdrop photo to `entry` without a crossfade
    /// (interactive boot: the time-of-day channel opens on its own photo,
    /// like the web shell's boot screen — not the pinned Daytime bake).
    /// Bakes the entry on demand (item 2); the cache's ≤2-entry policy
    /// evicts the previous visible crop.
    pub async fn set_backdrop_entry(&mut self, entry: Entry) {
        self.cur_entry = entry;
        let crop = self.bake_crop(entry);
        let (bw, bh) = self.bake_dims();
        self.backdrop = Texture2D::from_rgba8(bw as u16, bh as u16, &crop.rgba);
        // No crossfade: slot B mirrors the new visible texture.
        self.backdrop_b = self.backdrop.clone();
        self.bake_cache.set_visible(crop);
    }

    /// Crossfade the backdrop photo to `entry`'s at mix `p` (0 = current,
    /// 1 = target). GPU mix (MEMORY_PERF_PLAN item 2, root cause R4):
    /// both crops live as textures — A = `backdrop` (the draw texture),
    /// B = `backdrop_b` (the `uBackB` sampler) — and the water shader
    /// blends them by `uMix = p`. No per-frame CPU blend, no per-frame
    /// upload (the old path allocated a fresh full-size buffer every
    /// frame: ~2.5 GB churn per channel switch at fullscreen bucket 4).
    /// Both crops are baked on demand into the ≤2-entry cache — the
    /// visible entry and the fade target; at `p >= 1` the target is
    /// promoted (texture handle clone, no re-upload) and the outgoing
    /// entry evicted. Rounding note: the old CPU blend quantized the mix
    /// to u8 per pixel before the water shader sampled it; the GPU mix
    /// blends the two u8 textures in f32 and quantizes once at the
    /// render-target write — see the `xfade25/50/75` shot gate for the
    /// measured difference (±1 LSB on boundary pixels at most).
    pub fn set_backdrop_mix(&mut self, from: Entry, to: Entry, p: f32) {
        if p <= 0.0 {
            return;
        }
        let (bw, bh) = self.bake_dims();
        // Reconcile the visible slot: the fade's `from` must be the
        // visible backdrop. Normally it already is; a new fade started
        // before the previous one completed promotes the live target
        // (no re-bake, no re-upload), anything else bakes fresh.
        if self.bake_cache.visible_key() != Some(from.bg_key()) {
            if self.bake_cache.target_entry() == Some(from) {
                self.bake_cache.promote_target();
                self.backdrop = self.backdrop_b.clone();
            } else {
                let crop = self.bake_crop(from);
                self.backdrop = Texture2D::from_rgba8(bw as u16, bh as u16, &crop.rgba);
                self.bake_cache.set_visible(crop);
            }
            self.cur_entry = from;
        }
        // Bake the fade target on the first frame that needs it (the
        // cache evicts the outgoing entry at completion — ≤2 live).
        if self.bake_cache.target_key() != Some(to.bg_key()) {
            let crop = self.bake_crop(to);
            self.backdrop_b = Texture2D::from_rgba8(bw as u16, bh as u16, &crop.rgba);
            self.bake_cache.set_target(crop);
        }
        self.fade_mix = p;
        if p >= 1.0 {
            // Fade complete: promote B to the visible slot (handle
            // clone — no re-upload), evict A, mirror B again.
            self.bake_cache.promote_target();
            self.backdrop = self.backdrop_b.clone();
            self.backdrop_b = self.backdrop.clone();
            self.fade_mix = 0.0;
            self.cur_entry = to;
        }
    }

    /// The water material for this frame (MEMORY_PERF_PLAN item 2): the
    /// crossfade program while a fade runs, the untouched baseline
    /// otherwise. Called per use — the borrow must not outlive a
    /// `&mut self` section.
    fn water_material(&self) -> &Material {
        if self.fade_mix > 0.0 {
            &self.water_mat_xfade
        } else {
            &self.water_mat
        }
    }

    /// Start a frame: render the scene into the 480×272 RT.
    pub fn begin_scene(&mut self) {
        let rt = Some(self.scene_rt.clone());
        self.ndc_cam.render_target = rt.clone();
        self.card_cam.render_target = rt.clone();
        self.grid_cam.render_target = rt;
        set_camera(&self.ndc_cam);
        clear_background(BG_BASE);
    }

    /// Draw the now-playing layer (reflection + water + cards) into the
    /// scene RT. `dim` is the grid-open dim factor 0..1: the card
    /// ELEMENTS scale to `np_dim::SCALE` about the viewport center and
    /// fade to `np_dim::OPACITY` (UI_SPEC §1); the water/backdrop layer
    /// and the card reflections composited into it never dim (production
    /// keeps them in the separate backdrop canvas layer). `artwork` is
    /// the on-demand art map (id → bytes) drained by `AppCore::poll` —
    /// ids it lacks draw the placeholder cover (MEMORY_PERF_PLAN item 1).
    pub fn draw_np(
        &mut self,
        scene: &Scene,
        queue: &[crate::appcore::QueueEntry],
        artwork: &crate::appcore::ArtworkMap,
        entry: Entry,
        t: f32,
        dim: f32,
    ) {
        // Production semantics (scene3d.ts: uW/uH = canvas px): the water
        // parameters live in render-target pixel space, so waves,
        // displacement and the 3–5 px reflection blur stay constant on
        // screen at any window size (the reference behaves the same at
        // its canvas size). At rt_scale 1 this is exactly the 480×272
        // baseline.
        //
        // Two water materials (item 2): the untouched baseline program
        // for non-fade frames — byte-identical to the frozen baselines
        // on every backend — and the crossfade program while a fade
        // runs (its extra sampler/mix shifts llvmpipe codegen by ±1 LSB
        // even at uMix = 0; see the shaders.rs section doc). `wm` is
        // re-derived for the draw below: the borrow must not outlive
        // this uniform block (the reflection pass takes &mut self).
        let wm = self.water_material();
        let (pw, ph) = self.rt_px;
        wm.set_uniform("uW", pw as f32);
        wm.set_uniform("uH", ph as f32);
        wm.set_uniform("uWaterY", ph as f32 * WATERLINE_Y);
        wm.set_uniform("uT", t);
        wm.set_uniform("uAmpNear", water::AMP_NEAR);
        wm.set_uniform("uAmpFar", water::AMP_FAR);
        wm.set_uniform("uCompress", water::COMPRESS);
        wm.set_uniform("uFreqGrow", water::FREQ_GROW);
        wm.set_uniform("uOpacNear", water::OPACITY_NEAR);
        wm.set_uniform("uOpacFar", water::OPACITY_FAR);
        wm.set_uniform("uNormalNear", water::NORMAL_NEAR);
        wm.set_uniform("uNormalFar", water::NORMAL_FAR);
        wm.set_uniform("uSpecPow", water::SPEC_POW);
        wm.set_uniform("uSpecAmp", water::SPEC_AMP);
        wm.set_uniform("uBlurNear", water::BLUR_NEAR);
        wm.set_uniform("uBlurFar", water::BLUR_FAR);
        let waves: Vec4Array6 = water::WAVES.map(|w| vec4(w[0], w[1], w[2], w[3]));
        wm.set_uniform_array("uWaves", &waves[..]);
        wm.set_texture("uCards", self.rt.texture.clone());
        // Crossfade material only: slot B + mix factor. `fade_mix > 0`
        // guarantees `backdrop_b` holds the fade target (baked by
        // `set_backdrop_mix` on the fade's first frame).
        if self.fade_mix > 0.0 {
            wm.set_uniform("uMix", self.fade_mix);
            wm.set_texture("uBackB", self.backdrop_b.clone());
        }

        // 1. Reflection pass into the reflection RT (never dimmed).
        set_camera(&self.refl_cam);
        gl_use_material(&self.clear_mat);
        draw_mesh(&fullscreen_quad(None));
        gl_use_material(&self.card_mat);
        for st in scene.draw_order() {
            let f = refl_frame(&self.refl_cam, st);
            let alpha = (st.cur.opacity * 255.0) as u8;
            let cover = self.cover_for(st.id, queue, artwork, entry);
            draw_mesh(&quad_mesh(f, alpha, &cover));
        }

        // 2. Water + backdrop fullscreen quad into the scene RT.
        //    Re-derive the material: uniforms above and this draw must
        //    use the SAME material (item 2 — a mismatched pair runs the
        //    wrong program with zeroed uniforms).
        set_camera(&self.ndc_cam);
        gl_use_material(self.water_material());
        draw_mesh(&fullscreen_quad(Some(&self.backdrop)));

        // 3. Card pass: shadow then card, far-first (painter's order),
        //    with the grid-open dim applied to the elements.
        let scale = 1.0 + (np_dim::SCALE - 1.0) * dim;
        let opac = 1.0 + (np_dim::OPACITY - 1.0) * dim;
        let anchor = self.card_cam.world_at_screen(0.5, 0.5);
        set_camera(&self.card_cam);
        gl_use_material(&self.card_mat);
        for st in scene.draw_order() {
            let alpha = (st.cur.opacity * opac * 255.0) as u8;
            if alpha == 0 {
                continue;
            }
            let sh = dim_frame(
                &shadow_frame(&self.card_cam, st),
                anchor,
                self.card_cam.aspect,
                scale,
            );
            draw_mesh(&quad_mesh(sh, alpha, &self.shadow));
            let f = dim_frame(
                &card_frame(&self.card_cam, st),
                anchor,
                self.card_cam.aspect,
                scale,
            );
            let cover = self.cover_for(st.id, queue, artwork, entry);
            draw_mesh(&quad_mesh(f, alpha, &cover));
        }
    }

    /// The card's cover texture: the file's embedded album art (decoded,
    /// downscaled to ≤[`COVER_MAX_EDGE`] px, and cached per track id on
    /// first draw), or the synthesized placeholder when the art has not
    /// arrived yet (the on-demand fetch is in flight), the file carries
    /// none, or the bytes are undecodable — web parity: NowPlaying falls
    /// back to its placeholder card for tracks without embedded art.
    ///
    /// Every hit touches the LRU. Because live cards are drawn every frame,
    /// their ids are always MRU and can never be evicted — that is why no
    /// separate "live set" guard is needed here, unlike the web's
    /// `evictTextures` (which skips pairs still mapped by a live card).
    fn cover_for(
        &mut self,
        st_id: usize,
        queue: &[crate::appcore::QueueEntry],
        artwork: &crate::appcore::ArtworkMap,
        entry: Entry,
    ) -> Texture2D {
        if let Some(q) = queue.get(st_id) {
            if let Some(bytes) = artwork.get(&q.id).map(|a| a.as_ref()) {
                if !bytes.is_empty() {
                    if let Some(tex) = self.cover_cache.get(&q.id) {
                        self.cover_lru.touch(q.id);
                        return tex.clone();
                    }
                    if let Some(tex) = decode_cover(bytes) {
                        if let Some(evicted) = self.cover_lru.insert(q.id) {
                            self.cover_cache.remove(&evicted);
                        }
                        self.cover_cache.insert(q.id, tex.clone());
                        return tex;
                    }
                    // Undecodable bytes: fall through to the placeholder.
                }
            }
        }
        self.placeholder_for(entry)
    }

    /// The entry's synthesized placeholder texture (cached per entry).
    fn placeholder_for(&mut self, entry: Entry) -> Texture2D {
        if let Some(t) = self.placeholder_cache.get(&entry) {
            return t.clone();
        }
        let t = crate::placeholder::synthesize(entry);
        self.placeholder_cache.insert(entry, t.clone());
        t
    }

    /// Dark scrim between the dimmed now-playing and the grid.
    pub fn draw_scrim(&mut self, alpha: f32) {
        if alpha <= 0.003 {
            return;
        }
        self.scrim_mat
            .set_uniform("uColor", vec4(0.0, 0.0, 0.0, alpha));
        set_camera(&self.ndc_cam);
        gl_use_material(&self.scrim_mat);
        draw_mesh(&fullscreen_quad(None));
    }

    /// The channel grid: glow, tiles, floor reflections, name, caption
    /// chips — all into the scene RT (UI_SPEC §1 layer order: scrim →
    /// grid → name → furniture).
    /// `hover`/`pressed` are caption-chip group indices (0 = Back,
    /// 1 = Select) from the pointer state.
    pub fn draw_grid(
        &mut self,
        ch: &ChannelState,
        now: f64,
        hover: Option<usize>,
        pressed: Option<usize>,
        show_chips: bool,
    ) {
        let aspect = CANVAS_W / CANVAS_H;
        let tiles = ch.tiles(now, aspect);
        set_camera(&self.grid_cam);
        // Glow pass (behind the tiles): far first, like the tiles.
        gl_use_material(&self.glow_mat);
        for g in &tiles {
            self.draw_tile_glow(g);
        }
        // Tile pass.
        gl_use_material(&self.tile_mat);
        for g in &tiles {
            self.draw_tile(g, false);
        }
        // Floor reflections of the bottom row (styles.css `.tile-reflect`
        // hangs below the card; the cards never overlap them).
        for g in &tiles {
            if g.reflect {
                self.draw_tile(g, true);
            }
        }
        // Channel name + reflection (z above the grid, `.carousel-name`
        // z 40), then the caption chips (furniture, z 60).
        self.draw_name(ch, now);
        if show_chips {
            self.draw_chips(hover, pressed);
        }
    }

    fn draw_tile(&mut self, g: &TileGeom, reflect: bool) {
        let Some(tex) = self.tile_tex.get(&g.entry) else {
            return;
        };
        let (w_px, h_px) = (g.hx * 2.0 * CANVAS_H, g.hy * 2.0 * CANVAS_H);
        // The CSS border-radius scales with the card's transform scale.
        let radius = cb::TILE_RADIUS * CANVAS_H * (g.hy * 2.0 / cb::CARD_H);
        self.tile_mat.set_uniform("uCardSize", vec2(w_px, h_px));
        self.tile_mat.set_uniform("uRadius", radius);
        // CSS `border: 2px` is fixed in window px: divide by the RT
        // supersampling factor so the border keeps its PWA width on large
        // windows instead of scaling with the scene (see `fixed_px`). The
        // shader's AA band scales with uBorderW, so the line stays crisp.
        self.tile_mat
            .set_uniform("uBorderW", fixed_px(cb::BORDER_W, self.rt_scale));
        self.tile_mat.set_uniform(
            "uBorderA",
            if g.selected {
                cb::SEL_BORDER_ALPHA
            } else {
                cb::BORDER_ALPHA
            },
        );
        self.tile_mat
            .set_uniform("uReflect", if reflect { 1.0f32 } else { 0.0f32 });
        self.tile_mat.set_uniform("uReflA", cb::REFL_OPACITY);
        self.tile_mat.set_uniform("uReflMaskTop", cb::REFL_MASK_TOP);
        self.tile_mat.set_uniform("uReflMaskEnd", cb::REFL_MASK_END);
        let alpha = (g.opacity * 255.0) as u8;
        let f = if reflect {
            refl_tile_frame(g)
        } else {
            tile_frame(g)
        };
        draw_mesh(&quad_mesh(f, alpha, tex));
    }

    fn draw_tile_glow(&mut self, g: &TileGeom) {
        // Unselected: `0 0 8px 1px rgba(255,255,255,.35)`. Selected adds
        // `0 0 10px 2px .85` and `0 0 34px 8px tileGlow .55` (additive
        // passes, drawn big-first so the tighter glow lands on top).
        let passes: [(f32, f32, f32); 3] = if g.selected {
            [
                (
                    cb::SEL_GLOW2_BLUR,
                    cb::SEL_GLOW2_SPREAD,
                    cb::SEL_GLOW2_ALPHA,
                ),
                (cb::SEL_GLOW_BLUR, cb::SEL_GLOW_SPREAD, cb::SEL_GLOW_ALPHA),
                (cb::GLOW_BLUR, cb::GLOW_SPREAD, cb::GLOW_ALPHA),
            ]
        } else {
            [
                (cb::GLOW_BLUR, cb::GLOW_SPREAD, cb::GLOW_ALPHA),
                (0.0, 0.0, 0.0),
                (0.0, 0.0, 0.0),
            ]
        };
        for &(blur, spread, a) in &passes {
            if a <= 0.0 {
                continue;
            }
            // Box-shadow blur/spread are fixed in window px (like the
            // border): scale by 1/rt_scale so the halo keeps its PWA size
            // on large windows instead of inflating with the scene.
            let blur = fixed_px(blur, self.rt_scale);
            let spread = fixed_px(spread, self.rt_scale);
            let f = glow_frame(g, blur, spread);
            let (w_px, h_px) = (g.hx * 2.0 * CANVAS_H, g.hy * 2.0 * CANVAS_H);
            let radius = cb::TILE_RADIUS * CANVAS_H * (g.hy * 2.0 / cb::CARD_H);
            self.glow_mat.set_uniform("uCardSize", vec2(w_px, h_px));
            self.glow_mat.set_uniform(
                "uQuadSize",
                vec2(f.hx * 2.0 * CANVAS_H, f.hy * 2.0 * CANVAS_H),
            );
            self.glow_mat.set_uniform("uRadius", radius);
            self.glow_mat.set_uniform("uSpread", spread);
            self.glow_mat.set_uniform("uBlur", blur);
            self.glow_mat.set_uniform("uColorA", a);
            draw_mesh(&quad_mesh(f, (g.opacity * 255.0) as u8, &self.shadow));
        }
    }

    /// Channel name: centered under the bottom row (`type.title`, white,
    /// shadow, floor reflection at 0.25), fadeUp on selection change.
    fn draw_name(&mut self, ch: &ChannelState, now: f64) {
        let alpha = ch.name_alpha(now) * ch.grid_vis(now);
        if alpha <= 0.01 {
            return;
        }
        let size = type_::TITLE_SIZE_H * CANVAS_H;
        let name = ch.selected_entry().name();
        // CSS: `bottom: (bottomVh − 8)dvh` for the text box bottom; the
        // box top is the draw origin. fadeUp: the box starts 1.2dvh BELOW
        // its final bottom and rises into place (translateY(+1.2dvh) → 0;
        // +y is down), same direction as the np-text fadeUp below.
        let bottom_vh = (1.0 - cb::CENTER_Y) - (2.0 * cb::CARD_H + cb::ROW_GAP) / 2.0;
        let name_bottom_vh = bottom_vh - 8.0 / 100.0;
        let rise = ch.name_rise(now);
        let box_bottom = (1.0 - name_bottom_vh + rise) * CANVAS_H;
        let name_w = self.measured_width(FontId::Name, size, name);
        let x = (CANVAS_W - name_w) / 2.0;
        let y = box_bottom - size * 1.2;
        let cam = self.text_cam(0.0, CANVAS_H);
        set_camera(&cam);
        // Text uses macroquad's built-in material: the tile/glow custom
        // materials from the grid passes must be released first (their
        // SDF masks would otherwise clip the glyph quads).
        gl_use_default_material();
        // text-shadow `0 1px 3px rgba(0,0,0,.85)` — one offset dark pass
        // under the white pass (no blur: documented PoC approximation).
        self.draw_text(&self.name_font, size, name, x, y + 1.0, 0.85, BLACK);
        self.draw_text(&self.name_font, size, name, x, y, alpha, WHITE);
        // Floor reflection: mirrored copy below the box bottom, opacity
        // 0.25 (styles.css `.carousel-name-reflect`; the mask fade is a
        // documented approximation — constant alpha). The flip camera
        // needs a 1:1 negative-height rect anchored at 2·axis
        // (`screen(y) = 2·axis − y`); with `axis − CANVAS_H` as the
        // height the axis drifts and the copy lands nowhere near the
        // name (same fix as the splash logo, draw_splash_logo).
        let refl = self.text_cam(2.0 * box_bottom, 2.0 * box_bottom - CANVAS_H);
        set_camera(&refl);
        self.draw_text(
            &self.name_font,
            size,
            name,
            x,
            y,
            alpha * cb::NAME_REFL_OPACITY,
            WHITE,
        );
    }

    /// Caption chips bottom-left: `[Esc] Back  [Enter] Select`
    /// (controls.ts carousel, styles.css `.captions`/`.cap-key`). Chips
    /// are real buttons: hover bg .28, pressed bg .34 (`.cap-btn:hover`
    /// / `:active .cap-key`).
    fn draw_chips(&mut self, hover: Option<usize>, pressed: Option<usize>) {
        let size = type_::CAPTION_SIZE_H * CANVAS_H;
        let pad_x = caption::PAD_X * CANVAS_W;
        let pad_y = caption::PAD_Y * CANVAS_H;
        let groups = self.chip_layout();
        let cam = self.text_cam(0.0, CANVAS_H);
        set_camera(&cam);
        gl_use_default_material();
        for (i, &(x, y_top, _w, h, key_w)) in groups.iter().enumerate() {
            let _ = _w;
            let key = ["Esc", "Enter"][i];
            let desc = ["Back", "Select"][i];
            let bg_a = if pressed == Some(i) {
                caption::ACTIVE_ALPHA
            } else if hover == Some(i) {
                caption::HOVER_ALPHA
            } else {
                caption::BG_ALPHA
            };
            // Chip box (radius .7vmin ≈ 1.9px at this size: drawn as a
            // plain rect, documented approximation). Border: CSS 1px is
            // fixed in window px → fixed_px keeps the PWA hairline.
            draw_key_box(x, y_top, key_w, h, bg_a, fixed_px(1.0, self.rt_scale));
            self.draw_text(
                &self.name_font,
                size,
                key,
                x + pad_x,
                chip_key_baseline(y_top, pad_y, size),
                1.0,
                WHITE,
            );
            self.draw_text(
                &self.caption_font,
                size,
                desc,
                x + key_w + caption::GAP_KEY * CANVAS_W,
                chip_desc_baseline(y_top, h, size),
                1.0,
                caption_color(),
            );
        }
    }

    /// Chip geometry: per group `(x, y_top, group_w, box_h, key_box_w)`.
    /// Shared by `draw_chips` and `chip_rects` so hit-testing matches
    /// what is drawn.
    fn chip_layout(&mut self) -> [(f32, f32, f32, f32, f32); 2] {
        let size = type_::CAPTION_SIZE_H * CANVAS_H;
        let km0 = self.measured_width(FontId::Name, size, "Esc");
        let dm0 = self.measured_width(FontId::Caption, size, "Back");
        let km1 = self.measured_width(FontId::Name, size, "Enter");
        let dm1 = self.measured_width(FontId::Caption, size, "Select");
        chip_layout_from(km0, dm0, km1, dm1)
    }

    /// Camera whose world space is the logical px band `[y0, y1]`
    /// (y-down), rendered into the scene RT. `y0 > y1` mirrors vertically
    /// (the name floor reflection).
    fn text_cam(&self, y0: f32, y1: f32) -> Camera2D {
        let mut cam = Camera2D::from_display_rect(Rect::new(0.0, y0, CANVAS_W, y1 - y0));
        cam.render_target = Some(self.scene_rt.clone());
        cam
    }

    /// Rasterize-and-scale text draw: glyphs bake at `FONT_RASTER` px and
    /// scale to `size` for crisp small type. `alpha` multiplies `color`.
    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &self,
        font: &Font,
        size: f32,
        text: &str,
        x: f32,
        y: f32,
        alpha: f32,
        color: Color,
    ) {
        let mut c = color;
        c.a *= alpha;
        // Rasterize glyphs at their on-RT pixel size (`size × rt_scale`)
        // so the atlas→RT sampling is 1:1 — the Phase 7 sharpness fix.
        // The old policy (fixed 96 px × rt_scale) over-rasterized up to
        // 6×; macroquad's glyph atlas has no mipmaps and samples with
        // bilinear, so the undersample read as blur (and the oversized
        // glyphs churned the 2048-px atlas with flushes). The on-screen
        // size (and the logical metrics from `measure`) are unchanged:
        // `font_scale` maps the raster back to `size`.
        let raster = raster_px(size, self.rt_scale);
        draw_text_ex(
            text,
            x,
            y,
            TextParams {
                font: Some(font),
                font_size: raster,
                font_scale: size / raster as f32,
                font_scale_aspect: 1.0,
                rotation: 0.0,
                color: c,
            },
        );
    }

    fn measure(&self, font: &Font, size: f32, text: &str) -> TextDimensions {
        let raster = raster_px(size, self.rt_scale);
        measure_text(text, Some(font), raster, size / raster as f32)
    }

    /// Cached width (logical px) of a **static** label — the chip /
    /// furniture measurement path of perf plan item 6. Repeated
    /// (label, font, raster, size) requests hit
    /// [`Renderer::text_widths`] and never re-enter `measure_text`;
    /// see the field's doc for the boundedness argument (no eviction).
    /// Labels must be `'static` — the whole cached vocabulary is:
    /// literals, consts, chip fields, entry names. Dynamic labels
    /// (track titles, marquee lines) keep using [`Renderer::measure`].
    fn measured_width(&mut self, font_id: FontId, size: f32, text: &'static str) -> f32 {
        let raster = raster_px(size, self.rt_scale);
        let font = font_id.resolve(&self.name_font, &self.caption_font, &self.body_font);
        measure_cached(
            &mut self.text_widths,
            MeasureKey {
                font: font_id,
                raster,
                size,
                text,
            },
            || measure_text(text, Some(font), raster, size / raster as f32).width,
        )
    }

    /// Blit the 480×272 scene RT into the window at the letterboxed
    /// viewport rect (bars stay the cleared background color).
    pub fn blit(&mut self, fit: crate::viewport::Fit) {
        self.blit_mat
            .set_uniform("uFlipY", if metal_active() { 1.0f32 } else { 0.0f32 });
        // Window px → NDC (fit.y measured from the top; NDC y is up).
        let x0 = 2.0 * fit.x / self.width - 1.0;
        let x1 = 2.0 * (fit.x + fit.w) / self.width - 1.0;
        let y1 = 1.0 - 2.0 * fit.y / self.height;
        let y0 = 1.0 - 2.0 * (fit.y + fit.h) / self.height;
        set_camera(&NdcCamera {
            render_target: None,
        });
        gl_use_material(&self.blit_mat);
        draw_mesh(&rect_quad(x0, y0, x1, y1, &self.scene_rt.texture));
        set_default_camera();
    }

    /// Hit-test a logical screen point (480×272 px, y down) against the
    /// now-playing card planes, near-first (reverse painter's order).
    /// Returns the card id (for `Scene::click`).
    pub fn hit_test_np(&self, scene: &Scene, px: f32, py: f32) -> Option<usize> {
        let m = self.card_cam.matrix();
        for st in scene.draw_order().iter().rev() {
            let f = card_frame(&self.card_cam, st);
            let corners = quad_corners(&f);
            let project = |p: &Vec3| -> Vec2 {
                let clip = m * vec4(p.x, p.y, p.z, 1.0);
                vec2(
                    (clip.x / clip.w * 0.5 + 0.5) * CANVAS_W,
                    (1.0 - (clip.y / clip.w * 0.5 + 0.5)) * CANVAS_H,
                )
            };
            let proj = [
                project(&corners[0]),
                project(&corners[1]),
                project(&corners[2]),
                project(&corners[3]),
            ];
            if point_in_quad(px, py, &proj) {
                return Some(st.id);
            }
        }
        None
    }

    /// Raycast a logical screen point (480×272 px, y down) onto the tile
    /// planes, front-most first. Returns the grid cell index.
    pub fn hit_test_grid(&self, ch: &ChannelState, now: f64, px: f32, py: f32) -> Option<usize> {
        let aspect = CANVAS_W / CANVAS_H;
        let m = self.grid_cam.matrix();
        let tiles = ch.tiles(now, aspect);
        // Near-first: reverse painter's order.
        for g in tiles.iter().rev() {
            if g.opacity <= 0.05 {
                continue;
            }
            let f = tile_frame(g);
            let corners = quad_corners(&f);
            let project = |p: &Vec3| -> Vec2 {
                let clip = m * vec4(p.x, p.y, p.z, 1.0);
                vec2(
                    (clip.x / clip.w * 0.5 + 0.5) * CANVAS_W,
                    (1.0 - (clip.y / clip.w * 0.5 + 0.5)) * CANVAS_H,
                )
            };
            let proj = [
                project(&corners[0]),
                project(&corners[1]),
                project(&corners[2]),
                project(&corners[3]),
            ];
            if point_in_quad(px, py, &proj) {
                if let Some(i) = ch.grid.iter().position(|c| c.entry == g.entry) {
                    return Some(i);
                }
            }
        }
        None
    }

    /// Projected rect (logical px) of a caption chip group, for click
    /// handling: (x, y, w, h) of the Back and Select groups.
    pub fn chip_rects(&mut self) -> [(f32, f32, f32, f32); 2] {
        let l = self.chip_layout();
        [
            (l[0].0, l[0].1, l[0].2, l[0].3),
            (l[1].0, l[1].1, l[1].2, l[1].3),
        ]
    }

    // ---- now-playing furniture (Phase 8) ---------------------------------

    /// The now-playing screen furniture (PSP `MainView`): text block
    /// (title + rule + artist/album + floor reflection), dot grid and
    /// play tag — drawn into the scene RT above the cards (production
    /// z-order: `.np-text` z 20 above the stack, below the menu scrim).
    /// `dim` is the grid-open dim factor: the whole furniture layer
    /// scales about the viewport center and fades with the cards
    /// (styles.css `.nowplaying.dim` applies to the whole layer).
    #[allow(clippy::too_many_arguments)] // furniture pass: one param per web furniture input
    pub fn draw_np_furniture(
        &mut self,
        view: &NpView,
        pos: usize,
        queue: &[crate::appcore::QueueEntry],
        membership: Option<[bool; crate::appcore::N_CHANNELS]>,
        channel_hue: Option<usize>,
        dim: f32,
        now: f64,
    ) {
        let scale = 1.0 + (np_dim::SCALE - 1.0) * dim;
        let dim_a = 1.0 + (np_dim::OPACITY - 1.0) * dim;
        let cx = CANVAS_W / 2.0;
        let cy = CANVAS_H / 2.0;
        let scale_pt = |x: f32, y: f32| (cx + (x - cx) * scale, cy + (y - cy) * scale);

        // ---- playing tag (`.np-playing-tag`) -----------------------------
        // `▶` at the clock's margins, mirrored to the left edge, `type.body`
        // in `color.textSecondary`; only while playing (NowPlaying.tsx).
        if view.playing {
            let size = type_::BODY_SIZE_H * CANVAS_H;
            let (x, y) = scale_pt(
                clk::RIGHT_MARGIN * CANVAS_W,
                clk::TOP_MARGIN * CANVAS_H + size,
            );
            self.draw_text(&self.body_font, size, "▶", x, y, dim_a, caption_color());
        }

        // ---- text block (`.np-text`) ------------------------------------
        // Layout is computed in unscaled logical px (the dim transform is
        // a pure scale about the viewport center, applied to the points).
        // Phase 9: the queue is the real, channel-filtered library slice
        // (or the deterministic fallback queue in shot mode).
        let track = match queue.get(pos % queue.len().max(1)) {
            Some(t) => t,
            None => return,
        };
        let s_t = type_::NP_TITLE_SIZE_H * CANVAS_H;
        let s_b = type_::NP_BODY_SIZE_H * CANVAS_H;
        // Web parity (NowPlaying.tsx): the second line is artist/album
        // filtered for truthiness, joined with " / " — an all-empty
        // metadata pair renders no second line at all.
        let second = [track.artist.as_str(), track.album.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" / ");
        // Shrink-to-fit box (widest line, max 44dvw — styles.css
        // `.np-text`), the container both marquee lines are measured
        // against.
        let max_w = np_text::MAX_W * CANVAS_W;
        let title_full = self.measure(&self.name_font, s_t, &track.title);
        let second_full = self.measure(&self.body_font, s_b, &second);
        let box_w = marquee::container_w(title_full.width, second_full.width);
        // Marquee (UI_SPEC §2, styles.css `.marquee` + NowPlaying.tsx
        // `Marquee`): a line wider than the box scrolls left, duration
        // 1.5 s + px·0.01 s per cycle with 12% pauses at both ends; a
        // line that fits stays static with the ellipsis path. All lines
        // share the phase origin (`view.text_origin` — the web pins
        // every animation to one DocumentTimeline at the `.np-text`
        // remount), so the reflection copies scroll in lockstep.
        let origin = view.text_origin();
        let title_run = marquee::runs(title_full.width, box_w);
        let title_off = if title_run {
            marquee::scroll_offset_ms(marquee::scroll_px(title_full.width, box_w), now - origin)
        } else {
            0.0
        };
        let title = if title_run {
            track.title.clone()
        } else {
            self.truncate_ellipsis(&self.name_font, s_t, &track.title, max_w)
        };
        let title_w = if title_run {
            title_full.width
        } else {
            self.measure(&self.name_font, s_t, &title).width
        };
        let second_run = !second.is_empty() && marquee::runs(second_full.width, box_w);
        let second_off = if second_run {
            marquee::scroll_offset_ms(marquee::scroll_px(second_full.width, box_w), now - origin)
        } else {
            0.0
        };
        let second = if second_run {
            second
        } else {
            self.truncate_ellipsis(&self.body_font, s_b, &second, max_w)
        };
        let second_w = if second_run {
            second_full.width
        } else {
            self.measure(&self.body_font, s_b, &second).width
        };
        self.last_marquee = [
            (
                title_off,
                if title_run {
                    marquee::scroll_px(title_full.width, box_w)
                } else {
                    0.0
                },
            ),
            (
                second_off,
                if second_run {
                    marquee::scroll_px(second_full.width, box_w)
                } else {
                    0.0
                },
            ),
        ];
        let l = np_text_layout_from(box_w, s_t, s_b);
        let fade = ease_out(view.text_fade(now));
        let rise = (1.0 - fade) * 0.012 * CANVAS_H;
        let a = fade * dim_a;
        if a > 0.003 {
            let s_t = s_t * scale;
            let s_b = s_b * scale;
            // Alignment at rest (styles.css `.np-text { text-align:
            // right }`): a line that FITS is right-aligned; a line that
            // overflows is laid out from the inline-start edge instead
            // (the overflow goes RIGHT — verified in Chromium: a
            // right-aligned overflowing nowrap span sits at the
            // container's left edge), so the marquee line rests at the
            // box's left edge and scrolls left; at full scroll its last
            // characters land flush at the right margin (the +8 px
            // breathing room of `--marquee-px`).
            let (t_x, t_y) = if title_run {
                scale_pt(l.box_x - title_off, l.title_y)
            } else {
                scale_pt(l.box_x + (l.box_w - title_w), l.title_y)
            };
            let (s_x, s_y) = if second_run {
                scale_pt(l.box_x - second_off, l.second_y)
            } else {
                scale_pt(l.box_x + (l.box_w - second_w), l.second_y)
            };
            let cam = self.text_cam(0.0, CANVAS_H);
            set_camera(&cam);
            gl_use_material(&self.text_clip_mat);
            // Clip rect: the box across the full RT height, in RT
            // pixels (top-left origin), scaled by the dim transform.
            // Horizontal-only clip in practice (the scroll is
            // horizontal; the CSS line-box vertical clip is a sub-pixel
            // no-op for these fonts — documented approximation).
            let (clip_x, clip_y) = scale_pt(l.box_x, 0.0);
            let (_, clip_y1) = scale_pt(l.box_x, CANVAS_H);
            let s = self.rt_scale;
            self.text_clip_mat.set_uniform(
                "uClip",
                vec4(
                    clip_x * s,
                    clip_y * s,
                    l.box_w * scale * s,
                    (clip_y1 - clip_y) * s,
                ),
            );
            self.text_clip_mat.set_uniform("uH", self.rt_px.1 as f32);
            // text-shadow `0 1px 8px rgba(0,0,0,.8)`: one offset dark
            // pass (documented approximation, same as name/clock).
            self.draw_text(
                &self.name_font,
                s_t,
                &title,
                t_x,
                t_y + rise + 1.0,
                a * np_text::SHADOW_A,
                BLACK,
            );
            self.draw_text(&self.name_font, s_t, &title, t_x, t_y + rise, a, WHITE);
            // Rule: 1px `color.rule`, box width (inside the clip box —
            // the clip material is a no-op here).
            let (r_x, r_y) = scale_pt(l.box_x, l.rule_y);
            draw_rectangle(r_x, r_y, l.box_w * scale, 1.0, caption_rule());
            if !second.is_empty() {
                self.draw_text(
                    &self.body_font,
                    s_b,
                    &second,
                    s_x,
                    s_y + rise,
                    a,
                    caption_color(),
                );
            }
            // Floor reflection (`.np-text-reflect`): mirrored about the
            // box bottom, opacity 0.14 (mask fade approximated as
            // constant alpha — documented, same as the grid name).
            // Same x offsets as the lines above → lockstep scroll (web:
            // shared DocumentTimeline); the x-only clip rect is
            // unaffected by the mirrored camera.
            let (_, bb) = scale_pt(0.0, l.box_bottom);
            // Automation seam: furniture layout state on stderr when it
            // changes (live-run diagnosis of garbled text / misplaced
            // reflection); non-finite values always log. Marquee offsets
            // are included but the tuple only logs on change, so a static
            // scroll stays silent.
            {
                let finite = box_w.is_finite()
                    && s_t.is_finite()
                    && s_b.is_finite()
                    && bb.is_finite()
                    && fade.is_finite()
                    && title_off.is_finite()
                    && second_off.is_finite();
                let dbg = format!(
                    "box_w={box_w:.1} s_t={s_t:.1} s_b={s_b:.1} title_run={title_run} \
                     second_run={second_run} fade={fade:.2} bb={bb:.1} finite={finite} \
                     title_off={title_off:.1} second_off={second_off:.1} \
                     title=[{title}] second=[{second}]"
                );
                if !finite || self.last_furniture_dbg.as_deref() != Some(dbg.as_str()) {
                    self.last_furniture_dbg = Some(dbg.clone());
                    eprintln!("np-furniture {dbg}");
                }
            }
            let refl = self.text_cam(2.0 * bb, 2.0 * bb - CANVAS_H);
            set_camera(&refl);
            self.draw_text(
                &self.name_font,
                s_t,
                &title,
                t_x,
                t_y,
                a * np_text::REFLECT_A,
                WHITE,
            );
            if !second.is_empty() {
                self.draw_text(
                    &self.body_font,
                    s_b,
                    &second,
                    s_x,
                    s_y,
                    a * np_text::REFLECT_A,
                    caption_color(),
                );
            }
        }

        // ---- dot grid (`.dotgrid`, Three.js-reference furniture) --------
        let gfade = ease_out(view.grid_fade(now)) * dim_a;
        if gfade > 0.003 {
            let cam = self.text_cam(0.0, CANVAS_H);
            set_camera(&cam);
            gl_use_default_material();
            let dot = dotgrid::DOT * CANVAS_H * scale;
            let gap = dotgrid::GAP * CANVAS_H * scale;
            let cols = dotgrid::COLS;
            let grid_w = cols as f32 * dot + (cols - 1) as f32 * gap;
            let right = (1.0 - clk::RIGHT_MARGIN) * CANVAS_W;
            let top = (clk::TOP_MARGIN + dotgrid::TOP_EXTRA) * CANVAS_H;
            // Phase 9: real channel membership when available (interactive);
            // the deterministic fabricated dot grid only in shot mode.
            let on = membership.unwrap_or_else(|| npview::dots(pos, channel_hue));
            for (i, is_on) in on.iter().enumerate() {
                let col = i % cols;
                let row = i / cols;
                let x = right - grid_w + col as f32 * (dot + gap) + dot / 2.0;
                let y = top + row as f32 * (dot + gap) + dot / 2.0;
                let (x, y) = scale_pt(x, y);
                let c = if *is_on {
                    let [r, g, b] = tokens::CHANNEL_HUES[i].1;
                    Color::new(r, g, b, gfade)
                } else {
                    Color::new(1.0, 1.0, 1.0, dotgrid::OFF_A * gfade)
                };
                // `0 0 8px` glow on lit dots skipped (documented).
                draw_circle(x, y, dot / 2.0, c);
            }
            // Play tag (`.np-playing-tag`): production renders "▶" at
            // left = clock.rightMargin, top = clock.topMargin while
            // playing; the glyph is not in Source Sans 3, so a filled
            // triangle is drawn (documented approximation).
            if view.playing {
                let h = type_::BODY_SIZE_H * CANVAS_H * scale;
                let x = clk::RIGHT_MARGIN * CANVAS_W;
                let y = clk::TOP_MARGIN * CANVAS_H;
                let (x, y) = scale_pt(x, y);
                let col = Color::new(1.0, 1.0, 1.0, 0.72 * dim_a);
                draw_triangle(
                    vec2(x, y),
                    vec2(x, y + h),
                    vec2(x + h * 0.8, y + h / 2.0),
                    col,
                );
            }
        }
    }

    /// The caption chip bar for the current screen (PSP-confirmed
    /// structure, keyboard labels — Phase 8 report §4.3; the web shell
    /// swaps the set per screen: `controls.ts` `captionsFor`). The chip
    /// list is caller-selected (`NpView::chips` / `import_chips`).
    /// `hover`/`pressed` are chip group indices from the pointer state.
    pub fn draw_np_chips(
        &mut self,
        chips: &[npview::Chip],
        hover: Option<usize>,
        pressed: Option<usize>,
    ) {
        let groups = self.chip_layout_groups(chips);
        let size = type_::CAPTION_SIZE_H * CANVAS_H;
        let pad_x = caption::PAD_X * CANVAS_W;
        let pad_y = caption::PAD_Y * CANVAS_H;
        let cam = self.text_cam(0.0, CANVAS_H);
        set_camera(&cam);
        gl_use_default_material();
        for (i, g) in groups.iter().enumerate() {
            let (x, y_top, _w, h, key_w) = *g;
            let bg_a = if pressed == Some(i) {
                caption::ACTIVE_ALPHA
            } else if hover == Some(i) {
                caption::HOVER_ALPHA
            } else {
                caption::BG_ALPHA
            };
            // CSS 1px border is fixed in window px → fixed_px.
            draw_key_box(x, y_top, key_w, h, bg_a, fixed_px(1.0, self.rt_scale));
            self.draw_text(
                &self.name_font,
                size,
                chips[i].key,
                x + pad_x,
                chip_key_baseline(y_top, pad_y, size),
                1.0,
                WHITE,
            );
            self.draw_text(
                &self.caption_font,
                size,
                chips[i].desc,
                x + key_w + caption::GAP_KEY * CANVAS_W,
                chip_desc_baseline(y_top, h, size),
                1.0,
                caption_color(),
            );
        }
    }

    /// Chip group geometry for an arbitrary chip list: per group
    /// `(x, y_top, group_w, box_h, key_box_w)` — the `chip_layout_from`
    /// pattern generalized (shared by draw + hit-test).
    fn chip_layout_groups(&mut self, chips: &[npview::Chip]) -> Vec<(f32, f32, f32, f32, f32)> {
        let size = type_::CAPTION_SIZE_H * CANVAS_H;
        let pad_x = caption::PAD_X * CANVAS_W;
        let pad_y = caption::PAD_Y * CANVAS_H;
        let y = caption::BASELINE_Y * CANVAS_H;
        let mut x = caption::EDGE_PAD * CANVAS_W;
        let mut out = Vec::with_capacity(chips.len());
        for c in chips {
            let kw = self.measured_width(FontId::Name, size, c.key);
            let dw = self.measured_width(FontId::Caption, size, c.desc);
            let key_w = (kw + 2.0 * pad_x).max(size);
            let h = chip_box_h(size, pad_y);
            let w = key_w + caption::GAP_KEY * CANVAS_W + dw;
            out.push((x, y, w, h, key_w));
            x += w + caption::GAP_GROUP * CANVAS_W;
        }
        out
    }

    /// Hit rects (logical px) for the caption chips.
    pub fn np_chip_rects(&mut self, chips: &[npview::Chip]) -> Vec<(f32, f32, f32, f32)> {
        self.chip_layout_groups(chips)
            .into_iter()
            .map(|(x, y, w, h, _)| (x, y, w, h))
            .collect()
    }

    /// Hit rect (logical px) for the empty card's centered Import button —
    /// the visual button `draw_empty_card` paints. Clicking it runs the
    /// import action exactly like the caption chip and the Space key; the
    /// web shell's `.empty` button is clickable for the same action.
    pub fn empty_btn_rect(&mut self) -> (f32, f32, f32, f32) {
        let cap = type_::CAPTION_SIZE_H * CANVAS_H;
        let btn_w = self.measured_width(FontId::Name, cap, EMPTY_BTN);
        empty_card_layout(btn_w).btn
    }

    /// Truncate `text` to `max_w` with an ellipsis — the static path
    /// for marquee lines that fit (or sit within [`marquee::OVERFLOW_EPS`]
    /// of fitting); overflowing lines scroll instead
    /// (`draw_np_furniture` + `marquee.rs`).
    fn truncate_ellipsis(&self, font: &Font, size: f32, text: &str, max_w: f32) -> String {
        if self.measure(font, size, text).width <= max_w {
            return text.to_string();
        }
        let ell = "…";
        let ell_w = self.measure(font, size, ell).width;
        let mut chars: String = String::new();
        for ch in text.chars() {
            let cand = format!("{chars}{ch}");
            if self.measure(font, size, &cand).width + ell_w > max_w {
                break;
            }
            chars.push(ch);
        }
        format!("{chars}{ell}")
    }

    // ---- boot / empty / update screens (Phase 10 sweep) ------------------

    /// Letter-spaced centered text (CSS `letter-spacing`): macroquad has
    /// no tracking, so each glyph is drawn at its own advance plus the
    /// spacing. Approximation: per-glyph advances without kerning
    /// (documented; the logos are short wordmarks). Per-glyph advances
    /// go through the measurement cache ([`Renderer::measured_width`])
    /// — the wordmarks are static, so each glyph measures once per
    /// (size, raster).
    #[allow(clippy::too_many_arguments)] // text pass: font/style + placement params
    fn draw_tracked(
        &mut self,
        font_id: FontId,
        size: f32,
        text: &'static str,
        cx: f32,
        base_y: f32,
        alpha: f32,
        color: Color,
        ls_em: f32,
    ) {
        let ls = ls_em * size;
        let mut advs: Vec<f32> = Vec::with_capacity(text.len());
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            let (head, tail) = rest.split_at(c.len_utf8());
            advs.push(self.measured_width(font_id, size, head));
            rest = tail;
        }
        let font = font_id.resolve(&self.name_font, &self.caption_font, &self.body_font);
        let n = advs.len();
        let total: f32 = advs.iter().sum::<f32>() + ls * (n.saturating_sub(1)) as f32;
        let mut x = cx - total / 2.0;
        for (c, a) in text.chars().zip(advs) {
            self.draw_text(font, size, &c.to_string(), x, base_y, alpha, color);
            x += a + ls;
        }
    }

    /// Empty-library card (styles.css `.empty-card`: centered flex
    /// column — logo, sub, Import button, privacy hint).
    pub fn draw_empty_card(&mut self) {
        let logo = type_::TITLE_SIZE_H * CANVAS_H * empty::LOGO_SCALE;
        let sub = type_::BODY_SIZE_H * CANVAS_H;
        let cap = type_::CAPTION_SIZE_H * CANVAS_H;
        let small = type_::SMALL_SIZE_H * CANVAS_H;
        let sub_w = self.measured_width(FontId::Body, sub, EMPTY_SUB);
        let btn_w = self.measured_width(FontId::Name, cap, EMPTY_BTN);
        let hint_w = self.measured_width(FontId::Body, small, EMPTY_HINT);
        let l = empty_card_layout(btn_w);
        let cam = self.text_cam(0.0, CANVAS_H);
        set_camera(&cam);
        gl_use_default_material();
        let cx = CANVAS_W / 2.0;
        // Web `.empty-logo` weight 700: the PoC asset set has no 700
        // cut — Semibold 600 stands in (documented approximation).
        self.draw_tracked(
            FontId::Name,
            logo,
            EMPTY_LOGO,
            cx,
            l.logo_base_y,
            1.0,
            WHITE,
            empty::LOGO_LS_EM,
        );
        self.draw_text(
            &self.body_font,
            sub,
            EMPTY_SUB,
            cx - sub_w / 2.0,
            l.sub_base_y,
            1.0,
            caption_color(),
        );
        // Button: bg rgba(255,255,255,.12) + 1px tileBorderDim border,
        // centered caption-size label. The border goes through the
        // default material (the scrim rect above leaves the scrim
        // material set).
        self.draw_scrim_rect(
            l.btn.0,
            l.btn.1,
            l.btn.2,
            l.btn.3,
            [1.0; 3],
            empty::BTN_BG_A,
        );
        gl_use_default_material();
        self.draw_border_rect(l.btn, caption_border(), 1.0);
        self.draw_text(
            &self.name_font,
            cap,
            EMPTY_BTN,
            cx - btn_w / 2.0,
            l.btn_base_y,
            1.0,
            WHITE,
        );
        self.draw_text(
            &self.body_font,
            small,
            EMPTY_HINT,
            cx - hint_w / 2.0,
            l.hint_base_y,
            1.0,
            caption_note(),
        );
    }

    /// First-run progress card (`.update-scrim` + `.update-card`;
    /// UI_SPEC §4, R-6 7509). `p` is the fadeUp/fadein progress
    /// (menuOpenMs ease-out, saturated in shots).
    pub fn draw_update_card(&mut self, done: usize, total: usize, errors: usize, p: f32) {
        if p <= 0.003 {
            return;
        }
        let logo = type_::TITLE_SIZE_H * CANVAS_H * update::LOGO_SCALE;
        let cap = type_::CAPTION_SIZE_H * CANVAS_H;
        let small = type_::SMALL_SIZE_H * CANVAS_H;
        let label = format!("Updating channels… {}/{}", done, total.max(1));
        let err = format!("({errors} failed)");
        let label_w = self.measure(&self.body_font, cap, &label).width;
        let err_w = self.measure(&self.body_font, small, &err).width;
        let cancel_w = self.measure(&self.body_font, cap, UPDATE_CANCEL).width;
        let l = update_card_layout(errors > 0);
        let fill_w = l.bar.2 * (done as f32 / total.max(1) as f32);
        let cam = self.text_cam(0.0, CANVAS_H);
        set_camera(&cam);
        // Scrim: color.menuScrim over everything (z 45).
        self.draw_scrim_rect(0.0, 0.0, CANVAS_W, CANVAS_H, mb::SCRIM_RGB, mb::SCRIM_A * p);
        // Panel: color.menuPanel + 1px tileBorderDim border (z 50).
        // Corner radius (1.4vmin ≈ 3.8 px), the bar's 10 px fill glow
        // and the panel's `backdrop-filter: blur(6px)` are skipped —
        // documented approximations (same class as the dot glow skip).
        self.draw_scrim_rect(
            l.card.0,
            l.card.1,
            l.card.2,
            l.card.3,
            mb::PANEL_RGB,
            mb::PANEL_A * p,
        );
        gl_use_default_material();
        self.draw_border_rect(l.card, caption_border(), p);
        let cx = CANVAS_W / 2.0;
        self.draw_tracked(
            FontId::Name,
            logo,
            EMPTY_LOGO,
            cx,
            l.logo_base_y,
            p,
            WHITE,
            update::LOGO_LS_EM,
        );
        self.draw_text(
            &self.body_font,
            cap,
            &label,
            cx - label_w / 2.0,
            l.label_base_y,
            p,
            caption_color(),
        );
        // Track + fill.
        self.draw_scrim_rect(
            l.bar.0,
            l.bar.1,
            l.bar.2,
            l.bar.3,
            [1.0; 3],
            update::TRACK_A * p,
        );
        self.draw_scrim_rect(l.bar.0, l.bar.1, fill_w, l.bar.3, update::FILL_RGB, p);
        gl_use_default_material();
        let mut y = l.cancel_base_y;
        if errors > 0 {
            self.draw_text(
                &self.body_font,
                small,
                &err,
                cx - err_w / 2.0,
                l.err_base_y,
                p,
                caption_note(),
            );
            y = l.cancel_base_y;
        }
        self.draw_text(
            &self.body_font,
            cap,
            UPDATE_CANCEL,
            cx - cancel_w / 2.0,
            y,
            p,
            caption_note(),
        );
    }

    /// Subsequent-update indicator (`.update-icon` spinning `◌` at the
    /// clock margins + `.status` bottom-right). The `◌` glyph is not in
    /// Source Sans 3: a dotted circle of 8 dots, rotated by the spin
    /// phase (`(now/1000) mod 1.2s` — deterministic in shot mode).
    pub fn draw_update_indicator(&mut self, now: f64, status: &str) {
        let cam = self.text_cam(0.0, CANVAS_H);
        set_camera(&cam);
        gl_use_default_material();
        let size = type_::TITLE_SIZE_H * CANVAS_H;
        let cx = clk::RIGHT_MARGIN * CANVAS_W + size / 2.0;
        let cy = clk::TOP_MARGIN * CANVAS_H + size / 2.0;
        let rot =
            (((now / 1000.0) % update::SPIN_S) / update::SPIN_S) as f32 * std::f32::consts::TAU;
        let ring = size * 0.38;
        let dot = size * 0.07;
        for i in 0..8 {
            let a = rot + i as f32 * std::f32::consts::TAU / 8.0;
            draw_circle(cx + a.cos() * ring, cy + a.sin() * ring, dot, WHITE);
        }
        let s = type_::CAPTION_SIZE_H * CANVAS_H;
        let m = self.measure(&self.body_font, s, status);
        let x = (1.0 - clk::RIGHT_MARGIN) * CANVAS_W - m.width;
        let top = CANVAS_H - (1.0 - caption::BASELINE_Y) * CANVAS_H - np_text::LINE_H * s;
        self.draw_text(
            &self.body_font,
            s,
            status,
            x,
            top + np_text::BASELINE_INSET * s,
            1.0,
            caption_color(),
        );
    }

    /// Border outline (CSS `border: 1px solid` — fixed in window px, so
    /// the stroke is `fixed_px(1.0, rt_scale)` logical px): four thin
    /// rects — plain corners (radius skip documented at the call sites).
    fn draw_border_rect(&mut self, r: (f32, f32, f32, f32), color: Color, a: f32) {
        let (x, y, w, h) = r;
        let t = fixed_px(1.0, self.rt_scale);
        let mut c = color;
        c.a *= a;
        draw_rectangle(x, y, w, t, c);
        draw_rectangle(x, y + h - t, w, t, c);
        draw_rectangle(x, y + t, t, h - 2.0 * t, c);
        draw_rectangle(x + w - t, y + t, t, h - 2.0 * t, c);
    }

    // ---- options menu (Phase 7) ------------------------------------------

    /// Menu row geometry + content, shared by `draw_menu` and
    /// `menu_rects` so hit-testing matches what is drawn (the
    /// `chip_layout`/`chip_rects` pattern).
    fn menu_layout(&self, st: &OptionsState, s: &MenuSettings, now: f64) -> MenuLayout {
        let p = ease_out(st.progress(now));
        let panel_w = (1.0 - mb::PANEL_LEFT) * CANVAS_W;
        // CSS `@keyframes slidein { from { transform: translateX(30%) } }`
        let panel_x = mb::PANEL_LEFT * CANVAS_W + (1.0 - p) * mb::SLIDE_FROM * panel_w;
        let panel = (panel_x, 0.0, panel_w, CANVAS_H);

        let body_size = type_::BODY_SIZE_H * CANVAS_H;
        let small_size = type_::SMALL_SIZE_H * CANVAS_H;
        let pitch = mb::ITEM_LINE_H * CANVAS_H;
        let pad_y = 0.004 * CANVAS_H; // styles.css `.menu-item { padding: .4dvh }`

        let items = options::items(st.page, s);
        // Help/About: wrapped text block + Back row (`.menu-text`).
        let text_src = match st.page {
            Page::Help => Some(options::HELP_TEXT),
            Page::About => Some(options::ABOUT_TEXT),
            _ => None,
        };
        let mut text_lines: Vec<(String, f32, f32)> = Vec::new();
        let block_h;
        let top;
        if let Some(src) = text_src {
            let max_w = mb::TEXT_MAX_W * panel_w;
            let lines = options::wrap_lines(src, max_w, |t| {
                self.measure(&self.body_font, body_size, t).width
            });
            let line_h = body_size * mb::TEXT_LINE_H;
            let gap = 0.01 * CANVAS_H; // `.menu-text { gap: 1dvh }`
            block_h = lines.len() as f32 * line_h + gap + pitch;
            top = (CANVAS_H - block_h) / 2.0;
            for (i, l) in lines.iter().enumerate() {
                let m = self.measure(&self.body_font, body_size, l);
                text_lines.push((
                    l.clone(),
                    panel_x + (panel_w - m.width) / 2.0,
                    top + i as f32 * line_h + (line_h - m.height) / 2.0,
                ));
            }
        } else {
            block_h = items.len() as f32 * pitch;
            top = (CANVAS_H - block_h) / 2.0;
        }

        let mut rows = Vec::new();
        for (i, it) in items.iter().enumerate() {
            let selected = i == st.sel;
            // CSS reflows on hover (font-weight 600): center on the
            // font actually drawn, like the reference.
            let lm = if selected {
                self.measure(&self.name_font, body_size, &it.label)
            } else {
                self.measure(&self.body_font, body_size, &it.label)
            };
            let note_w = if it.note.is_empty() {
                0.0
            } else {
                self.measure(&self.body_font, small_size, it.note).width
            };
            let total = lm.width
                + if it.note.is_empty() {
                    0.0
                } else {
                    mb::NOTE_GAP * CANVAS_W + note_w
                };
            let x = panel_x + (panel_w - total) / 2.0;
            let center = if text_src.is_some() {
                // single Back row under the text block
                top + (block_h - pitch) + pitch / 2.0
            } else {
                top + (i as f32 + 0.5) * pitch
            };
            let h = lm.height + 2.0 * pad_y;
            let nm = if it.note.is_empty() {
                None
            } else {
                Some(self.measure(&self.body_font, small_size, it.note))
            };
            rows.push(MenuRow {
                x,
                y: center - h / 2.0,
                w: total,
                h,
                label_x: x,
                label_y: center - lm.height / 2.0,
                note_x: x + lm.width + mb::NOTE_GAP * CANVAS_W,
                note_y: center - nm.as_ref().map_or(0.0, |m| m.height) / 2.0,
            });
        }
        MenuLayout {
            panel,
            rows,
            text_lines,
        }
    }

    /// Hit rects: `(panel rect, item row rects)` in logical px. A click
    /// inside the panel but outside any row does nothing; outside the
    /// panel the scrim closes the menu (Options.tsx onClick).
    pub fn menu_rects(&self, st: &OptionsState, s: &MenuSettings, now: f64) -> (Rect4, Vec<Rect4>) {
        let l = self.menu_layout(st, s, now);
        (
            l.panel,
            l.rows.iter().map(|r| (r.x, r.y, r.w, r.h)).collect(),
        )
    }

    /// The options menu: scrim + right panel + rows (styles.css
    /// `.menu-scrim`/`.menu-panel`/`.menu-item`/`.menu-note`/`.menu-text`)
    /// and the clock furniture (z 60) — menu and clock stay in ONE
    /// camera block (macroquad 0.4.16 pass-ordering quirk, Phase 7: a
    /// second `set_camera` after the scrim-material draws made the
    /// clock vanish). Engine progress is NOT drawn here: the web shell
    /// renders it as the first-run progress card or the
    /// `.update-icon`/`.status` indicator (`draw_update_card` /
    /// `draw_update_indicator`), never as a bare top-left line.
    pub fn draw_furniture(
        &mut self,
        menu: Option<(&OptionsState, &MenuSettings)>,
        clock: Option<&str>,
        now: f64,
    ) {
        let cam = self.text_cam(0.0, CANVAS_H);
        set_camera(&cam);
        gl_use_default_material();
        if let Some((st, s)) = menu {
            self.draw_menu_body(st, s, now);
        }
        if let Some(text) = clock {
            self.draw_clock_body(text);
        }
    }

    fn draw_menu_body(&mut self, st: &OptionsState, s: &MenuSettings, now: f64) {
        let p = ease_out(st.progress(now));
        if p <= 0.003 {
            return;
        }
        let l = self.menu_layout(st, s, now);
        // Scrim: `color.menuScrim` rgba(8,10,14,.72), fadein. Panel:
        // `color.menuPanel` rgba(10,12,18,.66), slidein. Both go through
        // the scrim MATERIAL, not `draw_rectangle`/`draw_texture_ex`:
        // a fullscreen default-material quad drawn before later text
        // mis-orders in macroquad 0.4.16 (the rect lands on top of the
        // clock glyphs drawn after it — Phase 7 finding). The custom
        // material is a separate draw call, flushed before the text
        // batch, exactly like the grid scrim under the grid name.
        self.draw_scrim_rect(0.0, 0.0, CANVAS_W, CANVAS_H, mb::SCRIM_RGB, mb::SCRIM_A * p);
        self.draw_scrim_rect(
            l.panel.0,
            l.panel.1,
            l.panel.2,
            l.panel.3,
            mb::PANEL_RGB,
            mb::PANEL_A * p,
        );
        gl_use_default_material();
        let body_size = type_::BODY_SIZE_H * CANVAS_H;
        let small_size = type_::SMALL_SIZE_H * CANVAS_H;
        // Help/About text block (`color.textSecondary`, line-height 1.6).
        for (line, x, y) in &l.text_lines {
            self.draw_text(
                &self.body_font,
                body_size,
                line,
                *x,
                *y,
                mb::ITEM_ALPHA * p,
                WHITE,
            );
        }
        // Rows: unselected textSecondary (Regular), selected textPrimary
        // + weight 600 (styles.css `.menu-item` / `:hover`).
        let items = options::items(st.page, s);
        for (i, r) in l.rows.iter().enumerate() {
            let it = &items[i];
            let selected = i == st.sel;
            let font = if selected {
                &self.name_font
            } else {
                &self.body_font
            };
            let a = if selected { p } else { mb::ITEM_ALPHA * p };
            self.draw_text(font, body_size, &it.label, r.label_x, r.label_y, a, WHITE);
            if !it.note.is_empty() {
                self.draw_text(
                    &self.body_font,
                    small_size,
                    it.note,
                    r.note_x,
                    r.note_y,
                    mb::NOTE_ALPHA * p,
                    WHITE,
                );
            }
        }
    }

    /// Solid-color rect through the scrim material (see `draw_menu` for
    /// why the menu layers use the material path, not the default one).
    /// Drawn in the current camera's space (logical px under `text_cam`).
    fn draw_scrim_rect(&mut self, x: f32, y: f32, w: f32, h: f32, rgb: [f32; 3], a: f32) {
        if a <= 0.003 {
            return;
        }
        self.scrim_mat
            .set_uniform("uColor", vec4(rgb[0], rgb[1], rgb[2], a));
        gl_use_material(&self.scrim_mat);
        draw_mesh(&color_rect_mesh(x, y, x + w, y + h));
    }

    /// Startup splash backdrop (UI_SPEC §10): the full-scene quad with
    /// the procedural splash material, then the Moodwave brand mark +
    /// wordmark (lower-left, floor reflection) — the R-8 attract-screen
    /// layout with Moodwave branding. `fade` is the global alpha.
    pub fn draw_splash(&mut self, t: f32, hue: f32, fade: f32, crest: f32) {
        if fade <= 0.003 {
            return;
        }
        set_camera(&self.ndc_cam);
        self.splash_mat.set_uniform("uTime", t);
        self.splash_mat.set_uniform("uHue", hue);
        self.splash_mat.set_uniform("uFade", fade);
        self.splash_mat
            .set_uniform("uWaveY", tokens::splash::WAVE_Y);
        self.splash_mat
            .set_uniform("uWaveAmp", tokens::splash::WAVE_AMP);
        self.splash_mat
            .set_uniform("uWaveSpeed", tokens::splash::WAVE_SPEED);
        self.splash_mat.set_uniform("uCrest", crest);
        self.splash_mat
            .set_uniform("uFlip", if metal_active() { 1.0f32 } else { 0.0f32 });
        gl_use_material(&self.splash_mat);
        draw_mesh(&fullscreen_quad(None));
        gl_use_default_material();
        self.draw_splash_logo(t, fade);
    }

    /// Moodwave brand mark: the twelve `dotPalette` bars rising and
    /// falling as a wave, beside the wordmark, with a mirrored floor
    /// reflection (same camera-flip trick as the grid name).
    fn draw_splash_logo(&mut self, t: f32, fade: f32) {
        let base_y = tokens::splash::LOGO_Y * CANVAS_H;
        let logo_x = tokens::splash::LOGO_X * CANVAS_W;
        let bw = 2.6f32;
        let gap = 2.2f32;
        // R-8 logo glyph is ≈0.17 H tall; the bar mark reads at the
        // same visual weight (bars 0.42–1.0 × 38 ≈ 16–38 px).
        let max_h = 38.0f32;
        let text_x = logo_x + 12.0 * (bw + gap) + 9.0;
        let size = 0.075 * CANVAS_H;
        // Bar heights undulate slowly (the mark's "rising as a wave").
        let bar_h = |i: usize| -> f32 {
            let wob = 0.5 + 0.5 * (t * 1.3 + i as f32 * 0.62).sin();
            max_h * (0.42 + 0.58 * wob)
        };
        let draw_bars = |a: f32| {
            for i in 0..12 {
                let c = tokens::DOT_PALETTE[i];
                draw_rectangle(
                    logo_x + i as f32 * (bw + gap),
                    base_y - bar_h(i),
                    bw,
                    bar_h(i),
                    Color::new(c[0], c[1], c[2], a),
                );
            }
        };

        let cam = self.text_cam(0.0, CANVAS_H);
        set_camera(&cam);
        gl_use_default_material();
        draw_bars(fade);
        self.draw_text(
            &self.body_font,
            size,
            "Moodwave",
            text_x,
            base_y,
            fade,
            WHITE,
        );

        // Mirrored reflection below the baseline. The flip camera needs
        // a 1:1 negative-height rect anchored so the axis stays put:
        // `screen(y) = 2·axis − y` requires display rect (0, 2·axis, W,
        // −CANVAS_H) — with any other height the axis drifts and the
        // copy lands nowhere near the logo.
        // The splash wordmark reflection is faint and soft.
        let ra = fade * 0.08;
        let refl_axis = base_y + 3.0;
        let rcam = self.text_cam(2.0 * refl_axis, 2.0 * refl_axis - CANVAS_H);
        set_camera(&rcam);
        draw_bars(ra);
        self.draw_text(&self.body_font, size, "Moodwave", text_x, base_y, ra, WHITE);
    }

    /// Clock furniture, top-right (styles.css `.clock`, `type.clock`,
    /// shown when `showClock`; production renders the real local time —
    /// the PoC pins the hour to `POC_HOUR` for determinism, so the
    /// caller passes the formatted string).
    fn draw_clock_body(&mut self, text: &str) {
        let size = type_::CLOCK_SIZE_H * CANVAS_H;
        let m = self.measure(&self.name_font, size, text);
        let x = (1.0 - clk::RIGHT_MARGIN) * CANVAS_W - m.width;
        // macroquad's `draw_text` y lands on the glyph baseline at this
        // raster size (calibrated against the reference: CSS `.clock`
        // puts the box top at 5dvh; the cap top then sits ≈ one ascent
        // below it). So the draw origin is the margin plus the size.
        let y = clk::TOP_MARGIN * CANVAS_H + size;
        // text-shadow `0 1px 6px rgba(0,0,0,.8)` — one offset dark pass
        // (no blur: documented PoC approximation, same as the name).
        self.draw_text(&self.name_font, size, text, x, y + 1.0, 0.8, BLACK);
        self.draw_text(&self.name_font, size, text, x, y, 1.0, WHITE);
    }
}

/// Caption strip text color (`color.textSecondary` rgba(255,255,255,.72)).
/// CSS `.cap-key` box height: `line-height: 1` (1em) plus the vertical
/// padding — the line box, not the font's own 1.326em content box.
fn chip_box_h(size: f32, pad_y: f32) -> f32 {
    size + 2.0 * pad_y
}

/// Baseline for the key glyph inside a `line-height: 1` chip box whose top
/// edge is `y_top`: content-box top is `y_top + pad_y`, half-leading is
/// negative for this face, so the baseline lands 0.837em below it.
/// (`draw_text` takes the baseline, while the box is placed by its top.)
fn chip_key_baseline(y_top: f32, pad_y: f32, size: f32) -> f32 {
    let half_leading = (1.0 - (caption::LINE_ASCENT + caption::LINE_DESCENT)) * 0.5;
    y_top + pad_y + (caption::LINE_ASCENT + half_leading) * size
}

/// Baseline for the description text, which flex `align-items: center`
/// centres on the chip box with the CSS `normal` line box.
fn chip_desc_baseline(y_top: f32, h: f32, size: f32) -> f32 {
    y_top + h * 0.5 + (caption::LINE_ASCENT - caption::LINE_DESCENT) * 0.5 * size
}

/// Rounded-rect key box (styles.css `.cap-key`: border-radius .7vmin).
/// Fill = union of the body rect, side bars and the four corner circles
/// (exact rounded-rect silhouette); border = the same outline stroked as
/// a polyline. `border_w` is in logical px — CSS `border: 1px` is fixed
/// in window px, so callers pass `fixed_px(1.0, rt_scale)`. Replaces the
/// old square-rect approximation (Phase 8 comment) now that the shell
/// renders full-screen and the corners read.
fn draw_key_box(x: f32, y: f32, w: f32, h: f32, bg_a: f32, border_w: f32) {
    let r = (caption::RADIUS_VMIN * CANVAS_H.min(CANVAS_W))
        .min(w / 2.0)
        .min(h / 2.0);
    let fill = Color::new(1.0, 1.0, 1.0, bg_a);
    draw_rectangle(x + r, y, w - 2.0 * r, h, fill);
    draw_rectangle(x, y + r, w, h - 2.0 * r, fill);
    for &(cx, cy) in &[
        (x + r, y + r),
        (x + w - r, y + r),
        (x + r, y + h - r),
        (x + w - r, y + h - r),
    ] {
        draw_circle(cx, cy, r, fill);
    }
    let pts = rounded_rect_points(x, y, w, h, r);
    for pair in pts.windows(2) {
        draw_line(
            pair[0][0],
            pair[0][1],
            pair[1][0],
            pair[1][1],
            border_w,
            Color::new(1.0, 1.0, 1.0, caption::BORDER_ALPHA),
        );
    }
}

/// Rounded-rect outline as a closed polyline (TL→TR→BR→BL arcs, 6
/// segments per corner — sub-pixel at the 1.9 logical-px radius).
fn rounded_rect_points(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<[f32; 2]> {
    const SEG: usize = 6;
    let corners = [
        ((x + r, y + r), 180.0f32, 270.0),
        ((x + w - r, y + r), 270.0, 360.0),
        ((x + w - r, y + h - r), 0.0, 90.0),
        ((x + r, y + h - r), 90.0, 180.0),
    ];
    let mut pts = Vec::with_capacity(4 * (SEG + 2));
    for &(c, a0, a1) in &corners {
        for i in 0..=SEG {
            let a = (a0 + (a1 - a0) * (i as f32 / SEG as f32)).to_radians();
            pts.push([c.0 + r * a.cos(), c.1 + r * a.sin()]);
        }
    }
    pts.push(pts[0]); // close the loop (left edge back to start)
    pts
}

fn caption_color() -> Color {
    Color::new(1.0, 1.0, 1.0, 0.72)
}

/// Caption rule color (`color.rule` rgba(255,255,255,0.55)).
fn caption_rule() -> Color {
    Color::new(1.0, 1.0, 1.0, np_text::RULE_A)
}

/// `color.tileBorderDim` rgba(255,255,255,0.35) — the empty-button and
/// update-card border (styles.css `.empty-btn`/`.update-card`).
fn caption_border() -> Color {
    Color::new(1.0, 1.0, 1.0, 0.35)
}

/// `color.textTertiary` rgba(255,255,255,0.45) — hint/notes (styles.css
/// `.empty-hint`, `.update-card-errors`/`-cancel`).
fn caption_note() -> Color {
    Color::new(1.0, 1.0, 1.0, 0.45)
}

// ---- empty / update screen strings + layouts -----------------------------

/// Wordmark (styles.css `.empty-logo`/`.update-card-logo`).
pub const EMPTY_LOGO: &str = "Moodwave";
/// `.empty-sub`.
pub const EMPTY_SUB: &str = "inspired by Sony's SensMe channels";
/// `.empty-btn` label.
pub const EMPTY_BTN: &str = "Import Music…";
/// `.empty-hint`.
pub const EMPTY_HINT: &str = "offline · local files only · nothing leaves your device";
/// `.update-card-cancel`.
pub const UPDATE_CANCEL: &str = "✕ Cancel";

/// Line box height factor (CSS `normal` ≈ 1.2, same calibration as
/// [`np_text::LINE_H`]).
const LINE_H: f32 = np_text::LINE_H;
/// Baseline inset inside a line box (half-leading 0.1 + ascent 0.8;
/// same convention as [`np_text::BASELINE_INSET`]).
const BASE_INSET: f32 = np_text::BASELINE_INSET;

/// Empty-library card stack (`.empty-card`: centered flex column, gap
/// 2dvh, button with an extra 2dvh top margin). The button rect needs
/// the caller-measured label width (fonts live in the renderer); the
/// vertical stack is pure and testable. Baselines use the np-text
/// line-box convention.
pub struct EmptyCardLayout {
    pub logo_base_y: f32,
    pub sub_base_y: f32,
    pub btn: (f32, f32, f32, f32),
    pub btn_base_y: f32,
    pub hint_base_y: f32,
}

pub fn empty_card_layout(btn_w: f32) -> EmptyCardLayout {
    let logo = type_::TITLE_SIZE_H * CANVAS_H * empty::LOGO_SCALE;
    let sub = type_::BODY_SIZE_H * CANVAS_H;
    let cap = type_::CAPTION_SIZE_H * CANVAS_H;
    let small = type_::SMALL_SIZE_H * CANVAS_H;
    let gap = empty::GAP * CANVAS_H;
    let logo_h = LINE_H * logo;
    let sub_h = LINE_H * sub;
    let btn_h = 2.0 * empty::BTN_PAD_Y * CANVAS_H + LINE_H * cap;
    let hint_h = LINE_H * small;
    let total = logo_h + gap + sub_h + gap + empty::BTN_MARGIN_Y * CANVAS_H + btn_h + gap + hint_h;
    let top = (CANVAS_H - total) / 2.0;
    let logo_top = top;
    let sub_top = logo_top + logo_h + gap;
    let btn_top = sub_top + sub_h + gap + empty::BTN_MARGIN_Y * CANVAS_H;
    let hint_top = btn_top + btn_h + gap;
    let btn_w_full = btn_w + 2.0 * empty::BTN_PAD_X * CANVAS_W;
    EmptyCardLayout {
        logo_base_y: logo_top + BASE_INSET * logo,
        sub_base_y: sub_top + BASE_INSET * sub,
        btn: ((CANVAS_W - btn_w_full) / 2.0, btn_top, btn_w_full, btn_h),
        btn_base_y: btn_top + empty::BTN_PAD_Y * CANVAS_H + BASE_INSET * cap,
        hint_base_y: hint_top + BASE_INSET * small,
    }
}

/// First-run progress card (`.update-card`): centered panel, logo,
/// label, bar (fill = done/total), optional errors line, cancel row.
/// `has_errors` selects the errors line; widths caller-measured.
pub struct UpdateCardLayout {
    pub card: (f32, f32, f32, f32),
    pub logo_base_y: f32,
    pub label_base_y: f32,
    pub bar: (f32, f32, f32, f32),
    pub err_base_y: f32,
    pub cancel_base_y: f32,
}

pub fn update_card_layout(has_errors: bool) -> UpdateCardLayout {
    let logo = type_::TITLE_SIZE_H * CANVAS_H * update::LOGO_SCALE;
    let cap = type_::CAPTION_SIZE_H * CANVAS_H;
    let small = type_::SMALL_SIZE_H * CANVAS_H;
    let card_w = update::CARD_W * CANVAS_W;
    let bar_h = update::BAR_H * CANVAS_H;
    let logo_h = LINE_H * logo;
    let label_h = LINE_H * cap;
    let err_h = LINE_H * small;
    let cancel_h = LINE_H * cap;
    let content = logo_h
        + update::LABEL_MARGIN_Y * CANVAS_H
        + label_h
        + update::BAR_MARGIN_TOP * CANVAS_H
        + bar_h
        + update::BAR_MARGIN_BOTTOM * CANVAS_H
        + if has_errors {
            err_h + update::ERR_MARGIN_Y * CANVAS_H
        } else {
            0.0
        }
        + cancel_h;
    let card_h = 2.0 * update::PAD_Y * CANVAS_H + content;
    let card_x = (CANVAS_W - card_w) / 2.0;
    let card_y = (CANVAS_H - card_h) / 2.0;
    let mut y = card_y + update::PAD_Y * CANVAS_H;
    let logo_base_y = y + BASE_INSET * logo;
    y += logo_h;
    y += update::LABEL_MARGIN_Y * CANVAS_H;
    let label_base_y = y + BASE_INSET * cap;
    y += label_h;
    y += update::BAR_MARGIN_TOP * CANVAS_H;
    let inner_w = card_w - 2.0 * update::PAD_X * CANVAS_W;
    let bar = (card_x + update::PAD_X * CANVAS_W, y, inner_w, bar_h);
    y += bar_h + update::BAR_MARGIN_BOTTOM * CANVAS_H;
    let err_base_y = y + BASE_INSET * small;
    if has_errors {
        y += err_h + update::ERR_MARGIN_Y * CANVAS_H;
    }
    let cancel_base_y = y + BASE_INSET * cap;
    UpdateCardLayout {
        card: (card_x, card_y, card_w, card_h),
        logo_base_y,
        label_base_y,
        bar,
        err_base_y,
        cancel_base_y,
    }
}

/// Now-playing text block layout (unscaled logical px), transcribed
/// from the production CSS box model (Phase 8 report §4.1): box top =
/// `(title.baselineY − type.title.sizeH)·H` (CSS uses the *title*
/// sizeH in the `top` calc — verbatim), right edge = `(1 −
/// title.rightMargin)·W`, shrink-to-fit width capped at 44dvw; lines
/// flow with line-height `LINE_H` and the rule's 0.4dvh margins.
pub struct NpTextLayout {
    pub box_x: f32,
    pub box_w: f32,
    pub title_y: f32,
    pub rule_y: f32,
    pub second_y: f32,
    pub box_bottom: f32,
}

pub fn np_text_layout_from(box_w: f32, s_t: f32, s_b: f32) -> NpTextLayout {
    let box_top = (np_text::BASELINE_Y - type_::TITLE_SIZE_H) * CANVAS_H;
    let rule_y = box_top + np_text::LINE_H * s_t + np_text::RULE_MARGIN * CANVAS_H;
    NpTextLayout {
        box_x: (1.0 - np_text::RIGHT_MARGIN) * CANVAS_W - box_w,
        box_w,
        title_y: box_top + np_text::BASELINE_INSET * s_t,
        rule_y,
        second_y: rule_y + 1.0 + np_text::RULE_MARGIN * CANVAS_H + np_text::BASELINE_INSET * s_b,
        box_bottom: rule_y + 1.0 + 2.0 * np_text::RULE_MARGIN * CANVAS_H + np_text::LINE_H * s_b,
    }
}

/// Glyph rasterization size (px) for all text: the glyph's on-RT pixel
/// size (`size × rt_scale`), clamped to [MIN_RASTER, MAX_RASTER]. 1:1
/// atlas→RT sampling keeps small type crisp (Phase 7); the minimum
/// floor keeps sub-8px type (captions at rt_scale 1) from rasterizing
/// mushy, the cap bounds atlas pressure.
const MIN_RASTER: f32 = 32.0;
const MAX_RASTER: f32 = 1024.0;

fn raster_px(size: f32, rt_scale: f32) -> u16 {
    (size * rt_scale).round().clamp(MIN_RASTER, MAX_RASTER) as u16
}

/// Logical-px width for a CSS value that is fixed in *window* pixels.
///
/// CSS `border-width` and `box-shadow` blur/spread do NOT scale with the
/// viewport (`.cap-key { border: 1px }`, `.tile img { border: 2px }`,
/// `0 0 34px 8px`), but this shell draws every stroke in 480×272 logical
/// px that the blit scales up to the window — so a literal logical-px
/// border reads 4–8× thicker than the PWA on large windows. Dividing by
/// the scene RT's supersampling factor renders the value at
/// `css_px × rt_scale` RT px ≈ `css_px` window px: the PWA hairline at
/// any window size. `rt_scale = 1` (the frozen 480×272 baseline shots)
/// leaves the result unchanged, so the baselines stay pixel-identical.
fn fixed_px(css_px: f32, rt_scale: f32) -> f32 {
    css_px / rt_scale.max(0.001)
}

/// Scene-RT supersampling cap (× the 480×272 logical screen). 6× caps
/// each RT at 2880×1632×4 B ≈ 18.8 MB — 4K windows get 6× supersampling
/// (beyond 4× is not perceptible); the old 8× cap bounded at ~33 MB each.
const MAX_RT_SCALE: f32 = 6.0;

/// Backdrop/tile bake cap (× the 480×272 logical screen). 6× matches
/// MAX_RT_SCALE so the backdrop texture is never magnified on the scene
/// RT at any window size — the old 4× cap made 1440p/4K windows sample
/// a 1920×1088 crop through a 2560×1440/2880×1632 RT, the residual half
/// of the reported fullscreen background blur (the other half was the
/// 960×540 source assets, now synced to the web shell's 1400–2800 px
/// photos). Memory: one live crop is 2880×1632×4 ≈ 18.8 MB on the GPU
/// plus its CPU `bake_cache` mirror; the visible + crossfade-target pair
/// peaks at ~37.7 MB during a channel switch and ~18.8 MB steady (slot B
/// shares slot A's handle outside fades). Tiles keep the independent 4×
/// cap (`tile_factor`), so the 16-tile set is unchanged. (The old
/// "~133 MB of RGBA for all 16 backdrops" rationale is gone: backdrops
/// are baked on demand, ≤2 live — MEMORY_PERF_PLAN item 2 — so the cap
/// bounds per-crop resolution, not total residency.)
const MAX_BAKE_SCALE: u32 = 6;

/// Render-target dimensions for a scene-RT supersampling factor
/// `rt_scale`: `((scene_w, scene_h), (refl_w, refl_h))`.
///
/// The scene RT is the letterbox viewport at `round(480·s) × round(272·s)`
/// (≥1 px per axis). The card-reflection RT matches it below `s = 2.0`
/// — the gate that keeps the frozen 480×272 baseline shots (rt_scale 1)
/// pixel-identical — and from `s = 2.0` up renders at half resolution
/// per axis (floor, ≥1 px). The reflection is a squashed, water-blurred
/// mirror sampled by normalized uv (resolution-independent), so the
/// halving is invisible on large windows while bounding RT memory
/// (each RT costs 4 bytes per pixel). Pure — no GL context needed.
fn rt_dims(rt_scale: f32) -> ((u32, u32), (u32, u32)) {
    let scene = (
        ((CANVAS_W * rt_scale).round() as u32).max(1),
        ((CANVAS_H * rt_scale).round() as u32).max(1),
    );
    let refl = if rt_scale >= 2.0 {
        ((scene.0 / 2).max(1), (scene.1 / 2).max(1))
    } else {
        scene
    };
    (scene, refl)
}

/// All channel entries shown on the grid (boot grid, channels.rs).
const ALL_ENTRIES: [Entry; 16] = [
    Entry::Morning,
    Entry::Daytime,
    Entry::Evening,
    Entry::Night,
    Entry::Midnight,
    Entry::Energetic,
    Entry::Mellow,
    Entry::Emotional,
    Entry::Dance,
    Entry::Favourites,
    Entry::Shuffle,
    Entry::Relax,
    Entry::Upbeat,
    Entry::Lounge,
    Entry::Extreme,
    Entry::Newly,
];

/// Load every channel photo once and bake the 16 tile textures at
/// `bucket`× the logical card size. Used at startup (1×, keeping the
/// frozen baselines exact — shot/bench mode opens on the grid) and on
/// window-resize re-bakes. Backdrop crops are NOT baked here anymore
/// (MEMORY_PERF_PLAN item 2): they are baked on demand (`bake_crop`)
/// and at most two sit in the cache.
async fn bake_tiles(bucket: u32) -> std::collections::HashMap<Entry, Texture2D> {
    let mut tile_tex = std::collections::HashMap::new();
    for e in ALL_ENTRIES {
        let path = format!("assets/bg/{}.jpg", e.bg_key());
        let img = load_jpeg(&path)
            .await
            .unwrap_or_else(|err| panic!("{path}: {err}"));
        tile_tex.insert(e, bake_tile(&img, bucket));
    }
    tile_tex
}

type Vec4Array6 = [Vec4; 6];

/// True when the Metal backend will be active (Apple default in macroquad
/// unless `Conf::apple_gfx_api` requests OpenGL).
fn metal_active() -> bool {
    #[cfg(target_vendor = "apple")]
    {
        matches!(
            macroquad::miniquad::window::apple_gfx_api(),
            macroquad::miniquad::conf::AppleGfxApi::Metal
        )
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        false
    }
}

/// The card's world frame: identical factorization to the CSS/Three
/// transform `scale(s) rotateY(t) scaleX(fix)` (cards3d.ts `apply`).
pub fn card_frame(cam: &CardCamera, st: &CardState) -> CardFrame {
    let rad = st.cur.tilt.to_radians();
    let fix = Scene::tilt_fix(st.cur.tilt);
    let center = CardCamera::world_pos(st.cur.x, st.cur.y, cam.aspect);
    CardFrame {
        center,
        hx: np::SIZE * st.cur.scale * fix / 2.0,
        hy: np::SIZE * st.cur.scale / 2.0,
        yaw: rad,
    }
}

/// Grid-open dim: scale a z=0-plane frame about the world point that
/// projects to the viewport center — exactly the CSS `.nowplaying`
/// `transform: scale()` about (50%, 50%).
pub fn dim_frame(f: &CardFrame, anchor: Vec3, _aspect: f32, scale: f32) -> CardFrame {
    CardFrame {
        center: anchor + (f.center - anchor) * scale,
        hx: f.hx * scale,
        hy: f.hy * scale,
        yaw: f.yaw,
    }
}

/// Maximum decoded cover edge in px. Cards draw at ~200 px logical; at
/// the 4× RT supersampling a card occupies ≈800 RT px, so 768 px is 1:1
/// at 4× and only mildly soft at the 6× cap — invisible on a card of that
/// size. The web shell ships 500–600 px sources that the browser upscales,
/// so this is ≥ web quality. Also bounds per-cover memory at
/// 768×768×4 ≈ 2.25 MB (vs 4 MB+ at 1000²+ source resolutions).
const COVER_MAX_EDGE: u32 = 768;

/// LRU ordering for the cover cache — a PURE container (unit-testable
/// headless; `Texture2D` cannot be). `order` holds track ids,
/// most-recently-used first.
///
/// Why touch-per-draw is sufficient: every drawn card calls `cover_for`
/// every frame, so live cards' ids are always MRU and can never be
/// evicted — hence no separate "live set" guard is needed, unlike the
/// web's `evictTextures` (which skips textures still mapped by a live
/// card).
struct LruOrder {
    cap: usize,
    /// Track ids, most-recently-used first.
    order: Vec<u64>,
}

impl LruOrder {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            order: Vec::new(),
        }
    }

    /// Mark `id` as most-recently-used (cache hit). No-op when unknown.
    fn touch(&mut self, id: u64) {
        if let Some(pos) = self.order.iter().position(|&x| x == id) {
            if pos > 0 {
                let v = self.order.remove(pos);
                self.order.insert(0, v);
            }
        }
    }

    /// Insert `id` as most-recently-used, evicting the least-recently-used
    /// entry when over cap. Returns the evicted id, if any.
    fn insert(&mut self, id: u64) -> Option<u64> {
        // Re-insert (evicted then re-decoded) must not duplicate the id.
        if let Some(pos) = self.order.iter().position(|&x| x == id) {
            self.order.remove(pos);
        }
        self.order.insert(0, id);
        if self.order.len() > self.cap {
            Some(self.order.pop().expect("order non-empty"))
        } else {
            None
        }
    }
}

/// Decode embedded album-art bytes (JPEG/PNG) into `(width, height, RGBA)`,
/// downscaling to fit within [`COVER_MAX_EDGE`]×[`COVER_MAX_EDGE`] with
/// aspect preserved (Lanczos3) when either edge exceeds the cap. Pure —
/// unit-tested headless. `None` for undecodable bytes — the caller falls
/// back to the placeholder cover (web parity: placeholder card without
/// embedded art).
fn cover_rgba(bytes: &[u8]) -> Option<(u16, u16, Vec<u8>)> {
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h) = (img.width(), img.height());
    let img = if w > COVER_MAX_EDGE || h > COVER_MAX_EDGE {
        let scale = COVER_MAX_EDGE as f32 / w.max(h) as f32;
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        image::DynamicImage::ImageRgba8(image::imageops::resize(
            &img,
            nw,
            nh,
            image::imageops::FilterType::Lanczos3,
        ))
    } else {
        img
    };
    let (w, h) = (
        u16::try_from(img.width()).ok()?,
        u16::try_from(img.height()).ok()?,
    );
    let rgba = img.to_rgba8().into_raw();
    Some((w, h, rgba))
}

/// Reflection clone frame: the card's frame mirrored + squashed about the
/// card's OWN bottom edge (cards3d.ts: `y' = (1+cr)·yb − cr·y`).
pub fn refl_frame(cam: &CardCamera, st: &CardState) -> CardFrame {
    let f = card_frame(cam, st);
    let yb = f.center.y - f.hy;
    let cr = water::CARD_REFLECT;
    CardFrame {
        center: vec3(f.center.x, (1.0 + cr) * yb - cr * f.center.y, f.center.z),
        hx: f.hx,
        hy: f.hy * cr,
        yaw: f.yaw,
    }
}

/// Decode embedded album-art bytes into a texture: the pure
/// [`cover_rgba`] step (decode + 768 px downscale) followed by the GL
/// upload. `None` for undecodable bytes — the caller falls back to the
/// placeholder cover.
fn decode_cover(bytes: &[u8]) -> Option<Texture2D> {
    let (w, h, rgba) = cover_rgba(bytes)?;
    Some(Texture2D::from_rgba8(w, h, &rgba))
}

/// Shadow plane frame: same transform enlarged by the blur margin and
/// offset down by the box-shadow y-offset (cards3d.ts: DOM box-shadow
/// `0 8px 40px rgba(0,0,0,.6)`, margins in card-local units).
pub fn shadow_frame(cam: &CardCamera, st: &CardState) -> CardFrame {
    let f = card_frame(cam, st);
    let pad = 40.0 / cam.view_h / np::SIZE;
    CardFrame {
        center: vec3(
            f.center.x,
            f.center.y - (8.0 / cam.view_h) * st.cur.scale,
            f.center.z,
        ),
        hx: f.hx * (1.0 + 2.0 * pad),
        hy: f.hy * (1.0 + 2.0 * pad),
        yaw: f.yaw,
    }
}

/// Grid tile world frame from the tweened geometry (world unit = 1 vh).
pub fn tile_frame(g: &TileGeom) -> CardFrame {
    CardFrame {
        center: vec3(g.center[0], g.center[1], g.center[2]),
        hx: g.hx,
        hy: g.hy,
        yaw: g.yaw,
    }
}

/// Floor reflection of a tile: mirrored about the tile's own bottom edge,
/// squashed to `carousel.REFL_H` (styles.css `.tile-reflect` height 60%).
pub fn refl_tile_frame(g: &TileGeom) -> CardFrame {
    let f = tile_frame(g);
    let yb = f.center.y - f.hy;
    let cr = cb::REFL_H;
    CardFrame {
        center: vec3(f.center.x, (1.0 + cr) * yb - cr * f.center.y, f.center.z),
        hx: f.hx,
        hy: f.hy * cr,
        yaw: f.yaw,
    }
}

/// Glow quad frame: the tile enlarged by blur + spread (plus AA margin).
/// Caption-chip group geometry from measured text widths: per group
/// `(x, y_top, group_w, box_h, key_box_w)`. Shared by `chip_layout` and
/// `chip_rects` so hit-testing matches the drawing; pure so it can be
/// unit-tested without a GPU context.
pub fn chip_layout_from(
    key_w0: f32,
    desc_w0: f32,
    key_w1: f32,
    desc_w1: f32,
) -> [(f32, f32, f32, f32, f32); 2] {
    let size = crate::tokens::type_::CAPTION_SIZE_H * CANVAS_H;
    let pad_x = crate::tokens::caption::PAD_X * CANVAS_W;
    let pad_y = crate::tokens::caption::PAD_Y * CANVAS_H;
    let y = crate::tokens::caption::BASELINE_Y * CANVAS_H;
    let mut out = [(0.0, 0.0, 0.0, 0.0, 0.0); 2];
    let mut x = crate::tokens::caption::EDGE_PAD * CANVAS_W;
    for (i, (kw, dw)) in [(key_w0, desc_w0), (key_w1, desc_w1)].iter().enumerate() {
        let key_w = (kw + 2.0 * pad_x).max(size);
        let h = chip_box_h(size, pad_y);
        let w = key_w + crate::tokens::caption::GAP_KEY * CANVAS_W + dw;
        out[i] = (x, y, w, h, key_w);
        x += w + crate::tokens::caption::GAP_GROUP * CANVAS_W;
    }
    out
}

/// A logical-px rect `(x, y, w, h)` (hit-test output).
type Rect4 = (f32, f32, f32, f32);

/// One options-menu row: hit rect + text draw origins (logical px).
struct MenuRow {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label_x: f32,
    label_y: f32,
    note_x: f32,
    note_y: f32,
}

/// Menu geometry for one frame: panel rect (post-slide), item rows,
/// and the wrapped Help/About text lines `(line, x, y_top)`.
struct MenuLayout {
    panel: Rect4,
    rows: Vec<MenuRow>,
    text_lines: Vec<(String, f32, f32)>,
}

/// CSS `ease-out` = cubic-bezier(0, 0, 0.58, 1) (styles.css menu
/// animations), evaluated through the ported bezier solver.
pub fn ease_out(t: f32) -> f32 {
    crate::tween::bezier(0.0, 0.0, 0.58, 1.0)(t as f64) as f32
}

pub fn glow_frame(g: &TileGeom, blur: f32, spread: f32) -> CardFrame {
    let f = tile_frame(g);
    // world units: px / CANVAS_H
    let m = (blur + spread + 1.0) / CANVAS_H;
    CardFrame {
        center: f.center,
        hx: f.hx + m,
        hy: f.hy + m,
        yaw: f.yaw,
    }
}

fn quad_corners(f: &CardFrame) -> [Vec3; 4] {
    let (s, c) = (f.yaw.sin(), f.yaw.cos());
    let corner = |lx: f32, ly: f32| -> Vec3 { f.center + vec3(lx * c, ly, -lx * s) };
    [
        corner(-f.hx, f.hy),
        corner(f.hx, f.hy),
        corner(f.hx, -f.hy),
        corner(-f.hx, -f.hy),
    ]
}

/// Point-in-convex-quad test (screen space, y down).
fn point_in_quad(px: f32, py: f32, q: &[Vec2; 4]) -> bool {
    let mut inside = true;
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        let cross = (b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x);
        if cross < 0.0 {
            inside = false;
            break;
        }
    }
    inside
}

/// Flat-colored axis-aligned rect mesh (no texture), positions in the
/// current camera's space.
fn color_rect_mesh(x0: f32, y0: f32, x1: f32, y1: f32) -> Mesh {
    let v = |x: f32, y: f32| Vertex {
        position: vec3(x, y, 0.0),
        uv: vec2(0.0, 0.0),
        color: [255, 255, 255, 255],
        normal: vec4(0.0, 0.0, 1.0, 0.0),
    };
    Mesh {
        vertices: vec![v(x0, y0), v(x1, y0), v(x1, y1), v(x0, y1)],
        indices: vec![0, 1, 2, 0, 2, 3],
        texture: None,
    }
}

/// Build a textured quad mesh from a frame (CPU transform).
/// UV: v=0 at the card's top edge (uploaded images have row 0 = top).
fn quad_mesh(f: CardFrame, alpha: u8, texture: &Texture2D) -> Mesh {
    let corners = quad_corners(&f);
    let v = |p: Vec3, u: f32, vv: f32| Vertex {
        position: p,
        uv: vec2(u, vv),
        color: [255, 255, 255, alpha],
        normal: vec4(0.0, 0.0, 1.0, 0.0),
    };
    Mesh {
        vertices: vec![
            v(corners[0], 0.0, 0.0),
            v(corners[1], 1.0, 0.0),
            v(corners[2], 1.0, 1.0),
            v(corners[3], 0.0, 1.0),
        ],
        indices: vec![0, 1, 2, 0, 2, 3],
        texture: Some(texture.clone()),
    }
}

fn fullscreen_quad(texture: Option<&Texture2D>) -> Mesh {
    let v = |x: f32, y: f32| Vertex {
        position: vec3(x, y, 0.0),
        uv: vec2(x * 0.5 + 0.5, y * 0.5 + 0.5),
        color: [255, 255, 255, 255],
        normal: vec4(0.0, 0.0, 1.0, 0.0),
    };
    Mesh {
        vertices: vec![v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)],
        indices: vec![0, 1, 2, 0, 2, 3],
        texture: texture.cloned(),
    }
}

/// NDC rect with uv 0..1 across it (the letterbox blit).
fn rect_quad(x0: f32, y0: f32, x1: f32, y1: f32, texture: &Texture2D) -> Mesh {
    let v = |x: f32, y: f32, u: f32, vv: f32| Vertex {
        position: vec3(x, y, 0.0),
        uv: vec2(u, vv),
        color: [255, 255, 255, 255],
        normal: vec4(0.0, 0.0, 1.0, 0.0),
    };
    Mesh {
        vertices: vec![
            v(x0, y0, 0.0, 0.0),
            v(x1, y0, 1.0, 0.0),
            v(x1, y1, 1.0, 1.0),
            v(x0, y1, 0.0, 1.0),
        ],
        indices: vec![0, 1, 2, 0, 2, 3],
        texture: Some(texture.clone()),
    }
}

// ---------------------------------------------------------------------------
// Textures
// ---------------------------------------------------------------------------

/// One baked backdrop crop: the entry it belongs to + its RGBA bytes
/// at the current bake bucket (4 bytes/px over
/// CANVAS_W×bake_bucket · CANVAS_H×bake_bucket).
#[derive(Debug, Clone, PartialEq, Eq)]
struct BakedCrop {
    entry: Entry,
    rgba: Vec<u8>,
}

/// On-demand backdrop bake cache — at most TWO live crops (MEMORY_PERF_PLAN
/// item 2, root cause R1): the visible backdrop and, while a channel-switch
/// crossfade runs, its target. The old design kept all 16 backdrops as CPU
/// RGBA permanently (133.7 MB resident at fullscreen bucket 4); the ≤2-entry
/// policy bounds residency to two crops and bakes each entry on first need
/// (`bake_crop_sync`).
///
/// Pure policy state — no GL, no I/O — unit-tested below; the Renderer
/// mirrors the two slots as GPU textures (`backdrop` / `backdrop_b`) and
/// re-uploads only when a slot's crop changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct BakeCache {
    visible: Option<BakedCrop>,
    target: Option<BakedCrop>,
}

impl BakeCache {
    fn new() -> Self {
        Self::default()
    }

    /// Number of live crops (invariant: never more than 2). Test hook —
    /// the Renderer enforces the bound structurally (two slots).
    #[cfg(test)]
    fn live_count(&self) -> usize {
        usize::from(self.visible.is_some()) + usize::from(self.target.is_some())
    }

    /// The visible crop's entry key (None before the first bake).
    fn visible_key(&self) -> Option<&'static str> {
        self.visible.as_ref().map(|c| c.entry.bg_key())
    }

    /// The target crop's entry, if a crossfade is live.
    fn target_entry(&self) -> Option<Entry> {
        self.target.as_ref().map(|c| c.entry)
    }

    /// The target crop's entry key, if a crossfade is live.
    fn target_key(&self) -> Option<&'static str> {
        self.target.as_ref().map(|c| c.entry.bg_key())
    }

    /// RGBA bytes for `entry`'s crop, from either slot (visible first).
    /// Test-only: the crop bytes exist for the GPU upload (the resize
    /// re-bake re-bakes from source, never reading the old bytes back).
    #[cfg(test)]
    fn get(&self, entry: Entry) -> Option<&Vec<u8>> {
        let key = entry.bg_key();
        self.visible
            .as_ref()
            .filter(|c| c.entry.bg_key() == key)
            .or_else(|| self.target.as_ref().filter(|c| c.entry.bg_key() == key))
            .map(|c| &c.rgba)
    }

    /// Install `crop` as the visible backdrop, evicting the previous
    /// visible entry (boot landing, resize re-bake, fade completion).
    /// The target slot is left untouched — a fade in flight keeps its
    /// target, so the ≤2 invariant holds by construction.
    fn set_visible(&mut self, crop: BakedCrop) {
        self.visible = Some(crop);
    }

    /// Install the crossfade target (first mix frame of a fade).
    fn set_target(&mut self, crop: BakedCrop) {
        self.target = Some(crop);
    }

    /// Move the target crop to the visible slot, evicting the previous
    /// visible entry. Used at fade completion (the target becomes the
    /// visible backdrop) and when a new fade starts before the previous
    /// one completed (the outgoing entry — already live as the target —
    /// becomes the new visible without re-baking). No-op without a
    /// target.
    fn promote_target(&mut self) {
        if let Some(t) = self.target.take() {
            self.visible = Some(t);
        }
    }
}

/// Bake one entry's backdrop crop on demand at `bucket`× the logical
/// screen (MEMORY_PERF_PLAN item 2 — the old code baked all 16 up
/// front and on every resize). Daytime maps to bg_day.png (the
/// baseline source, as in `set_backdrop_entry`/`apply_pending_bake`);
/// every other entry to its bg/<key>.jpg photo. Synchronous by design:
/// the crossfade path needs the crop inside a frame, and the photos
/// are small bundled assets (~40–260 KB JPEGs, one 5 MB PNG). A
/// missing/undecodable asset panics — same policy as the startup bake
/// (a broken install, not a runtime path).
fn bake_crop_sync(entry: Entry, bucket: u32) -> BakedCrop {
    let (bw, bh) = (CANVAS_W as u32 * bucket, CANVAS_H as u32 * bucket);
    let img = if entry == Entry::Daytime {
        decode_image_sync("assets/bg_day.png")
    } else {
        decode_image_sync(&format!("assets/bg/{}.jpg", entry.bg_key()))
    };
    BakedCrop {
        entry,
        rgba: bake_backdrop_rgba(&img, bw, bh),
    }
}

fn bake_backdrop_rgba(img: &Image, w: u32, h: u32) -> Vec<u8> {
    let (iw, ih) = (img.width as f32, img.height as f32);
    let water_y = (h as f32 * WATERLINE_Y).round() as u32;
    let crop = (
        crate::tokens::BACKDROP_CROP_TOP,
        crate::tokens::BACKDROP_CROP_BOTTOM,
    );
    let mut scale = water_y as f32 / ((crop.1 - crop.0) * ih);
    let mut sw = w as f32 / scale;
    let mut sh = water_y as f32 / scale;
    let mut sy = crop.0 * ih;
    if sw > iw {
        sw = iw;
        scale = w as f32 / iw;
        sh = (water_y as f32 / scale).min(ih);
        sy = ((crop.0 + crop.1) / 2.0) * ih - sh / 2.0;
    }
    sy = sy.clamp(0.0, ih - sh);
    let sx = (iw - sw) / 2.0;

    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    for dy in 0..water_y {
        for dx in 0..w {
            let u = sx + (dx as f32 + 0.5) * sw / w as f32;
            let v = sy + (dy as f32 + 0.5) * sh / water_y as f32;
            let px = bilinear(img, u.clamp(0.0, iw - 1.0), v.clamp(0.0, ih - 1.0));
            let o = ((dy as usize) * w as usize + dx as usize) * 4;
            out[o..o + 4].copy_from_slice(&px);
        }
    }
    // Below the waterline: never sampled by the water shader (the mirror
    // clamps to rows above it); fill with the base color for safety.
    for dy in water_y..h {
        for dx in 0..w {
            let o = ((dy as usize) * w as usize + dx as usize) * 4;
            out[o..o + 4].copy_from_slice(&[16, 19, 28, 255]);
        }
    }
    out
}

/// Load a JPEG photo (macroquad's built-in image loading only supports
/// png/tga; the channel photos are the production JPEG backdrops).
async fn load_jpeg(path: &str) -> Result<Image, String> {
    let bytes = load_file(path)
        .await
        .map_err(|e| format!("{path}: {e:?}"))?;
    let img = image::load_from_memory(&bytes)
        .map_err(|e| format!("{path}: {e}"))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    Ok(Image {
        width: w as u16,
        height: h as u16,
        bytes: img.into_raw(),
    })
}

/// Synchronous PNG/JPEG decode for the on-demand backdrop bake path
/// (item 2 — the startup path uses macroquad's async loaders). Same
/// panic policy as `bake_tiles`: the assets are bundled, so a missing
/// or undecodable file is a broken install, not a runtime path.
fn decode_image_sync(path: &str) -> Image {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e:?}"));
    let img = image::load_from_memory(&bytes)
        .unwrap_or_else(|e| panic!("{path}: {e}"))
        .to_rgba8();
    let (w, h) = img.dimensions();
    Image {
        width: w as u16,
        height: h as u16,
        bytes: img.into_raw(),
    }
}

/// Tile supersampling factor for a bake bucket (MEMORY_PERF_PLAN item
/// 4): 2×bucket, capped at 4×. Tiles draw at ~86×71 logical px behind
/// a glow — 4× is already 4× supersampled — while the old uncapped
/// 2×bucket baked 691×566 tiles at bucket 4 (~25 MB of GPU across
/// all 16). Buckets 1–2 are unchanged (f = 2, 4), so the frozen
/// 480×272 baselines stay byte-identical (shot mode runs at bucket
/// 1); buckets 3–4 bake 345×282 (~6.2 MB). Pure — unit-tested.
fn tile_factor(bucket: u32) -> f32 {
    (2.0 * bucket as f32).min(4.0)
}

/// Cover-crop a photo to the card aspect at up to 4× the logical card
/// size (CSS `.tile img { object-fit: cover }`; the bucket keeps tiles
/// sharp on supersampled scene RTs, capped by `tile_factor`).
fn bake_tile(img: &Image, bucket: u32) -> Texture2D {
    let card_w = cb::CARD_W * CANVAS_W;
    let card_h = cb::CARD_H * CANVAS_H;
    let f = tile_factor(bucket);
    let (w, h) = ((card_w * f).round() as u32, (card_h * f).round() as u32);
    let (iw, ih) = (img.width as f32, img.height as f32);
    let target_ar = w as f32 / h as f32;
    let (sw, sh) = if iw / ih > target_ar {
        (ih * target_ar, ih)
    } else {
        (iw, iw / target_ar)
    };
    let sx = (iw - sw) / 2.0;
    let sy = (ih - sh) / 2.0;
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    for dy in 0..h {
        for dx in 0..w {
            let u = sx + (dx as f32 + 0.5) * sw / w as f32;
            let v = sy + (dy as f32 + 0.5) * sh / h as f32;
            let px = bilinear(img, u.clamp(0.0, iw - 1.0), v.clamp(0.0, ih - 1.0));
            let o = ((dy as usize) * w as usize + dx as usize) * 4;
            out[o..o + 4].copy_from_slice(&px);
        }
    }
    Texture2D::from_rgba8(w as u16, h as u16, &out)
}

fn bilinear(img: &Image, u: f32, v: f32) -> [u8; 4] {
    let x0 = u.floor() as u32;
    let y0 = v.floor() as u32;
    let x1 = (x0 + 1).min(img.width as u32 - 1);
    let y1 = (y0 + 1).min(img.height as u32 - 1);
    let fx = u - x0 as f32;
    let fy = v - y0 as f32;
    let at = |x: u32, y: u32, c: usize| {
        img.bytes[((y as usize) * img.width as usize + x as usize) * 4 + c] as f32
    };
    let mut out = [0u8; 4];
    for (c, o) in out.iter_mut().enumerate() {
        let a = at(x0, y0, c) * (1.0 - fx) + at(x1, y0, c) * fx;
        let b = at(x0, y1, c) * (1.0 - fx) + at(x1, y1, c) * fx;
        *o = (a * (1.0 - fy) + b * fy).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// Blurred-rect shadow texture reproducing the DOM box-shadow
/// `0 8px 40px rgba(0,0,0,0.6)` (cards3d.ts `buildShadowTex`): a filled
/// square blurred with a Gaussian of σ ≈ blur/2 scaled to the texture,
/// margins = blur radius in card-local units.
const SHADOW_S: usize = 256;

fn bake_shadow_texture(view_h: f32) -> Texture2D {
    Texture2D::from_rgba8(SHADOW_S as u16, SHADOW_S as u16, &bake_shadow_rgba(view_h))
}

fn bake_shadow_rgba(view_h: f32) -> Vec<u8> {
    const S: usize = SHADOW_S;
    let p = 40.0 / view_h / np::SIZE;
    let enlarge = 1.0 + 2.0 * p;
    let card_px = S as f32 / enlarge;
    let sigma = (20.0 / view_h / np::SIZE) * S as f32 / enlarge;

    let mut a = vec![0.0f32; S * S];
    let m0 = ((S as f32 - card_px) / 2.0).round() as usize;
    let m1 = m0 + card_px.round() as usize;
    for y in m0..m1 {
        for x in m0..m1 {
            a[y * S + x] = 0.6;
        }
    }
    // Separable Gaussian blur (radius 3σ).
    let radius = sigma.ceil() as usize * 3;
    let mut kernel = vec![0.0f32; 2 * radius + 1];
    let mut sum = 0.0;
    for (i, k) in kernel.iter_mut().enumerate() {
        let x = i as f32 - radius as f32;
        *k = (-x * x / (2.0 * sigma * sigma)).exp();
        sum += *k;
    }
    for k in kernel.iter_mut() {
        *k /= sum;
    }
    let mut tmp = vec![0.0f32; S * S];
    let mut blurred = vec![0.0f32; S * S];
    for y in 0..S {
        for x in 0..S {
            let mut acc = 0.0;
            for (i, k) in kernel.iter().enumerate() {
                let sx = x as i64 + i as i64 - radius as i64;
                if sx >= 0 && (sx as usize) < S {
                    acc += a[y * S + sx as usize] * k;
                }
            }
            tmp[y * S + x] = acc;
        }
    }
    for y in 0..S {
        for x in 0..S {
            let mut acc = 0.0;
            for (i, k) in kernel.iter().enumerate() {
                let sy = y as i64 + i as i64 - radius as i64;
                if sy >= 0 && (sy as usize) < S {
                    acc += tmp[sy as usize * S + x] * k;
                }
            }
            blurred[y * S + x] = acc;
        }
    }
    let mut rgba = vec![0u8; S * S * 4];
    for (i, alpha) in blurred.iter().enumerate() {
        rgba[i * 4 + 3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text-block layout calibration (Phase 8): the CSS-flow baselines
    /// must land on the values measured from the reference shots
    /// (title ink baseline ≈ 208, rule ≈ 213.5, second ≈ 227.5 at
    /// 480×272) — the gate that the token transcription is faithful.
    #[test]
    fn np_text_layout_matches_reference_measurements() {
        let s_t = type_::NP_TITLE_SIZE_H * CANVAS_H;
        let s_b = type_::NP_BODY_SIZE_H * CANVAS_H;
        let l = np_text_layout_from(np_text::MAX_W * CANVAS_W, s_t, s_b);
        assert!((l.title_y - 207.7).abs() < 1.0, "title {}", l.title_y);
        assert!((l.rule_y - 213.6).abs() < 1.0, "rule {}", l.rule_y);
        assert!((l.second_y - 227.5).abs() < 1.0, "second {}", l.second_y);
        // Box: right edge at (1 − rightMargin)·W = 456, capped width.
        assert!((l.box_x + l.box_w - (1.0 - np_text::RIGHT_MARGIN) * CANVAS_W).abs() < 1e-3);
        assert!((l.box_w - np_text::MAX_W * CANVAS_W).abs() < 1e-3);
    }

    /// Empty-library card (`.empty-card`): the centered flex column
    /// stacks logo → sub → button → hint in order, the button is
    /// horizontally centered, and the whole stack fits the canvas.
    #[test]
    fn empty_card_layout_is_centered_and_ordered() {
        let l = empty_card_layout(80.0);
        assert!(l.logo_base_y < l.sub_base_y, "logo above sub");
        assert!(l.sub_base_y < l.btn_base_y, "sub above button");
        assert!(l.btn_base_y < l.hint_base_y, "button above hint");
        // Button horizontally centered with the CSS padding box.
        assert!((l.btn.0 + l.btn.2 / 2.0 - CANVAS_W / 2.0).abs() < 1e-3);
        // The stack fits: top margin > 0, hint baseline inside canvas.
        let logo_top = l.logo_base_y
            - np_text::BASELINE_INSET * (type_::TITLE_SIZE_H * CANVAS_H * empty::LOGO_SCALE);
        assert!(logo_top > 0.0, "stack overflows the top: {logo_top}");
        assert!(l.hint_base_y < CANVAS_H);
    }

    /// Update card (`.update-card`): centered 36dvw panel; the bar
    /// spans the panel inner width between the label and the cancel
    /// row; the errors line grows the panel by exactly its row +
    /// margin.
    #[test]
    fn update_card_layout_centered_bar_within_panel() {
        let l = update_card_layout(false);
        let (x, y, w, h) = l.card;
        assert!((w - update::CARD_W * CANVAS_W).abs() < 1e-3);
        assert!((x + w / 2.0 - CANVAS_W / 2.0).abs() < 1e-3);
        assert!(x > 0.0 && y > 0.0 && x + w < CANVAS_W && y + h < CANVAS_H);
        let (bx, by, bw, bh) = l.bar;
        assert!((bw - (w - 2.0 * update::PAD_X * CANVAS_W)).abs() < 1e-3);
        assert!(bx >= x && bx + bw <= x + w);
        assert!(by > l.label_base_y && by + bh < l.cancel_base_y);
        // Errors line: the panel grows by its row + bottom margin; the
        // vertical centering shifts the whole card up by half of that,
        // so the cancel baseline moves by row/2 (both halves verified).
        let l2 = update_card_layout(true);
        let row =
            np_text::LINE_H * (type_::SMALL_SIZE_H * CANVAS_H) + update::ERR_MARGIN_Y * CANVAS_H;
        assert!((l2.cancel_base_y - l.cancel_base_y - row / 2.0).abs() < 1e-3);
        assert!((l2.card.3 - h - row).abs() < 1e-3);
    }

    /// Contract test for the baked shadow (replaces the earlier manual
    /// dump): the alpha profile must reproduce the DOM box-shadow
    /// `0 8px 40px rgba(0,0,0,.6)` — peak ≈ 0.6·255 at the center, near
    /// zero at the margins, symmetric, and monotonically decaying from
    /// the card body to the edge. Deterministic: no filesystem side
    /// effects.
    #[test]
    fn shadow_bake_alpha_profile() {
        let rgba = bake_shadow_rgba(crate::tokens::CANVAS_H);
        let at = |x: usize| rgba[128 * 256 * 4 + x * 4 + 3] as i32;
        // Peak ≈ 0.6 alpha at the center of the card body.
        assert!(
            (at(128) - 153).abs() <= 2,
            "center alpha {} expected ≈153",
            at(128)
        );
        // Margins (blur radius in texture px) fade to near zero.
        assert!(at(0) <= 8, "edge alpha {} expected ≈0", at(0));
        // Symmetric about the center.
        for d in [40usize, 80, 100] {
            assert!(
                (at(128 - d) - at(128 + d)).abs() <= 3,
                "asymmetry at ±{d}: {} vs {}",
                at(128 - d),
                at(128 + d)
            );
        }
        // Monotone decay from the card edge outward (no ringing).
        for x in (129..255).step_by(4) {
            assert!(
                at(x) <= at(x - 4) + 1,
                "non-monotone alpha at x={x}: {} > {}",
                at(x),
                at(x - 4)
            );
        }
    }

    #[test]
    fn text_raster_tracks_the_rt_pixel_size() {
        // Phase 7 sharpness fix: 1:1 atlas→RT sampling at the
        // supersampled sizes (the old fixed 96·rt_scale over-rasterized
        // and blurred under bilinear without mipmaps).
        assert_eq!(raster_px(16.0, 6.0), 96); // clock/name at max RT scale (6× cap)
        assert_eq!(raster_px(6.0, 4.0), 32); // body text, floor
        assert_eq!(raster_px(4.0, 1.0), 32); // caption at 1× (floor)
        assert_eq!(raster_px(16.0, 1.0), 32); // name at 1× (floor, not 96)
        assert_eq!(raster_px(16.0, 100.0), 1024); // cap bounds atlas pressure
    }

    /// Render-target sizing (perf plan Item 5): the scene RT follows the
    /// supersampling factor; the reflection RT is 1:1 below scale 2 (the
    /// frozen 480×272 baselines stay pixel-exact) and half resolution per
    /// axis from scale 2 up. Pure function — no GL context.
    #[test]
    fn rt_dims_baseline_gate_and_cap() {
        // Baseline window: both RTs 480×272 (shot mode is a no-op here).
        assert_eq!(rt_dims(1.0), ((480, 272), (480, 272)));
        // Just below the halving gate: reflection stays full-res.
        assert_eq!(rt_dims(1.99), ((955, 541), (955, 541)));
        // At the gate: scene 960×544, reflection halves to 480×272.
        assert_eq!(rt_dims(2.0), ((960, 544), (480, 272)));
        // 1080p fullscreen fit ≈ 3.97: scene 1906×1080, reflection 953×540.
        assert_eq!(rt_dims(3.97), ((1906, 1080), (953, 540)));
        // The 6× cap: scene 2880×1632 (≈18.8 MB RGBA), reflection 1440×816.
        assert_eq!(rt_dims(6.0), ((2880, 1632), (1440, 816)));
        // Degenerate scale never yields a zero-sized RT.
        assert_eq!(rt_dims(0.0), ((1, 1), (1, 1)));
    }

    /// Fixed-px hairlines (PWA parity): CSS border/shadow px do not scale
    /// with the viewport, so strokes are divided by the RT supersampling
    /// factor. Baseline scale 1 is the identity (frozen shots unchanged);
    /// any other scale renders the value at `css_px` window px. Pure.
    #[test]
    fn fixed_px_holds_window_px_width_and_preserves_baseline() {
        // rt_scale 1 (the frozen 480×272 baseline): exact identity.
        assert_eq!(fixed_px(1.0, 1.0), 1.0);
        assert_eq!(fixed_px(2.0, 1.0), 2.0);
        // 1080p fullscreen fit ≈ 3.97: a 1-CSS-px border is a quarter
        // logical px ≈ 1 window px (the old literal 1.0 was ≈4 px).
        let s = 1080.0f32 / 272.0;
        assert!((fixed_px(1.0, s) * s - 1.0).abs() < 1e-5);
        assert!((fixed_px(2.0, s) * s - 2.0).abs() < 1e-5);
        // The 6× cap: still ≈1 window px per CSS px.
        assert!((fixed_px(1.0, 6.0) * 6.0 - 1.0).abs() < 1e-5);
        // Degenerate scale is guarded: finite, positive, never NaN/Inf.
        let z = fixed_px(1.0, 0.0);
        assert!(z.is_finite() && z > 0.0);
    }

    fn crop(entry: Entry, byte: u8) -> BakedCrop {
        BakedCrop {
            entry,
            rgba: vec![byte; 4],
        }
    }

    /// ≤2-entry bake policy (perf plan Item 2 / R1): the cache holds the
    /// visible crop plus, while a crossfade runs, its target — never more.
    #[test]
    fn bake_cache_never_exceeds_two_live_crops() {
        let mut c = BakeCache::new();
        assert_eq!(c.live_count(), 0);
        c.set_visible(crop(Entry::Daytime, 1));
        assert_eq!(c.live_count(), 1);
        assert_eq!(c.visible_key(), Some("day"));
        // A fade starts: the target joins — 2 live, the invariant cap.
        c.set_target(crop(Entry::Evening, 2));
        assert_eq!(c.live_count(), 2);
        assert_eq!(c.target_key(), Some("evening"));
        // Replacing either slot swaps in place; the count never grows.
        c.set_target(crop(Entry::Night, 3));
        assert_eq!(c.live_count(), 2);
        c.set_visible(crop(Entry::Morning, 4));
        assert_eq!(c.live_count(), 2);
        assert_eq!(c.visible_key(), Some("morning"));
        // Both slots are reachable by entry key (visible first).
        assert_eq!(c.get(Entry::Morning), Some(&vec![4u8; 4]));
        assert_eq!(c.get(Entry::Night), Some(&vec![3u8; 4]));
        assert_eq!(c.get(Entry::Daytime), None);
    }

    /// Fade completion promotes the target to the visible slot and evicts
    /// the outgoing entry (2 live → 1).
    #[test]
    fn bake_cache_fade_completion_evicts_the_outgoing_entry() {
        let mut c = BakeCache::new();
        c.set_visible(crop(Entry::Morning, 1));
        c.set_target(crop(Entry::Evening, 2));
        assert_eq!(c.live_count(), 2);
        c.promote_target();
        assert_eq!(c.live_count(), 1);
        assert_eq!(c.visible_key(), Some("evening"));
        assert_eq!(c.target_key(), None);
        // The promoted crop's bytes survive the move (no re-bake).
        assert_eq!(c.get(Entry::Evening), Some(&vec![2u8; 4]));
    }

    /// Resize re-bake (`apply_pending_bake`) re-bakes the live set in
    /// place: the visible entry keeps its slot, a live target keeps its
    /// slot, and with no fade the cache holds exactly one crop.
    #[test]
    fn bake_cache_resize_rebake_keeps_the_live_set() {
        let mut c = BakeCache::new();
        c.set_visible(crop(Entry::Daytime, 1));
        // Re-bake the visible crop at the new bucket (different bytes):
        // same slot, same key, fresh bytes.
        c.set_visible(crop(Entry::Daytime, 9));
        assert_eq!(c.live_count(), 1);
        assert_eq!(c.visible_key(), Some("day"));
        assert_eq!(c.get(Entry::Daytime), Some(&vec![9u8; 4]));
        // A fade in flight across the re-bake: both slots re-baked.
        c.set_target(crop(Entry::Evening, 2));
        c.set_visible(crop(Entry::Daytime, 8));
        c.set_target(crop(Entry::Evening, 7));
        assert_eq!(c.live_count(), 2);
        assert_eq!(c.get(Entry::Daytime), Some(&vec![8u8; 4]));
        assert_eq!(c.get(Entry::Evening), Some(&vec![7u8; 4]));
        // Promote with no target is a no-op (never panics, never grows).
        c.promote_target();
        assert_eq!(c.visible_key(), Some("evening"));
        let mut empty = BakeCache::new();
        empty.promote_target();
        assert_eq!(empty.live_count(), 0);
        assert_eq!(empty.visible_key(), None);
    }

    #[test]
    fn menu_easing_matches_css_ease_out() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        let mid = ease_out(0.5);
        assert!(mid > 0.5 && mid < 1.0, "ease-out must lead linear: {mid}");
    }

    fn card(id: usize, x: f32, y: f32, scale: f32, tilt: f32) -> CardState {
        let v = crate::scene::TweenVals {
            x,
            y,
            scale,
            tilt,
            opacity: 1.0,
        };
        CardState {
            id,
            k: 0,
            from: v,
            to: v,
            cur: v,
            t0: 0.0,
        }
    }

    #[test]
    fn reflection_is_mirrored_and_squashed_about_the_base() {
        let cam = CardCamera::new(480.0 / 272.0);
        let st = card(0, 0.4, 0.51, 1.0, 0.0);
        let f = card_frame(&cam, &st);
        let r = refl_frame(&cam, &st);
        let yb = f.center.y - f.hy;
        // Base is shared: the reflection's top edge touches the card base.
        assert!((r.center.y + r.hy - yb).abs() < 1e-6);
        // Squashed by cardReflect.
        assert!((r.hy - f.hy * water::CARD_REFLECT).abs() < 1e-6);
        // x and yaw unchanged.
        assert!((r.center.x - f.center.x).abs() < 1e-6);
        assert!((r.yaw - f.yaw).abs() < 1e-6);
    }

    #[test]
    fn shadow_enlarged_by_blur_margin_and_offset_down() {
        let cam = CardCamera::new(480.0 / 272.0);
        let st = card(0, 0.4, 0.51, 1.0, 0.0);
        let f = card_frame(&cam, &st);
        let s = shadow_frame(&cam, &st);
        let pad = 40.0 / CANVAS_H / np::SIZE;
        assert!((s.hx - f.hx * (1.0 + 2.0 * pad)).abs() < 1e-6);
        assert!((f.center.y - s.center.y - (8.0 / CANVAS_H)).abs() < 1e-6);
    }

    #[test]
    fn yaw_rotation_matches_three_js_convention() {
        let cam = CardCamera::new(480.0 / 272.0);
        let st = card(0, 0.4, 0.51, 1.0, 90.0);
        let f = card_frame(&cam, &st);
        // 90 deg yaw: the card's width axis points along -z.
        let (s, c) = (f.yaw.sin(), f.yaw.cos());
        let right = vec3(c, 0.0, -s);
        assert!((right.z + 1.0).abs() < 1e-6);
    }

    #[test]
    fn dim_frame_scales_about_the_viewport_center_anchor() {
        let cam = CardCamera::new(480.0 / 272.0);
        let anchor = cam.world_at_screen(0.5, 0.5);
        let st = card(0, 0.23 * (480.0 / 272.0), 0.51, 1.0, 0.0);
        let f = card_frame(&cam, &st);
        let d = dim_frame(&f, anchor, cam.aspect, np_dim::SCALE);
        // Anchor is a fixed point; distances shrink by the scale.
        let before = f.center - anchor;
        let after = d.center - anchor;
        assert!((after.x - before.x * np_dim::SCALE).abs() < 1e-6);
        assert!((after.y - before.y * np_dim::SCALE).abs() < 1e-6);
        assert!((d.hx - f.hx * np_dim::SCALE).abs() < 1e-6);
    }

    #[test]
    fn tile_reflection_mirrors_about_the_tile_base() {
        let g = TileGeom {
            entry: Entry::Shuffle,
            row: 0,
            col_off: 0.0,
            center: [0.0, -0.15, 0.0],
            hx: 0.15,
            hy: 0.13,
            yaw: 0.0,
            opacity: 1.0,
            selected: false,
            reflect: true,
        };
        let f = tile_frame(&g);
        let r = refl_tile_frame(&g);
        let yb = f.center.y - f.hy;
        assert!((r.center.y + r.hy - yb).abs() < 1e-6);
        assert!((r.hy - f.hy * cb::REFL_H).abs() < 1e-6);
    }

    #[test]
    fn chip_layout_is_ordered_and_on_canvas() {
        // Measured widths stand in for the font metrics (Esc/Back, Enter/Select).
        let l = chip_layout_from(14.0, 18.0, 20.0, 22.0);
        let (x0, y0, w0, h0, kw0) = l[0];
        let (x1, y1, w1, h1, kw1) = l[1];
        assert!((y0 - y1).abs() < 1e-6, "same row");
        assert!(x0 > 0.0 && x0 < CANVAS_W);
        assert!(x1 > x0 + w0, "groups do not overlap");
        assert!(x1 + w1 < CANVAS_W, "second group fits on canvas");
        assert!(kw0 > 0.0 && kw1 > kw0, "Enter cap wider than Esc");
        assert!(w0 > kw0 && w1 > kw1, "group includes the description");
        assert!(h0 > 0.0 && (h0 - h1).abs() < 1e-6);
        assert!(y0 + h0 <= CANVAS_H + 1.0, "chips sit above the bottom edge");
    }

    #[test]
    fn chip_text_sits_inside_the_key_box() {
        // `draw_text` takes a baseline while the box is placed by its top:
        // the CSS line-box metrics must reconcile them, or the key glyph
        // lands on top of the box border (the misalignment bug).
        let size = crate::tokens::type_::CAPTION_SIZE_H * CANVAS_H;
        let pad_y = caption::PAD_Y * CANVAS_H;
        let y_top = caption::BASELINE_Y * CANVAS_H;
        let h = chip_box_h(size, pad_y);
        assert!(
            (h - (size + 2.0 * pad_y)).abs() < 1e-6,
            "box height = 1em line box + padding"
        );
        let kb = chip_key_baseline(y_top, pad_y, size);
        let db = chip_desc_baseline(y_top, h, size);
        // Key ink (ascent above, descent below the baseline) stays inside.
        assert!(
            kb - caption::LINE_ASCENT * size > y_top,
            "key ink below box top"
        );
        assert!(
            kb + caption::LINE_DESCENT * size < y_top + h,
            "key ink above box bottom"
        );
        // Description is centred on the box, not hanging above it.
        assert!(db > y_top + pad_y, "desc sits below the content-box top");
        assert!(
            db + caption::LINE_DESCENT * size < y_top + h,
            "desc ink above box bottom"
        );
        // With `.cap-key` line-height 1 and the row centred, both lines share
        // one baseline (CSS-computed here from the same font metrics).
        assert!(
            (db - kb).abs() < 1e-6,
            "key and desc share the row baseline"
        );
    }

    #[test]
    fn glow_frame_enlarged_by_blur_plus_spread() {
        let g = TileGeom {
            entry: Entry::Daytime,
            row: 1,
            col_off: 0.0,
            center: [0.0, 0.15, 0.0],
            hx: 0.15,
            hy: 0.13,
            yaw: 0.0,
            opacity: 1.0,
            selected: true,
            reflect: false,
        };
        let f = glow_frame(&g, cb::SEL_GLOW2_BLUR, cb::SEL_GLOW2_SPREAD);
        let t = tile_frame(&g);
        let m = (cb::SEL_GLOW2_BLUR + cb::SEL_GLOW2_SPREAD + 1.0) / CANVAS_H;
        assert!((f.hx - t.hx - m).abs() < 1e-6);
    }

    #[test]
    fn point_in_quad_matches_axis_aligned_square() {
        let q = [
            vec2(0.0, 0.0),
            vec2(10.0, 0.0),
            vec2(10.0, 10.0),
            vec2(0.0, 10.0),
        ];
        assert!(point_in_quad(5.0, 5.0, &q));
        assert!(!point_in_quad(15.0, 5.0, &q));
    }

    // ── Item 3: cover cache LRU + decode-time downscale ──────────────

    /// LRU: a cache hit (`touch`) moves the id to MRU, so the next
    /// overflow evicts the true LRU entry — not the touched one. Touching
    /// an unknown id is a no-op.
    #[test]
    fn lru_touch_on_hit_protects_entry() {
        let mut lru = LruOrder::new(3);
        assert_eq!(lru.insert(1), None);
        assert_eq!(lru.insert(2), None);
        assert_eq!(lru.insert(3), None);
        // Touch 1 (cache hit) → 1 becomes MRU; LRU is now 2.
        lru.touch(1);
        // Overflow evicts 2 (the true LRU), keeps 1 and 3.
        assert_eq!(lru.insert(4), Some(2));
        assert_eq!(lru.order, vec![4, 1, 3]);
        // Unknown id: no-op, no duplicate.
        lru.touch(99);
        assert_eq!(lru.order, vec![4, 1, 3]);
    }

    /// LRU: overflow evicts the oldest entries in order and the cap is
    /// respected (100 inserts into a cap-48 cache → 52 evictions, 48 left).
    #[test]
    fn lru_evicts_oldest_on_overflow_and_respects_cap() {
        let mut lru = LruOrder::new(COVER_CACHE_MAX);
        let mut evicted = Vec::new();
        for id in 0..100u64 {
            if let Some(e) = lru.insert(id) {
                evicted.push(e);
            }
        }
        assert_eq!(evicted, (0..52u64).collect::<Vec<_>>());
        assert_eq!(lru.order.len(), COVER_CACHE_MAX);
        // Remaining entries are the most recently inserted, MRU-first.
        assert_eq!(lru.order[0], 99);
        assert_eq!(lru.order[COVER_CACHE_MAX - 1], 52);
    }

    /// LRU: repeatedly-touched ids are never evicted — the live-card case
    /// (a drawn card touches its id every frame, so it is always MRU).
    #[test]
    fn lru_repeatedly_touched_ids_never_evicted() {
        let mut lru = LruOrder::new(4);
        for id in 0..4u64 {
            lru.insert(id);
        }
        // Simulate a live card drawn every frame: id 0 is touched on every
        // round while ids 4..12 cycle through the cache.
        for id in 4..12u64 {
            lru.touch(0);
            lru.insert(id);
        }
        assert!(lru.order.contains(&0), "touched id 0 must survive");
        assert_eq!(lru.order.len(), 4);
    }

    /// LRU: re-inserting an existing id moves it to MRU without
    /// duplicating (the evicted-then-re-decoded path stays consistent).
    #[test]
    fn lru_reinsert_moves_to_mru_without_duplicate() {
        let mut lru = LruOrder::new(2);
        lru.insert(1);
        lru.insert(2);
        lru.touch(1);
        assert_eq!(lru.insert(1), None);
        assert_eq!(lru.order, vec![1, 2]);
    }

    /// Synthetic gradient JPEG (the encoder gets real data to chew on).
    fn make_test_jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::ImageBuffer::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        }));
        let mut bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .expect("jpeg encode in test");
        bytes
    }

    /// Synthetic gradient PNG (lossless: dimensions survive exactly).
    fn make_test_png(w: u32, h: u32) -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::ImageBuffer::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        }));
        let mut bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("png encode in test");
        bytes
    }

    /// cover_rgba: a 1000×800 JPEG downscales to fit within 768 px with
    /// aspect preserved (768×614), RGBA buffer matches the dims.
    #[test]
    fn cover_rgba_downscales_large_jpeg() {
        let (w, h, rgba) = cover_rgba(&make_test_jpeg(1000, 800)).expect("valid jpeg");
        assert_eq!((w, h), (768, 614));
        assert!(w <= COVER_MAX_EDGE as u16 && h <= COVER_MAX_EDGE as u16);
        assert_eq!(rgba.len(), (w as usize) * (h as usize) * 4);
    }

    /// cover_rgba: sources within the cap pass through unchanged.
    #[test]
    fn cover_rgba_leaves_small_images_unchanged() {
        let (w, h, rgba) = cover_rgba(&make_test_png(300, 300)).expect("valid png");
        assert_eq!((w, h), (300, 300));
        assert_eq!(rgba.len(), 300 * 300 * 4);
    }

    /// cover_rgba: undecodable bytes → None (placeholder path), including
    /// the empty-bytes case `cover_for` guards before decoding.
    #[test]
    fn cover_rgba_rejects_garbage() {
        assert!(cover_rgba(b"this is not an image").is_none());
        assert!(cover_rgba(&[]).is_none());
    }

    // ---- perf item 6: text-measurement cache (headless) ------------------

    /// Probe helper: one request through the generic cache with a
    /// counter-style mock measurer (real measurement needs font + GL).
    fn probe(
        map: &mut std::collections::HashMap<MeasureKey, f32>,
        key: MeasureKey,
        measurements: &mut usize,
        width: f32,
    ) -> f32 {
        measure_cached(map, key, || {
            *measurements += 1;
            width
        })
    }

    fn key(font: FontId, raster: u16, size: f32, text: &'static str) -> MeasureKey {
        MeasureKey {
            font,
            raster,
            size,
            text,
        }
    }

    /// Hit/miss: N identical requests measure exactly once, and every
    /// later request returns the stored width (never re-measures).
    #[test]
    fn measure_cache_measures_each_key_once() {
        let mut map = std::collections::HashMap::new();
        let mut n = 0;
        for _ in 0..10 {
            assert_eq!(
                probe(&mut map, key(FontId::Name, 32, 4.08, "Esc"), &mut n, 11.5),
                11.5
            );
        }
        assert_eq!(n, 1, "10 identical requests must measure once");
        assert_eq!(map.len(), 1);
    }

    /// Key distinctness: different label / font / raster / logical size
    /// each get their own entry; a repeat of any of them hits and keeps
    /// the original width (the mock's new value never surfaces).
    #[test]
    fn measure_cache_keys_are_distinct() {
        let mut map = std::collections::HashMap::new();
        let mut n = 0;
        assert_eq!(
            probe(&mut map, key(FontId::Name, 32, 4.0, "Esc"), &mut n, 10.0),
            10.0
        );
        assert_eq!(
            probe(&mut map, key(FontId::Name, 32, 4.0, "Enter"), &mut n, 12.0),
            12.0
        );
        assert_eq!(
            probe(&mut map, key(FontId::Caption, 32, 4.0, "Esc"), &mut n, 14.0),
            14.0
        );
        assert_eq!(
            probe(&mut map, key(FontId::Name, 64, 4.0, "Esc"), &mut n, 16.0),
            16.0
        );
        assert_eq!(
            probe(&mut map, key(FontId::Name, 32, 8.0, "Esc"), &mut n, 18.0),
            18.0
        );
        // Repeats: hits — first stored width comes back, no new measurement.
        assert_eq!(
            probe(&mut map, key(FontId::Name, 32, 4.0, "Esc"), &mut n, 99.0),
            10.0
        );
        assert_eq!(
            probe(&mut map, key(FontId::Caption, 32, 4.0, "Esc"), &mut n, 99.0),
            14.0
        );
        assert_eq!(n, 5);
        assert_eq!(map.len(), 5);
    }

    /// Bounded growth: the entire static chip vocabulary — grid chips,
    /// the NP idle/pending chip sets in every play/favourite state, the
    /// import chip, the empty-card constants, the 16 channel names, and
    /// both tracked-logo renders — fits in ≤ 60 entries at one raster
    /// size. That is why the cache needs no eviction (distinct raster
    /// sizes seen in a session multiply this by a small constant; see
    /// `Renderer::text_widths`).
    #[test]
    fn measure_cache_bounded_by_static_chip_vocabulary() {
        use crate::npview::NpView;
        let mut map = std::collections::HashMap::new();
        let mut n = 0;
        let cap = type_::CAPTION_SIZE_H * CANVAS_H;
        let body = type_::BODY_SIZE_H * CANVAS_H;
        let small = type_::SMALL_SIZE_H * CANVAS_H;
        let title = type_::TITLE_SIZE_H * CANVAS_H;
        let logo_empty = title * empty::LOGO_SCALE;
        let logo_update = title * update::LOGO_SCALE;
        // Grid chips (chip_layout).
        for (f, t) in [
            (FontId::Name, "Esc"),
            (FontId::Caption, "Back"),
            (FontId::Name, "Enter"),
            (FontId::Caption, "Select"),
        ] {
            probe(&mut map, key(f, 32, cap, t), &mut n, 1.0);
        }
        // NP chip sets: every playing/favourite/pending combination.
        for playing in [true, false] {
            for favourite in [true, false] {
                for pending in [true, false] {
                    let mut npv = NpView::new(0.0);
                    npv.playing = playing;
                    npv.favourite = favourite;
                    npv.pending = pending;
                    for c in npv.chips(0.0) {
                        probe(&mut map, key(FontId::Name, 32, cap, c.key), &mut n, 1.0);
                        probe(&mut map, key(FontId::Caption, 32, cap, c.desc), &mut n, 1.0);
                    }
                }
            }
        }
        // Import chip + empty-card statics (hit rect + card draw).
        for c in NpView::import_chips() {
            probe(&mut map, key(FontId::Name, 32, cap, c.key), &mut n, 1.0);
            probe(&mut map, key(FontId::Caption, 32, cap, c.desc), &mut n, 1.0);
        }
        probe(&mut map, key(FontId::Name, 32, cap, EMPTY_BTN), &mut n, 1.0);
        probe(
            &mut map,
            key(FontId::Body, 32, body, EMPTY_SUB),
            &mut n,
            1.0,
        );
        probe(
            &mut map,
            key(FontId::Body, 32, small, EMPTY_HINT),
            &mut n,
            1.0,
        );
        // Channel names (draw_name).
        for e in ALL_ENTRIES {
            probe(
                &mut map,
                key(FontId::Name, 32, title, e.name()),
                &mut n,
                1.0,
            );
        }
        // Tracked-logo glyphs, both logo sizes (draw_empty_card + update).
        for logo in [logo_empty, logo_update] {
            let mut rest = EMPTY_LOGO;
            while let Some(c) = rest.chars().next() {
                let (head, tail) = rest.split_at(c.len_utf8());
                probe(&mut map, key(FontId::Name, 32, logo, head), &mut n, 1.0);
                rest = tail;
            }
        }
        assert!(
            map.len() <= 60,
            "static chip vocabulary grew the cache to {} entries",
            map.len()
        );
        assert_eq!(n, map.len(), "every entry must measure exactly once");
    }

    /// On-demand bake (item 2): `bake_crop_sync` produces a full-size
    /// crop whose above-waterline region is photo content (not the
    /// waterline fill color) and whose below-waterline region is the
    /// fill — guards the sync decode path the shot states don't cover
    /// at bucket 1 for every entry.
    #[test]
    fn bake_crop_sync_produces_photo_plus_fill_regions() {
        const W: usize = 480;
        const H: usize = 272;
        const WATER_Y: usize = 150; // round(272 · 0.55)
        const FILL: [u8; 3] = [16, 19, 28];
        for entry in ALL_ENTRIES {
            let crop = bake_crop_sync(entry, 1);
            assert_eq!(crop.rgba.len(), W * H * 4, "{entry:?}: crop size");
            // Photo region: at least one pixel differs from the fill
            // (every channel photo has non-fill content above the
            // waterline).
            let mut non_fill = 0usize;
            for y in 0..WATER_Y {
                for x in 0..W {
                    let o = (y * W + x) * 4;
                    if crop.rgba[o..o + 3] != FILL {
                        non_fill += 1;
                    }
                }
            }
            assert!(
                non_fill > W * WATER_Y / 2,
                "{entry:?}: photo region looks degenerate ({non_fill} non-fill px)"
            );
            // Fill region: exactly the base fill color.
            for y in WATER_Y..H {
                let o = (y * W + 7) * 4;
                assert_eq!(crop.rgba[o..o + 3], FILL, "{entry:?}: fill region");
                assert_eq!(crop.rgba[o + 3], 255, "{entry:?}: fill alpha");
            }
        }
    }

    /// Tile bake factor (MEMORY_PERF_PLAN item 4): 2×bucket, capped at
    /// 4×. Buckets 1–2 unchanged (frozen baselines stay byte-identical
    /// at bucket 1); buckets 3–4 stop growing.
    #[test]
    fn tile_factor_caps_at_4x() {
        assert_eq!(tile_factor(1), 2.0);
        assert_eq!(tile_factor(2), 4.0);
        assert_eq!(tile_factor(3), 4.0);
        assert_eq!(tile_factor(4), 4.0);
        assert_eq!(tile_factor(8), 4.0);
    }
}
