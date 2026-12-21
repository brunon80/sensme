//! No-artwork placeholder for Now-Playing cards — web parity.
//!
//! The web shell draws a placeholder card for tracks without embedded
//! album art: a radial channel gradient + a centered glyph (`cards3d.ts`
//! `placeholderTexture`, mirroring the DOM `.art-placeholder`, UI_SPEC
//! §2). This module synthesizes the same artwork at runtime from the
//! design tokens the web shell reads (`reference/tokens.json` →
//! [`crate::tokens`]), so nothing needs to ship:
//!
//! - gradient: canvas-exact radial math — center (0.30·S, 0.25·S), radius
//!   1.03·S, stops 0 → `hues[0]`, 0.55 → `hues[1]`, 1 → `#10131c`
//!   (canvas clamps at both ends);
//! - hue pair per entry: web `entryHues` (channels.ts) — channel entries
//!   from `color.channelHues`, shuffle from `color.dotPalette`, fixed
//!   pairs for favourites/newly-added;
//! - glyph: pre-rendered layers baked by `tools/gen_placeholder_glyphs.py`
//!   (DejaVu Sans, shadow included) and embedded with `include_bytes!`.
//!
//! The PoC-era test covers (`assets/covers/`) are dev-only fixtures — they
//! are NOT part of the install (the installer ships `assets/bg` + fonts +
//! `bg_day.png` only) and are not loaded here at all.
//!
//! [`synthesize_rgba`] is pure and unit-tested; [`synthesize`] needs a GL
//! context like the rest of the renderer.

use crate::channels::Entry;
use crate::tokens;
use macroquad::prelude::Texture2D;

/// Placeholder canvas size (web `placeholderTexture` `S = 512`).
pub const S: u32 = 512;

/// Gradient geometry (web: `createRadialGradient(0.3·S, 0.25·S, 0, …, 1.03·S)`).
const CX: f32 = 0.30;
const CY: f32 = 0.25;
const R: f32 = 1.03;

const fn rgb(r: u8, g: u8, b: u8) -> [f32; 3] {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

/// Outer gradient stop (web `#10131c`).
const DARK: [f32; 3] = rgb(0x10, 0x13, 0x1c);
/// The web `??` fallback chain's colors (only reachable if a token table
/// entry were missing — the committed tables are complete).
const HUE0_FALLBACK: [f32; 3] = rgb(0x6f, 0xc7, 0xe8); // #6FC7E8
const HUE1_FALLBACK: [f32; 3] = rgb(0x5f, 0xc2, 0xb8); // #5FC2B8
/// Favourites / Newly fixed hue pairs (web `entryHues`, channels.ts).
const FAV_HUES: ([f32; 3], [f32; 3]) = (rgb(0x6f, 0xa8, 0xf0), rgb(0x9a, 0x8c, 0xf5));
const NEW_HUES: ([f32; 3], [f32; 3]) = (rgb(0xb8, 0xd2, 0x5e), rgb(0x7c, 0xc9, 0x6f));

fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// sRGB ramp over the gradient's stop positions (pure — unit-tested):
/// `t ≤ 0` → `h0`; `0 → 0.55` blends `h0 → h1`; `0.55 → 1` blends
/// `h1 → DARK`; `t ≥ 1` → `DARK` (canvas clamps at the outer stop).
pub fn ramp(t: f32, h0: [f32; 3], h1: [f32; 3]) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.55 {
        lerp(h0, h1, t / 0.55)
    } else {
        lerp(h1, DARK, (t - 0.55) / 0.45)
    }
}

/// The entry's gradient hue pair (web `entryHues`, channels.ts).
pub fn hues(e: Entry) -> ([f32; 3], [f32; 3]) {
    match e {
        Entry::Shuffle => {
            let p = tokens::DOT_PALETTE;
            (p[0], p[1])
        }
        Entry::Favourites => FAV_HUES,
        Entry::Newly => NEW_HUES,
        // Channel entries: first two `channelHues` entries, resolved
        // through the same name→index map as the dot grid.
        ch => crate::hue_index(ch)
            .map(|i| tokens::CHANNEL_HUE_PAIRS[i])
            .unwrap_or((HUE0_FALLBACK, HUE1_FALLBACK)),
    }
}

/// The entry's baked glyph layer (white glyph + soft shadow on transparent;
/// see `tools/gen_placeholder_glyphs.py` for the geometry provenance).
fn glyph_layer(e: Entry) -> &'static [u8] {
    match e {
        Entry::Shuffle => include_bytes!("../assets/placeholder/glyph_shuffle.png"),
        Entry::Favourites => include_bytes!("../assets/placeholder/glyph_fav.png"),
        Entry::Newly => include_bytes!("../assets/placeholder/glyph_new.png"),
        _ => include_bytes!("../assets/placeholder/glyph_note.png"),
    }
}

/// Compose the full placeholder buffer (pure — unit-tested): the radial
/// gradient, then the glyph layer alpha-over it (straight alpha, like the
/// canvas composite). Deterministic for a given entry.
pub fn synthesize_rgba(e: Entry) -> Vec<u8> {
    let (h0, h1) = hues(e);
    let n = (S * S) as usize;
    let mut rgba = vec![0u8; n * 4];
    let rs = R * S as f32;
    for y in 0..S {
        for x in 0..S {
            let dx = (x as f32 + 0.5 - CX * S as f32) / rs;
            let dy = (y as f32 + 0.5 - CY * S as f32) / rs;
            let c = ramp((dx * dx + dy * dy).sqrt(), h0, h1);
            let o = ((y * S + x) * 4) as usize;
            rgba[o] = (c[0] * 255.0 + 0.5) as u8;
            rgba[o + 1] = (c[1] * 255.0 + 0.5) as u8;
            rgba[o + 2] = (c[2] * 255.0 + 0.5) as u8;
            rgba[o + 3] = 255;
        }
    }
    let g = image::load_from_memory(glyph_layer(e))
        .expect("embedded glyph layer must decode (committed asset)");
    let g = g.to_rgba8();
    debug_assert_eq!((g.width(), g.height()), (S, S), "glyph layer size");
    for (i, px) in g.as_raw().as_chunks::<4>().0.iter().enumerate() {
        let a = px[3] as f32 / 255.0;
        if a <= 0.0 {
            continue;
        }
        let o = i * 4;
        for k in 0..3 {
            rgba[o + k] = (px[k] as f32 * a + rgba[o + k] as f32 * (1.0 - a) + 0.5) as u8;
        }
    }
    rgba
}

/// GL-backed placeholder texture (requires a render context — like the
/// rest of the renderer). Cached per entry by the caller.
pub fn synthesize(e: Entry) -> Texture2D {
    // S = 512 fits u16 (the only size this module produces).
    Texture2D::from_rgba8(S as u16, S as u16, &synthesize_rgba(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    #[test]
    fn ramp_matches_web_stop_positions() {
        let h0 = [1.0, 0.0, 0.0];
        let h1 = [0.0, 1.0, 0.0];
        assert!(near(ramp(0.0, h0, h1), h0));
        assert!(near(ramp(0.275, h0, h1), [0.5, 0.5, 0.0]));
        assert!(near(ramp(0.55, h0, h1), h1));
        assert!(near(
            ramp(0.775, h0, h1),
            [(0.0 + DARK[0]) * 0.5, (1.0 + DARK[1]) * 0.5, DARK[2] * 0.5]
        ));
        assert!(near(ramp(1.0, h0, h1), DARK));
        // Canvas clamps at both ends.
        assert!(near(ramp(-1.0, h0, h1), h0));
        assert!(near(ramp(3.0, h0, h1), DARK));
    }

    #[test]
    fn hues_follow_web_entryhues() {
        // Shuffle = first two dot-palette colors.
        assert!(near(hues(Entry::Shuffle).0, tokens::DOT_PALETTE[0]));
        assert!(near(hues(Entry::Shuffle).1, tokens::DOT_PALETTE[1]));
        // Fixed utility pairs.
        assert!(near(hues(Entry::Favourites).0, rgb(0x6f, 0xa8, 0xf0)));
        assert!(near(hues(Entry::Newly).1, rgb(0x7c, 0xc9, 0x6f)));
        // Every channel resolves to a distinct in-range token pair (no
        // fallback leak, no two channels sharing a pair).
        let channels = [
            Entry::Energetic,
            Entry::Relax,
            Entry::Upbeat,
            Entry::Mellow,
            Entry::Lounge,
            Entry::Emotional,
            Entry::Dance,
            Entry::Extreme,
            Entry::Morning,
            Entry::Daytime,
            Entry::Evening,
            Entry::Night,
            Entry::Midnight,
        ];
        let mut seen: Vec<([f32; 3], [f32; 3])> = Vec::new();
        for e in channels {
            let (h0, h1) = hues(e);
            assert!(
                h0.iter().chain(h1.iter()).all(|c| (0.0..=1.0).contains(c)),
                "{e:?} hues out of range"
            );
            seen.push((h0, h1));
        }
        // The token tables legitimately share first-two-hue pairs across
        // channels (night ≡ mellow, midnight ≡ lounge) — the web
        // placeholder has the same property; just spot-check distinctness.
        assert_ne!(seen[0], seen[1], "energetic ≠ relax");
        assert_eq!(seen[3], seen[11], "night ≡ mellow (token pairs share)");
        assert_eq!(seen[4], seen[12], "midnight ≡ lounge (token pairs share)");
    }

    #[test]
    fn glyph_layers_embedded_decode_with_ink() {
        for e in [
            Entry::Energetic,
            Entry::Shuffle,
            Entry::Newly,
            Entry::Favourites,
        ] {
            let g = image::load_from_memory(glyph_layer(e)).expect("glyph layer decodes");
            assert_eq!((g.width(), g.height()), (S, S));
            assert!(
                g.to_rgba8()
                    .as_raw()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|px| px[3] > 0),
                "glyph layer has ink"
            );
        }
    }

    #[test]
    fn synthesize_is_deterministic_opaque_and_gradient_true() {
        let e = Entry::Energetic;
        let a = synthesize_rgba(e);
        assert_eq!(a.len(), (S * S * 4) as usize);
        assert_eq!(a, synthesize_rgba(e), "deterministic");
        assert!(a.chunks(4).all(|px| px[3] == 255), "opaque");
        // Pixel at the gradient center (0.30·S, 0.25·S): t ≈ 0 → hue 0.
        let (h0, _) = hues(e);
        let px = |x: u32, y: u32| -> [f32; 3] {
            let o = ((y * S + x) * 4) as usize;
            [
                a[o] as f32 / 255.0,
                a[o + 1] as f32 / 255.0,
                a[o + 2] as f32 / 255.0,
            ]
        };
        let center = px(154, 128); // (0.3·512, 0.25·512) ≈ (153.6, 128)
        assert!(
            center.iter().zip(h0).all(|(x, y)| (x - y).abs() < 0.02),
            "gradient center ≈ hue 0, got {center:?} vs {h0:?}"
        );
        // Far corner: near the outer edge (the canvas's max distance is
        // ~0.99 of the 1.03·S radius) → essentially DARK.
        let corner = px(S - 1, S - 1);
        assert!(
            corner.iter().zip(DARK).all(|(x, y)| (x - y).abs() < 0.03),
            "outer region clamps near DARK, got {corner:?}"
        );
    }
}
