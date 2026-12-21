#!/usr/bin/env python3
"""Regenerate the Now-Playing placeholder glyph layers (assets/placeholder/).

Web parity: the web shell's `placeholderTexture` (apps/web/src/ui/cards3d.ts,
UI_SPEC §2) draws a centered glyph over the radial channel gradient — "♪"
for channels, "⇄" shuffle, "＋" newly-added, "♥" favourites — in white at
85% alpha with a soft black shadow (shadowColor rgba(0,0,0,0.5),
shadowBlur 0.024·S). This script pre-renders those four glyph layers
(transparent background, shadow baked in, S=512 like the web canvas) so the
Rust shell can alpha-composite them over its runtime-synthesized gradient
(src/placeholder.rs) — no artwork files ship in the install and no system
font is needed at runtime.

Glyph font: DejaVu Sans (SIL OFL) stands in for the web's OS `sans-serif`.
DejaVu has no U+FF0B (＋), so the newly-added glyph uses U+002B (+) — the
same font keeps all four glyphs stylistically consistent, and at placeholder
scale the two plus forms are visually equivalent.

Regenerate after font/geometry changes:
    python3 tools/gen_placeholder_glyphs.py
"""

from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

S = 512  # web placeholderTexture canvas size
FONT_PX = round(0.36 * S)  # web: `${0.36 * S}px sans-serif`
# Canvas shadowBlur ≈ 2·σ, so PIL's Gaussian radius is half of it.
SHADOW_RADIUS = round(0.024 * S) // 2
FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
OUT = Path(__file__).resolve().parent.parent / "assets" / "placeholder"

GLYPHS = {
    "glyph_note.png": "\u266a",  # ♪ channels
    "glyph_shuffle.png": "\u21c4",  # ⇄ shuffle
    "glyph_new.png": "\u002b",  # + (DejaVu lacks ＋ U+FF0B — see docstring)
    "glyph_fav.png": "\u2665",  # ♥ favourites
}


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    font = ImageFont.truetype(FONT, FONT_PX)
    notdef = bytes(font.getmask("\uffff"))  # guaranteed-missing glyph
    for name, ch in GLYPHS.items():
        mask = font.getmask(ch)
        if bytes(mask) == notdef:
            raise SystemExit(f"font is missing {ch!r} (U+{ord(ch):04X}) — .notdef would ship")
        # Shadow layer: black at 50% alpha, blurred, centered (no offset).
        shadow = Image.new("L", (S, S), 0)
        ImageDraw.Draw(shadow).text((S / 2, S / 2), ch, font=font, fill=255, anchor="mm")
        shadow = shadow.filter(ImageFilter.GaussianBlur(SHADOW_RADIUS))
        shadow_rgba = Image.new("RGBA", (S, S), (0, 0, 0, 0))
        shadow_rgba.putalpha(shadow.point(lambda v: v // 2))
        # Glyph layer: white at 85% alpha, composited over the shadow.
        glyph = Image.new("L", (S, S), 0)
        ImageDraw.Draw(glyph).text((S / 2, S / 2), ch, font=font, fill=255, anchor="mm")
        white = Image.new("RGBA", (S, S), (255, 255, 255, 0))
        white.putalpha(glyph.point(lambda v: round(v * 0.85)))
        layer = Image.alpha_composite(shadow_rgba, white)
        layer.save(OUT / name)
        ink = sum(1 for p in glyph.getdata() if p > 0)
        print(f"{name}: '{ch}' U+{ord(ch):04X} ink={ink}px")


if __name__ == "__main__":
    main()