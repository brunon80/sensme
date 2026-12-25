# Companion repositories

Moodwave was built on top of sibling workspaces that live outside this
repository: the reverse-engineering effort that produced the frozen
classifier, an early draft of that engine, and the Macroquad PoC that became
the native shell. All companion repos are **private** — they contain
analysis derived from Sony's proprietary PSP software — and this document
maps them, describes what each tracks, and records what intentionally stays
local-only.

| Repository | GitHub | Local path | Role |
|---|---|---|---|
| `sensme` (this repo) | [brunon80/sensme](https://github.com/brunon80/sensme) | `~/projects/sensme` | Moodwave app: engine adapter, shells, library, playback |
| `sensme-channels-re` | [brunon80/sensme-channels-re](https://github.com/brunon80/sensme-channels-re) | `~/projects/decomps/sensme_channels` | Reverse-engineering workspace + frozen engine source |
| `sensme-orig-draft` | [brunon80/sensme-orig-draft](https://github.com/brunon80/sensme-orig-draft) | `~/projects/sensme_channels` | Earliest engine-port draft (superseded) |
| `sensme-macroquad-poc` | [brunon80/sensme-macroquad-poc](https://github.com/brunon80/sensme-macroquad-poc) | `~/projects/sensme-macroquad-poc` | Macroquad UI PoC → became `apps/macroquad/` |

## sensme-channels-re — reverse-engineering workspace

The workspace where Sony PSP **SensMe Channels** (NPIA00013) was taken apart:
Ghidra decompiles of the MIPS EBOOT code, staged phase studies
(`phase2`–`phase18c`) covering the DSP pipeline (resample → FFT → Bark bands
→ feature rings → GMM → channel mask), native-DSP port reports, differential
and golden-vector validation, and gap-closure analyses. Its `sensme-orig/`
directory is the **source of truth for the frozen engine** that this repo
vendors byte-pinned at `crates/sensme-orig/` (Phase 14 freeze, SHA-256
integrity-gated — see [VENDORED.md](../crates/sensme-orig/VENDORED.md) and
[ADR-021](TECHNICAL_DECISIONS.md)). Engine changes always start there:
new RE phase → new frozen release → re-vendor; never an edit in the app.

Tracked: decompile outputs (`decomp_*.c`), `RESEARCH_NOTES.md`,
`docs/reverse-engineering/` phase reports, per-phase scripts, golden and
differential result vectors (`phase7/reference_*.json`, `phase8/prepared/`,
`phase12/`, `phase12c/cap1diff_*.json`, …), annotation tooling
(`annot.py`, `mipsdis.py`, `xref.py`), Ghidra run logs, and the frozen
`sensme-orig/` source.

Local-only (`.gitignore`ed, ~18 GB): the Ghidra installation and project
databases (`gproj/`, `gproj_orig/`), Sony proprietary binaries
(`EBOOT*`, `SENSME.DAT`, `MUSICDB.*`, `ICON0.PNG`, `PARAM.SFO`,
`phase5/memstick_backup/`), the third-party `pspdecrypt` clone
([John-K/pspdecrypt](https://github.com/John-K/pspdecrypt)), and the
multi-GB PPSSPP capture corpora / intermediates / run logs
(`phase6/logs/`, `phase7/R01*/`, `phase9/capture9_run*/`,
`phase9/refs9_run*/`, `phase9/prepared_*/`, `phase12c/cap*_run*/`,
`phase18a/phase18a_run*/`, `phase18c/gap6_run*/`, `phase18c/inputs/`,
`phase18c/screenshots/`) — all regenerable by re-running the capture
scripts.

## sensme-orig-draft — early engine draft

The earliest standalone artifact of the port: a single `src/lib.rs`
mirroring the PSP analysis pipeline function-for-function, including
MIPS-faithful fixed-point helpers. It references a `tables` module that
lives only in the frozen engine and has been superseded by the full
`sensme-orig` release in `sensme-channels-re`. Kept for provenance only —
do not build from it.

## sensme-macroquad-poc — Macroquad UI PoC

The standalone Cargo workspace that explored the PSP SensMe Channels visual
language with [Macroquad](https://macroquad.rs): Phases 1–8 validated
software and hardware rendering (byte-identical geometry on llvmpipe and
RTX 5070), the channel-selection screen and options menu at PSP fidelity,
now-playing furniture, and the boot splash — with frozen baselines and
input probes per phase. In December 2026 it was integrated into this repo
as `apps/macroquad/` (workspace member, consuming the engine crates
directly); this workspace remains for hardware/visual experiments that
should not touch the production app.

Tracked: source, `crates/`, `contracts/`, clean-room `assets/` (OFL fonts,
generated backdrops — no Sony assets), `fixtures/`, `reference/` expected
values, `shaders/`, `tools/`, validation screenshots (`shots/`,
`shots_win/`) and phase reports. Local-only: `target/` build artifacts.

## IP rules governing all of them

Per the main repo's `AGENTS.md` §7: Sony screens may be studied as
references, copied files may not. Decompiled outputs, captures, and Sony
binaries live only in the private RE workspace and are never shipped; all
assets distributed with Moodwave are clean-room reimplementations with
provenance recorded in `docs/UI_REFERENCES/PROVENANCE.md`. The engine is a
clean-room Rust reconstruction validated against captures — not Sony code.
