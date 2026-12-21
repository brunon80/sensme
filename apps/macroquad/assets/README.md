# assets/

PoC-local copies of reference textures (copied, never modified in the
production repo):

- `bg_day.jpg` — copy of `sensme/apps/web/public/bg/day.jpg`, the default
  channel backdrop (user-provided photo, not a Sony asset; see
  `sensme/docs/UI_REFERENCES/PROVENANCE.md`). Used for side-by-side visual
  comparison at the 480×272 logical resolution.

Album artwork for the stack: the production app pulls embedded artwork from
the user's IndexedDB library at runtime. For the PoC, extract a fixed set of
square JPEG test covers (e.g. from the MP3s in the repo root) with
`ffmpeg`/`id3v2` and store them here as `cover_01.jpg` … so both renderers
draw identical textures. (Not done in Phase 1.)
