# assets/

PoC-local copies of reference textures (copied, never modified in the
production repo):

- `bg_day.jpg` — copy of `sensme/apps/web/public/bg/day.jpg`, the default
  channel backdrop (user-provided photo, not a Sony asset; see
  `sensme/docs/UI_REFERENCES/PROVENANCE.md`). Used for side-by-side visual
  comparison at the 480×272 logical resolution.

Album artwork for the stack: the production app extracts embedded artwork
from the user's library at runtime. `covers/` holds PoC-era dev-only test
fixtures (a fixed set of square test covers extracted with `ffmpeg`/`id3v2`
from MP3s in the repo root, so both renderers could draw identical textures)
— they are NOT shipped by the Windows installer and the shell no longer
loads them at all: tracks without embedded art draw the synthesized
placeholder (radial channel gradient + glyph, web parity — `src/
placeholder.rs`; glyph layers live in `placeholder/` and are embedded into
the binary via `include_bytes!`).
