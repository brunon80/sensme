# assets/

PoC-local copies of reference textures (copied, never modified in the
production repo):

- `bg_day.png` — copy of `sensme/apps/web/public/bg/day.jpg` (2800×1568),
  the default channel backdrop (user-provided photo, not a Sony asset; see
  `sensme/docs/UI_REFERENCES/PROVENANCE.md`). Used for the Daytime channel
  and the startup bake.
- `bg/` — the 16 channel backdrop photos, synced from
  `apps/web/public/bg/` at the PWA's shipped resolution (1400–2800 px,
  RealESRGAN-upscaled; the two WebP files — `favorite`, `new_additions` —
  are converted to JPEG q90 because the `image` dependency enables only
  the jpeg/png features). Keeping both shells on the same photo set is
  what makes the native backdrop as sharp as the PWA's: the bake pipeline
  only ever downscales from these sources.

Album artwork for the stack: the production app extracts embedded artwork
from the user's library at runtime. `covers/` holds PoC-era dev-only test
fixtures (a fixed set of square test covers extracted with `ffmpeg`/`id3v2`
from MP3s in the repo root, so both renderers could draw identical textures)
— they are NOT shipped by the Windows installer and the shell no longer
loads them at all: tracks without embedded art draw the synthesized
placeholder (radial channel gradient + glyph, web parity — `src/
placeholder.rs`; glyph layers live in `placeholder/` and are embedded into
the binary via `include_bytes!`).
