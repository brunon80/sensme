//! Design-token constants, mirrored from the production
//! `contracts/design-tokens/tokens.json` (copy kept at `reference/tokens.json`).
//! All visual values must come from here — never hardcode ad-hoc values
//! (AGENTS.md §6). The `tokens_match_reference_json` test guards drift.

/// Canvas logical size (PSP reference).
pub const CANVAS_W: f32 = 480.0;
pub const CANVAS_H: f32 = 272.0;

/// `layout.waterlineY` — fraction of viewport height from the top.
pub const WATERLINE_Y: f32 = 0.55;

/// `layout.backdropCrop` — vertical band of the photo, fractions of its height.
pub const BACKDROP_CROP_TOP: f32 = 0.2;
pub const BACKDROP_CROP_BOTTOM: f32 = 0.7;

/// Now-playing slot model (`layout.np`). All units are viewport-height
/// fractions (vh), x additionally scaled by the viewport aspect.
pub mod np {
    /// Card size at slot 0, in viewport heights.
    pub const SIZE: f32 = 0.62;
    /// Front card center Y (token-exact at scale 1).
    pub const CENTER_Y: f32 = 0.51;
    /// Overlap of each card over the previous one, fraction of its width.
    pub const OVERLAP: f32 = 0.3;
    /// Front card center X = ANCHOR_X * aspect.
    pub const ANCHOR_X: f32 = 0.23;
    /// Token slot scales (slots 0..=5); beyond that, geometric decay.
    pub const SLOT_SCALES: [f32; 6] = [1.0, 0.55, 0.42, 0.34, 0.28, 0.24];
    /// Token slot opacities (all 1.0 in the reference).
    pub const SLOT_OPACITIES: [f32; 6] = [1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
    /// Outgoing slot (k = -1): glides out left, fading to 0.
    pub const PREV_CENTER_X: f32 = -0.04;
    pub const PREV_SCALE: f32 = 0.55;
    pub const PREV_OPACITY: f32 = 0.0;
    /// Staged (pending) candidate scale at slot 0.
    pub const PENDING_SCALE: f32 = 0.72;
    /// Waterline floor exponent: bottom offset scales with scale^FLOOR_EXP.
    pub const FLOOR_EXP: f32 = 2.0;
    /// Geometric-decay floor for far slot scales.
    pub const MIN_SCALE: f32 = 0.09;
    /// Full yaw angle in degrees (reached at TILT_RAMP).
    pub const TILT_DEG: f32 = 42.0;
    /// Slot at which the receding stack reaches full yaw.
    pub const TILT_RAMP: f32 = 6.0;
    /// Front-card yaw as a fraction of TILT_DEG (mirrored, gentle).
    pub const TILT_FRONT: f32 = 0.75;
    /// Yaw foreshortening compensation: fraction of (1/cos - 1).
    pub const TILT_FIX: f32 = 0.55;
    /// Upper bound of the tiltFix compensation factor.
    pub const TILT_FIX_MAX: f32 = 1.35;
}

/// Channel selection grid (`layout.carousel`). Fractions of the viewport:
/// `card.w`/`colGap`/`globe.depth` are vw (× aspect), `card.h`/`rowGap`/
/// `globe.rowCurve` are vh. World unit = 1 viewport height (see
/// `camera::GridCamera`). Ported from `Carousel.tsx` + UI_SPEC §1.
pub mod carousel {
    /// Vertical center of the grid (viewport fraction from the top).
    pub const CENTER_Y: f32 = 0.5;
    /// Card size: w 0.20 vw, h 0.25 vh — wide rectangles (aspect ≈ 1.41,
    /// R-7 capture + R-6 footage), not squares.
    pub const CARD_W: f32 = 0.20;
    pub const CARD_H: f32 = 0.25;
    /// Gaps (never overlap even at selectedScale).
    pub const COL_GAP: f32 = 0.035;
    pub const ROW_GAP: f32 = 0.04;
    /// Selected card scale.
    pub const SELECTED_SCALE: f32 = 1.12;
    /// Token name position (overridden by Carousel.tsx's computed
    /// `bottom: bottomVh − 8` — the PoC uses the computed value).
    #[allow(dead_code)] // token mirror; kept for the drift guard
    pub const NAME_Y: f32 = 0.66;
    /// Tile corner radius, vmin fraction (0.012 · 272 = 3.26 logical px).
    pub const TILE_RADIUS: f32 = 0.012;
    /// Empty channels: dimmed and unselectable (R-2 hint).
    pub const EMPTY_OPACITY: f32 = 0.8;
    /// Globe curvature (Carousel.tsx): columns sit on a cylinder of
    /// radius `persp_vh` viewport heights, seen from `persp_vh` away.
    pub mod globe {
        /// Step rotation per column (deg) — the globe angle.
        pub const STEP_DEG: f32 = 25.0;
        /// Inward card angle per column (deg): `rotY = −col · angleDeg`.
        pub const ANGLE_DEG: f32 = 10.0;
        /// Side columns bow toward the viewer: `z = depth·(1−cosθ)`.
        pub const DEPTH: f32 = 0.12;
        /// Rows bow toward the vertical center (kept under half the row
        /// gap so rows never touch).
        pub const ROW_CURVE: f32 = 0.045;
        /// CSS `perspective: perspVh·100dvh` → eye distance in world units.
        pub const PERSP_VH: f32 = 1.4;
    }
    /// Dark layer between the dimmed now-playing and the grid.
    pub const SCRIM: f32 = 0.35;
    /// Far-column dimming: `1 − min(2,|col|) · 0.12`.
    pub const FAR_DIM: f32 = 0.12;
    /// Tile border (styles.css `.tile img`): 2px white 0.7 + soft glow
    /// `0 0 8px 1px rgba(255,255,255,.35)`; selected: 2px `tileBorder`
    /// plus `0 0 10px 2px rgba(255,255,255,.85)` and `0 0 34px 8px tileGlow`.
    /// CSS border/shadow px are fixed in *window* px (they never scale
    /// with the viewport, unlike the dvh/vw/vmin sizes) — the renderer
    /// divides these by the RT supersampling factor (`render::fixed_px`)
    /// so they keep their PWA width on large windows instead of scaling
    /// with the scene.
    pub const BORDER_W: f32 = 2.0;
    pub const BORDER_ALPHA: f32 = 0.7;
    pub const SEL_BORDER_ALPHA: f32 = 1.0;
    pub const GLOW_BLUR: f32 = 8.0;
    pub const GLOW_SPREAD: f32 = 1.0;
    pub const GLOW_ALPHA: f32 = 0.35;
    pub const SEL_GLOW_BLUR: f32 = 10.0;
    pub const SEL_GLOW_SPREAD: f32 = 2.0;
    pub const SEL_GLOW_ALPHA: f32 = 0.85;
    pub const SEL_GLOW2_BLUR: f32 = 34.0;
    pub const SEL_GLOW2_SPREAD: f32 = 8.0;
    pub const SEL_GLOW2_ALPHA: f32 = 0.55; // color.tileGlow
    /// Bottom-row floor reflection (styles.css `.tile-reflect`): height
    /// 60% of the card, opacity 0.28, mask 0.5 → 0 over 70% of its height.
    pub const REFL_H: f32 = 0.6;
    pub const REFL_OPACITY: f32 = 0.28;
    pub const REFL_MASK_TOP: f32 = 0.5;
    pub const REFL_MASK_END: f32 = 0.7;
    /// Name floor reflection opacity.
    pub const NAME_REFL_OPACITY: f32 = 0.25;
}

/// Empty-library screen (styles.css `.empty-card`/`.empty-logo`/
/// `.empty-sub`/`.empty-btn`/`.empty-hint`; App.tsx `screen === "empty"`).
pub mod empty {
    /// Flex-column gap, vh fraction (`gap: 2dvh`).
    pub const GAP: f32 = 0.02;
    /// Logo: `type.title.sizeH × 2.4`, weight 700, letter-spacing 0.08em.
    /// (The web's weight 700 has no clean-room font counterpart in the
    /// PoC asset set — Semibold 600 stands in, documented at the draw
    /// site; hence no weight constant.)
    pub const LOGO_SCALE: f32 = 2.4;
    pub const LOGO_LS_EM: f32 = 0.08;
    /// Button extra top margin, vh fraction (`margin-top: 2dvh` on top
    /// of the flex gap).
    pub const BTN_MARGIN_Y: f32 = 0.02;
    /// Button padding: 1.2dvh vertical / 2.4dvw horizontal.
    pub const BTN_PAD_Y: f32 = 0.012;
    pub const BTN_PAD_X: f32 = 0.024;
    /// Button background rgba(255,255,255,0.12).
    pub const BTN_BG_A: f32 = 0.12;
    /// Button corner radius in absolute px (`border-radius: 8px` — not
    /// vmin-scaled, verbatim from the CSS). Not reproduced: the
    /// scrim-material rect has no SDF corners (documented at the draw
    /// site). Kept as the token mirror.
    #[allow(dead_code)]
    pub const BTN_RADIUS_PX: f32 = 8.0;
}

/// First-run progress card + subsequent-update indicator (styles.css
/// `.update-scrim`/`.update-card`/`.update-card-logo`/`-label`/`.update-bar`/
/// `-fill`/`-errors`/`-cancel`, `.update-icon`, `.status`; UI_SPEC §4,
/// R-6 7509; `layout.update.*`).
pub mod update {
    /// Card width, vw fraction (`layout.update.cardW` 0.36).
    pub const CARD_W: f32 = 0.36;
    /// Card padding: 3.2dvh vertical / 2.6dvw horizontal.
    pub const PAD_Y: f32 = 0.032;
    pub const PAD_X: f32 = 0.026;
    /// Card corner radius, vmin fraction (1.4vmin). Not reproduced —
    /// the scrim-material panel has no SDF corners (≈3.8 px at
    /// 480×272; documented at the draw site, same class as the glow
    /// skip). Kept as the token mirror.
    #[allow(dead_code)]
    pub const RADIUS_VMIN: f32 = 0.014;
    /// Logo: `type.title.sizeH × 1.6`, letter-spacing 0.08em.
    pub const LOGO_SCALE: f32 = 1.6;
    pub const LOGO_LS_EM: f32 = 0.08;
    /// Label top margin, vh fraction (1.6dvh).
    pub const LABEL_MARGIN_Y: f32 = 0.016;
    /// Bar height, vh fraction (`layout.update.barH` 0.014).
    pub const BAR_H: f32 = 0.014;
    /// Bar corner radius, vmin fraction (`layout.update.barRadius`
    /// 0.007). Not reproduced (plain rect, ≈1.9 px at 480×272); kept
    /// as the token mirror.
    #[allow(dead_code)]
    pub const BAR_RADIUS_VMIN: f32 = 0.007;
    /// Bar margins: 2dvh top / 1.2dvh bottom.
    pub const BAR_MARGIN_TOP: f32 = 0.02;
    pub const BAR_MARGIN_BOTTOM: f32 = 0.012;
    /// barTrack rgba(255,255,255,0.18).
    pub const TRACK_A: f32 = 0.18;
    /// barFill #EAF4FF (rgb channels).
    pub const FILL_RGB: [f32; 3] = [234.0 / 255.0, 244.0 / 255.0, 1.0];
    /// Error/degraded line bottom margin, vh fraction (0.8dvh).
    pub const ERR_MARGIN_Y: f32 = 0.008;
    /// Spin period, s (`@keyframes spin`: 1.2s linear infinite).
    pub const SPIN_S: f64 = 1.2;
}

/// Options menu (`layout.menu`, `color.menuScrim`/`menuPanel`,
/// styles.css `.menu-scrim`/`.menu-panel`/`.menu-item`/`.menu-note`).
pub mod menu {
    /// Panel left edge, vw fraction (panel spans panelLeft..1.0).
    pub const PANEL_LEFT: f32 = 0.45;
    /// Vertical pitch between item rows, vh fraction.
    pub const ITEM_LINE_H: f32 = 0.088;
    /// Scrim color rgba(8,10,14,0.72): rgb channels (0–1) and alpha.
    pub const SCRIM_RGB: [f32; 3] = [8.0 / 255.0, 10.0 / 255.0, 14.0 / 255.0];
    pub const SCRIM_A: f32 = 0.72;
    /// Panel color rgba(10,12,18,0.66).
    pub const PANEL_RGB: [f32; 3] = [10.0 / 255.0, 12.0 / 255.0, 18.0 / 255.0];
    pub const PANEL_A: f32 = 0.66;
    /// Item label color `color.textSecondary` (unselected) /
    /// `color.textPrimary` (selected/hover, styles.css `.menu-item:hover`).
    pub const ITEM_ALPHA: f32 = 0.72;
    /// Note color `color.textTertiary`.
    pub const NOTE_ALPHA: f32 = 0.45;
    /// Note left margin (styles.css `.menu-note`), vw fraction.
    pub const NOTE_GAP: f32 = 0.006;
    /// Help/About text block max width, fraction of the panel width
    /// (styles.css `.menu-text { max-width: 80% }`).
    pub const TEXT_MAX_W: f32 = 0.8;
    /// Help/About line-height multiplier (styles.css `line-height: 1.6`).
    pub const TEXT_LINE_H: f32 = 1.6;
    /// Panel slide-in start offset (styles.css `@keyframes slidein`
    /// `translateX(30%)`), fraction of the panel width.
    pub const SLIDE_FROM: f32 = 0.3;
}

/// Clock furniture (`layout.clock`, `type.clock`; styles.css `.clock`).
pub mod clock {
    /// Top margin, vh fraction.
    pub const TOP_MARGIN: f32 = 0.05;
    /// Right margin, vw fraction.
    pub const RIGHT_MARGIN: f32 = 0.05;
}

/// Now-playing text block (`layout.title`, `type.npTitle`/`npBody`,
/// `color.rule`; styles.css `.np-text`/`.np-title`/`.np-rule`/
/// `.np-second`/`.np-text-reflect`). Phase 8.
pub mod np_text {
    /// `layout.title.baselineY` — CSS `top` anchor for the box.
    pub const BASELINE_Y: f32 = 0.74;
    /// `layout.title.rightMargin` — box right edge = (1 − this)·W.
    pub const RIGHT_MARGIN: f32 = 0.05;
    /// CSS `max-width: 44dvw`.
    pub const MAX_W: f32 = 0.44;
    /// `color.rule` rgba(255,255,255,0.55) alpha.
    pub const RULE_A: f32 = 0.55;
    /// `.np-rule { margin: .4dvh 0 }` (vh fraction).
    pub const RULE_MARGIN: f32 = 0.004;
    /// `.np-text-reflect { opacity: .14 }` (mask fade approximated as
    /// constant alpha — documented PoC approximation).
    pub const REFLECT_A: f32 = 0.14;
    /// `.np-title { text-shadow: 0 1px 8px rgba(0,0,0,.8) }` — single
    /// offset dark pass (no blur, same approximation as name/clock).
    pub const SHADOW_A: f32 = 0.8;
    /// CSS line box model: baseline sits at 0.9·font-size inside the
    /// line (half-leading 0.1 + ascent 0.8 of a 1.2 line-height);
    /// calibrated against the reference shots (title ink baseline
    /// ≈ 208, rule ≈ 213.5, second ≈ 227.5 at 480×272).
    pub const BASELINE_INSET: f32 = 0.9;
    /// Line-height multiplier (CSS `normal` ≈ 1.2 for the reference
    /// font; calibration constant, see the numbers above).
    pub const LINE_H: f32 = 1.2;
}

/// Now-playing dot grid — channel membership furniture (styles.css
/// `.dotgrid`/`.dot`; Three.js-reference furniture, NOT PSP-confirmed,
/// see the Phase 8 report §4.5). Geometry from CSS dvh/dvw values.
pub mod dotgrid {
    /// Top = `clock.topMargin + 4dvh` — extra below the clock margin
    /// (vh fraction).
    pub const TOP_EXTRA: f32 = 0.04;
    /// Dot diameter (1.6dvh, vh fraction).
    pub const DOT: f32 = 0.016;
    /// Grid gap (1.2dvh, vh fraction).
    pub const GAP: f32 = 0.012;
    /// `grid-template-columns: repeat(4, 1fr)`.
    pub const COLS: usize = 4;
    /// Off-dot fill rgba(255,255,255,0.12).
    pub const OFF_A: f32 = 0.12;
}

/// Channel hue table (`color.channelHues`, first hue per channel, in
/// token key order — the dot-grid order). Phase 8.
pub const CHANNEL_HUES: [(&str, [f32; 3]); 13] = [
    (
        "energetic",
        [
            0xE0 as f32 / 255.0,
            0x6A as f32 / 255.0,
            0x6A as f32 / 255.0,
        ],
    ),
    (
        "relax",
        [
            0x6F as f32 / 255.0,
            0xC7 as f32 / 255.0,
            0xE8 as f32 / 255.0,
        ],
    ),
    (
        "upbeat",
        [
            0xE8 as f32 / 255.0,
            0xD2 as f32 / 255.0,
            0x6A as f32 / 255.0,
        ],
    ),
    (
        "mellow",
        [
            0x6F as f32 / 255.0,
            0xA8 as f32 / 255.0,
            0xF0 as f32 / 255.0,
        ],
    ),
    (
        "lounge",
        [
            0x9A as f32 / 255.0,
            0x8C as f32 / 255.0,
            0xF5 as f32 / 255.0,
        ],
    ),
    (
        "emotional",
        [
            0x7C as f32 / 255.0,
            0xC9 as f32 / 255.0,
            0x6F as f32 / 255.0,
        ],
    ),
    (
        "dance",
        [
            0xE0 as f32 / 255.0,
            0x6C as f32 / 255.0,
            0xE0 as f32 / 255.0,
        ],
    ),
    (
        "extreme",
        [
            0xE0 as f32 / 255.0,
            0x6A as f32 / 255.0,
            0x6A as f32 / 255.0,
        ],
    ),
    (
        "morning",
        [
            0xE8 as f32 / 255.0,
            0xD2 as f32 / 255.0,
            0x6A as f32 / 255.0,
        ],
    ),
    (
        "daytime",
        [
            0x6F as f32 / 255.0,
            0xC7 as f32 / 255.0,
            0xE8 as f32 / 255.0,
        ],
    ),
    (
        "evening",
        [
            0xE8 as f32 / 255.0,
            0x9A as f32 / 255.0,
            0x55 as f32 / 255.0,
        ],
    ),
    (
        "night",
        [
            0x6F as f32 / 255.0,
            0xA8 as f32 / 255.0,
            0xF0 as f32 / 255.0,
        ],
    ),
    (
        "midnight",
        [
            0x9A as f32 / 255.0,
            0x8C as f32 / 255.0,
            0xF5 as f32 / 255.0,
        ],
    ),
];

/// Per-channel hue *pairs* (`color.channelHues[i][0..2]`, token key order —
/// the same order as CHANNEL_HUES): the two gradient stops of the web
/// placeholder artwork (`cards3d.ts` `placeholderTexture`, stops 0 / 0.55).
/// Drift-guarded by `placeholder_hues_match_reference_json` in the tests.
pub const CHANNEL_HUE_PAIRS: [([f32; 3], [f32; 3]); 13] = [
    // energetic
    (
        [
            0xE0 as f32 / 255.0,
            0x6A as f32 / 255.0,
            0x6A as f32 / 255.0,
        ],
        [
            0xE8 as f32 / 255.0,
            0x9A as f32 / 255.0,
            0x55 as f32 / 255.0,
        ],
    ),
    // relax
    (
        [
            0x6F as f32 / 255.0,
            0xC7 as f32 / 255.0,
            0xE8 as f32 / 255.0,
        ],
        [
            0x5F as f32 / 255.0,
            0xC2 as f32 / 255.0,
            0xB8 as f32 / 255.0,
        ],
    ),
    // upbeat
    (
        [
            0xE8 as f32 / 255.0,
            0xD2 as f32 / 255.0,
            0x6A as f32 / 255.0,
        ],
        [
            0xB8 as f32 / 255.0,
            0xD2 as f32 / 255.0,
            0x5E as f32 / 255.0,
        ],
    ),
    // mellow
    (
        [
            0x6F as f32 / 255.0,
            0xA8 as f32 / 255.0,
            0xF0 as f32 / 255.0,
        ],
        [
            0x9A as f32 / 255.0,
            0x8C as f32 / 255.0,
            0xF5 as f32 / 255.0,
        ],
    ),
    // lounge
    (
        [
            0x9A as f32 / 255.0,
            0x8C as f32 / 255.0,
            0xF5 as f32 / 255.0,
        ],
        [
            0xE0 as f32 / 255.0,
            0x6C as f32 / 255.0,
            0xE0 as f32 / 255.0,
        ],
    ),
    // emotional
    (
        [
            0x7C as f32 / 255.0,
            0xC9 as f32 / 255.0,
            0x6F as f32 / 255.0,
        ],
        [
            0x5F as f32 / 255.0,
            0xC2 as f32 / 255.0,
            0xB8 as f32 / 255.0,
        ],
    ),
    // dance
    (
        [
            0xE0 as f32 / 255.0,
            0x6C as f32 / 255.0,
            0xE0 as f32 / 255.0,
        ],
        [
            0xE0 as f32 / 255.0,
            0x6A as f32 / 255.0,
            0x6A as f32 / 255.0,
        ],
    ),
    // extreme
    (
        [
            0xE0 as f32 / 255.0,
            0x6A as f32 / 255.0,
            0x6A as f32 / 255.0,
        ],
        [
            0xC6 as f32 / 255.0,
            0x28 as f32 / 255.0,
            0x28 as f32 / 255.0,
        ],
    ),
    // morning
    (
        [
            0xE8 as f32 / 255.0,
            0xD2 as f32 / 255.0,
            0x6A as f32 / 255.0,
        ],
        [
            0xE8 as f32 / 255.0,
            0xB4 as f32 / 255.0,
            0x55 as f32 / 255.0,
        ],
    ),
    // daytime
    (
        [
            0x6F as f32 / 255.0,
            0xC7 as f32 / 255.0,
            0xE8 as f32 / 255.0,
        ],
        [
            0xE8 as f32 / 255.0,
            0xD2 as f32 / 255.0,
            0x6A as f32 / 255.0,
        ],
    ),
    // evening
    (
        [
            0xE8 as f32 / 255.0,
            0x9A as f32 / 255.0,
            0x55 as f32 / 255.0,
        ],
        [
            0xE0 as f32 / 255.0,
            0x6C as f32 / 255.0,
            0xE0 as f32 / 255.0,
        ],
    ),
    // night
    (
        [
            0x6F as f32 / 255.0,
            0xA8 as f32 / 255.0,
            0xF0 as f32 / 255.0,
        ],
        [
            0x9A as f32 / 255.0,
            0x8C as f32 / 255.0,
            0xF5 as f32 / 255.0,
        ],
    ),
    // midnight
    (
        [
            0x9A as f32 / 255.0,
            0x8C as f32 / 255.0,
            0xF5 as f32 / 255.0,
        ],
        [
            0xE0 as f32 / 255.0,
            0x6C as f32 / 255.0,
            0xE0 as f32 / 255.0,
        ],
    ),
];

/// `color.dotPalette` (spectrum order, 12 colors): the shuffle entry's
/// placeholder hue pair takes its first two (web `entryHues`:
/// `dotPalette.slice(0, 5)` → gradient stops 0 / 0.55).
pub const DOT_PALETTE: [[f32; 3]; 12] = [
    [
        0xE0 as f32 / 255.0,
        0x6C as f32 / 255.0,
        0xE0 as f32 / 255.0,
    ],
    [
        0x9A as f32 / 255.0,
        0x8C as f32 / 255.0,
        0xF5 as f32 / 255.0,
    ],
    [
        0x6F as f32 / 255.0,
        0xA8 as f32 / 255.0,
        0xF0 as f32 / 255.0,
    ],
    [
        0x6F as f32 / 255.0,
        0xC7 as f32 / 255.0,
        0xE8 as f32 / 255.0,
    ],
    [
        0x7C as f32 / 255.0,
        0xC9 as f32 / 255.0,
        0x6F as f32 / 255.0,
    ],
    [
        0xE8 as f32 / 255.0,
        0xD2 as f32 / 255.0,
        0x6A as f32 / 255.0,
    ],
    [
        0xE8 as f32 / 255.0,
        0x9A as f32 / 255.0,
        0x55 as f32 / 255.0,
    ],
    [
        0xE0 as f32 / 255.0,
        0x6A as f32 / 255.0,
        0x6A as f32 / 255.0,
    ],
    [
        0xE8 as f32 / 255.0,
        0x7B as f32 / 255.0,
        0xA8 as f32 / 255.0,
    ],
    [
        0xB8 as f32 / 255.0,
        0xD2 as f32 / 255.0,
        0x5E as f32 / 255.0,
    ],
    [
        0x5F as f32 / 255.0,
        0xC2 as f32 / 255.0,
        0xB8 as f32 / 255.0,
    ],
    [
        0xE8 as f32 / 255.0,
        0xB4 as f32 / 255.0,
        0x55 as f32 / 255.0,
    ],
];

/// Caption strip (`layout.edgePad`, `layout.caption`, `type.caption`).
pub mod caption {
    /// Left inset, vw fraction.
    pub const EDGE_PAD: f32 = 0.045;
    /// Row top, vh fraction.
    pub const BASELINE_Y: f32 = 0.93;
    /// Chip box (styles.css `.cap-key`): padding .45dvh/.6dvw, border 1px
    /// rgba(255,255,255,.55), bg rgba(255,255,255,.14), radius .7vmin.
    pub const PAD_Y: f32 = 0.0045;
    pub const PAD_X: f32 = 0.006;
    pub const BORDER_ALPHA: f32 = 0.55;
    pub const BG_ALPHA: f32 = 0.14;
    pub const HOVER_ALPHA: f32 = 0.28;
    pub const ACTIVE_ALPHA: f32 = 0.34;
    #[allow(dead_code)] // token mirror; chip corners drawn square (≈1.9px)
    pub const RADIUS_VMIN: f32 = 0.007;
    /// Gap between chip and description (0.45dvw), and between groups
    /// (1.4dvw), vw fractions.
    pub const GAP_KEY: f32 = 0.0045;
    pub const GAP_GROUP: f32 = 0.014;
    /// Font vertical metrics of the caption face (Source Sans 3, unitsPerEm
    /// 1000: hhea/OS-2 typo ascent 1000, descent −326), as em fractions.
    /// `.cap-key` sets `line-height: 1`, so its line box is 1em tall and the
    /// half-leading is negative ((1 − (ascent + descent)) / 2 = −0.163em):
    /// the baseline sits 0.837em below the content-box top. The description
    /// uses the CSS `normal` line box (ascent + descent = 1.326em), which
    /// flex `align-items: center` centres on the chip box.
    pub const LINE_ASCENT: f32 = 1.0;
    pub const LINE_DESCENT: f32 = 0.326;
}

/// Water shader parameters (`water`).
pub mod water {
    /// Perspective compression of the mirrored source.
    pub const COMPRESS: f32 = 0.82;
    pub const OPACITY_NEAR: f32 = 0.85;
    pub const OPACITY_FAR: f32 = 0.70;
    /// Px of image offset per unit surface slope, near/far.
    pub const AMP_NEAR: f32 = 75.0;
    pub const AMP_FAR: f32 = 300.0;
    /// Wave-frequency growth with depth.
    pub const FREQ_GROW: f32 = 0.3;
    /// Wave trains: (kx, ky, speed, amp); amps sum to 1.
    pub const WAVES: [[f32; 4]; 6] = [
        [-0.008, 0.095, 1.5, 0.68],
        [-0.012, 0.055, 1.0, 0.32],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ];
    pub const NORMAL_NEAR: f32 = 4.0;
    pub const NORMAL_FAR: f32 = 8.0;
    pub const SPEC_POW: f32 = 40.0;
    pub const SPEC_AMP: f32 = 0.05;
    /// Reflection blur radius in px, near/far.
    pub const BLUR_NEAR: f32 = 3.0;
    pub const BLUR_FAR: f32 = 5.0;
    /// Card reflection squash about the card's own base.
    pub const CARD_REFLECT: f32 = 0.55;
}

/// Motion durations in milliseconds (`motion`).
pub mod motion {
    /// Now-playing slot morph duration.
    pub const NP_STEP_MS: f64 = 520.0;
    /// Grid step (globe rotation + name crossfade).
    pub const CAROUSEL_STEP_MS: f64 = 420.0;
    /// Tiles scrolled into view fade in.
    pub const TILE_IN_MS: f64 = 300.0;
    /// Screen-to-screen transition (grid enter/exit, np dim, scrim).
    pub const ENTER_NP_MS: f64 = 240.0;
    /// Backdrop photo crossfade when a channel is entered.
    pub const CHANNEL_SWITCH_MS: f64 = 320.0;
    /// Options menu open animation (fadein scrim + slidein panel).
    pub const MENU_OPEN_MS: f64 = 220.0;
}

/// Startup splash (`splash`) — the Moodwave opening. Visual language from
/// the original SensMe attract screen (R-8, PPSSPP capture of the retail
/// EBOOT): hue-cycling gradient backdrop, animated wave ribbons with a
/// travelling crest flare, brand mark + wordmark lower-left. Branding is
/// Moodwave's own mark (docs/branding, ADR-020); timings are product-owner
/// approved (UI_SPEC §10).
pub mod splash {
    /// Fade-in from black (R-8: black → full alpha over ~1.5 s).
    pub const FADE_IN_MS: f64 = 1500.0;
    /// Minimum hold after the fade-in (any input skips early). Gives the
    /// hue sweep and wave ribbons time to read before the landing screen.
    pub const HOLD_MS: f64 = 7000.0;
    /// Fade-out into the landing screen.
    pub const FADE_OUT_MS: f64 = 450.0;
    /// Hue-wheel rotation period of the backdrop gradient (seconds).
    /// Retimed so the color visibly sweeps during the native opening.
    pub const HUE_CYCLE_S: f32 = 16.0;
    /// Hue at splash start (R-8 opens on green ≈0.38 at fade-in — the
    /// high-contrast leg of the wheel, so the cycle reads as motion
    /// inside the hold; measured 0.36+0.05·t_rel).
    pub const HUE_PHASE0: f32 = 0.38;
    /// Wave-ribbon band centre (viewport-height fraction from the top).
    /// R-8 ribbon trace: 0.52–0.54.
    pub const WAVE_Y: f32 = 0.52;
    /// Ribbon vertical amplitude (viewport-height fraction). R-8 hump
    /// spans ≈0.1 at the crest (hump adds ≈0.05 on top of the band).
    pub const WAVE_AMP: f32 = 0.07;
    /// Ribbon phase speed (rad/s base; per-ribbon factor in the shader).
    pub const WAVE_SPEED: f32 = 1.1;
    /// Crest-flare horizontal drift (screen widths per second). R-8
    /// crest is near-stationary (0.70→0.66 over 7 s); the motion in the
    /// reference is ribbon undulation + hue, not crest travel.
    pub const CREST_SPEED: f32 = 0.01;
    /// Logo block left edge (viewport-width fraction).
    pub const LOGO_X: f32 = 0.11;
    /// Logo baseline (viewport-height fraction). R-8 wordmark sits at
    /// ≈0.79 (text bottom ≈0.80).
    pub const LOGO_Y: f32 = 0.79;
    /// Startup jingle length (ms) — synthesized, never a shipped sample.
    pub const JINGLE_MS: u32 = 9000;
}

/// Now-playing dimming while the grid is open (`layout.np.dim`).
pub mod np_dim {
    pub const SCALE: f32 = 0.78;
    pub const OPACITY: f32 = 0.3;
}

/// Typography (`type`), sizes as vh fractions of the 272px logical screen.
pub mod type_ {
    /// Channel name / titles: sizeH 0.0295, weight 600.
    pub const TITLE_SIZE_H: f32 = 0.0295;
    /// Caption chips: sizeH 0.015, weight 600 (key chips 700).
    pub const CAPTION_SIZE_H: f32 = 0.015;
    /// Menu items / help text (`type.body`): sizeH 0.024, weight 400.
    pub const BODY_SIZE_H: f32 = 0.024;
    /// Menu notes (`type.small`): sizeH 0.0185, weight 400.
    pub const SMALL_SIZE_H: f32 = 0.0185;
    /// Clock furniture (`type.clock`): sizeH 0.059, weight 600.
    pub const CLOCK_SIZE_H: f32 = 0.059;
    /// Now-playing title (`type.npTitle`): sizeH 0.059, weight 600.
    pub const NP_TITLE_SIZE_H: f32 = 0.059;
    /// Now-playing artist/album line (`type.npBody`): sizeH 0.048,
    /// weight 400.
    pub const NP_BODY_SIZE_H: f32 = 0.048;
}

/// Camera calibration reproducing CSS `perspective: 1200dvh` and
/// `perspective-origin: 50% 45%` (see `cards3d.ts`).
pub mod camera {
    /// Eye distance in world units (1 world unit = 1 viewport height).
    pub const PERSP_VH: f32 = 12.0;
    /// Projection center height from the top (perspective-origin y).
    pub const ORIGIN_Y: f32 = 0.45;
}

#[cfg(test)]
mod tests {
    /// Guard the placeholder hue tables against the token copy: parse
    /// `reference/tokens.json` and compare every channel's first + second
    /// hue and the whole dot palette (the web placeholder gradient reads
    /// the same tokens at runtime).
    #[test]
    fn placeholder_hues_match_reference_json() {
        use super::*;
        let raw = include_str!("../reference/tokens.json");
        let v: serde_json::Value = serde_json::from_str(raw).unwrap();
        let hex = |s: &str| -> [f32; 3] {
            let h = s.strip_prefix('#').unwrap();
            let byte = |i: usize| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap();
            [
                byte(0) as f32 / 255.0,
                byte(1) as f32 / 255.0,
                byte(2) as f32 / 255.0,
            ]
        };
        let names = [
            "energetic",
            "relax",
            "upbeat",
            "mellow",
            "lounge",
            "emotional",
            "dance",
            "extreme",
            "morning",
            "daytime",
            "evening",
            "night",
            "midnight",
        ];
        let hues = &v["color"]["channelHues"];
        for (i, name) in names.iter().enumerate() {
            let jh = hues[name].as_array().unwrap();
            assert!(jh.len() >= 2, "{name}: tokens.json needs two hues");
            let (c0, c1) = CHANNEL_HUE_PAIRS[i];
            let (j0, j1) = (hex(jh[0].as_str().unwrap()), hex(jh[1].as_str().unwrap()));
            for (a, b) in c0.iter().zip(j0) {
                assert!((a - b).abs() < 1e-3, "{name} hue 0 drift");
            }
            for (a, b) in c1.iter().zip(j1) {
                assert!((a - b).abs() < 1e-3, "{name} hue 1 drift");
            }
            // The dot grid's first hue stays the same table entry.
            assert_eq!(CHANNEL_HUES[i].0, *name, "{name} order drift");
            for (a, b) in CHANNEL_HUES[i].1.iter().zip(j0) {
                assert!((a - b).abs() < 1e-3, "{name} CHANNEL_HUES drift");
            }
        }
        let dp = v["color"]["dotPalette"].as_array().unwrap();
        assert_eq!(DOT_PALETTE.len(), dp.len(), "dotPalette length drift");
        for (i, s) in dp.iter().enumerate() {
            let j = hex(s.as_str().unwrap());
            for (a, b) in DOT_PALETTE[i].iter().zip(j) {
                assert!((a - b).abs() < 1e-3, "dotPalette[{i}] drift");
            }
        }
    }

    /// Guard against drift between these constants and the token copy.
    /// Checks the exact numeric literals in `reference/tokens.json`.
    #[test]
    fn tokens_match_reference_json() {
        let raw = include_str!("../reference/tokens.json");
        let checks: &[&str] = &[
            "\"waterlineY\": 0.55",
            "\"size\": 0.62",
            "\"centerY\": 0.51",
            "\"overlap\": 0.3",
            "\"anchorX\": 0.23",
            "\"pendingScale\": 0.72",
            "\"floorExp\": 2.0",
            "\"minScale\": 0.09",
            "\"tiltDeg\": 42",
            "\"tiltRamp\": 6",
            "\"tiltFront\": 0.75",
            "\"tiltFix\": 0.55",
            "\"tiltFixMax\": 1.35",
            "\"compress\": 0.82",
            "\"opacityNear\": 0.85",
            "\"opacityFar\": 0.7",
            "\"ampNear\": 75.0",
            "\"ampFar\": 300.0",
            "\"freqGrow\": 0.3",
            "\"normalNear\": 4.0",
            "\"normalFar\": 8.0",
            "\"specPow\": 40",
            "\"specAmp\": 0.05",
            "\"blurNear\": 3.0",
            "\"blurFar\": 5.0",
            "\"cardReflect\": 0.55",
            "\"npStepMs\": 520",
            "\"top\": 0.2",
            "\"bottom\": 0.7",
            // Phase 6: channel grid + caption + typography + motion.
            "\"centerY\": 0.5",
            "\"w\": 0.18",
            "\"h\": 0.26",
            "\"colGap\": 0.035",
            "\"rowGap\": 0.04",
            "\"selectedScale\": 1.12",
            "\"nameY\": 0.66",
            "\"tileRadius\": 0.012",
            "\"stepDeg\": 25",
            "\"angleDeg\": 10",
            "\"depth\": 0.12",
            "\"rowCurve\": 0.045",
            "\"perspVh\": 1.4",
            "\"scrim\": 0.35",
            "\"scale\": 0.78",
            "\"opacity\": 0.3",
            "\"carouselStepMs\": 420",
            "\"tileInMs\": 300",
            "\"enterNowPlayingMs\": 240",
            "\"channelSwitchMs\": 320",
            "\"edgePad\": 0.045",
            "\"sizeH\": 0.0295",
            "\"sizeH\": 0.015",
            // Phase 7: options menu + clock furniture.
            "\"menuScrim\": \"rgba(8,10,14,0.72)\"",
            "\"menuPanel\": \"rgba(10,12,18,0.66)\"",
            "\"panelLeft\": 0.45",
            "\"itemLineHeight\": 0.088",
            "\"topMargin\": 0.05",
            "\"rightMargin\": 0.05",
            "\"sizeH\": 0.024",
            "\"sizeH\": 0.0185",
            "\"sizeH\": 0.059",
            "\"menuOpenMs\": 220",
            // Phase 8: now-playing text block + dot grid.
            "\"baselineY\": 0.74",
            "\"baselineY\": 0.81",
            "\"sizeH\": 0.048",
            "\"rule\": \"rgba(255,255,255,0.55)\"",
            "\"#E06A6A\"",
            "\"#6FC7E8\"",
            "\"#E8D26A\"",
            "\"#6FA8F0\"",
            "\"#9A8CF5\"",
            "\"#7CC96F\"",
            "\"#E06CE0\"",
            "\"#E89A55\"",
            // Startup splash (R-8 PPSSPP capture; measured 2026-12-23).
            "\"fadeInMs\": 1500",
            "\"holdMs\": 7000",
            "\"fadeOutMs\": 450",
            "\"hueCycleS\": 16",
            "\"huePhase0\": 0.38",
            "\"waveY\": 0.52",
            "\"waveAmp\": 0.07",
            "\"waveSpeed\": 1.1",
            "\"crestSpeed\": 0.01",
            "\"logoX\": 0.11",
            "\"logoY\": 0.79",
            "\"jingleMs\": 9000",
        ];
        for c in checks {
            assert!(
                raw.contains(c),
                "reference/tokens.json no longer contains `{c}` — update src/tokens.rs"
            );
        }
        assert!(
            raw.contains("\"scale\": 1.0")
                && raw.contains("\"scale\": 0.55")
                && raw.contains("\"scale\": 0.42")
        );
    }
}
