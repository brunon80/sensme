# Moodwave

A cross-platform music intelligence and player application — an independent,
modern reimplementation of the spirit and experience of Sony's SensMe Channels
(PlayStation Portable, 2009).

Moodwave analyzes your local music library, classifies every track with the
reverse-engineered **PSP SensMe Channels engine** (clean-room Rust port,
frozen and integrity-pinned), and organizes it into **mood and time-of-day
channels** (Energetic, Relax, Upbeat, Mellow, Lounge, Emotional, Dance,
Extreme, Morning, Daytime, Evening, Night, Midnight). The UI is a faithful
recreation of the original PSP SensMe Channels application.

- **Offline-first.** No cloud services, no proprietary online APIs.
- **Local library only.** Your files stay on your machine; the native shell
  stores *location references* — audio is never copied into the library.
- **Deterministic engine.** One Rust core compiled everywhere; the frozen
  classifier is pure integer arithmetic, decode/PCM determinism is enforced
  in CI on x86-64 + aarch64.
- **Desktop-integrated playback.** Now-playing metadata and transport
  controls appear in Windows/Linux media overlays, and hardware media keys
  drive playback (web app: Media Session API).

## Status

The MVP is built and working end to end: **import → analyze → classify →
browse channels → play**, in two shells.

| Shell | State |
|---|---|
| **Web app** (`apps/web/`) | Done — full PSP-faithful experience (channel grid, now-playing card stack in Three.js, water scene, options menu, boot/empty/update screens), WASM engine, IndexedDB library with engine-fingerprint migration, MusicBrainz enrichment, Dynamic Normalizer, Media Session, installable PWA, mobile touch adaptation. Deployed to GitHub Pages. |
| **Native Rust app** (`apps/macroquad/`) | Working MVP — Macroquad executable directly linked to the engine (no browser, no WASM): native folder picker, location-reference library with missing-file eviction, embedded album art, real rodio playback, persisted settings/favourites. Validated natively on Windows (RTX 5070 + WASAPI) and WSL2 Linux. |

The classification engine is the **frozen PSP reconstruction** vendored at
`crates/sensme-orig/` (byte-pinned to the Phase 14 release, SHA-256
integrity-gated, excluded from workspace linting). The legacy v1 tone-axis
classifier and bench tooling were removed when it landed — see
[ADR-021](docs/TECHNICAL_DECISIONS.md) and the integration record in
`docs/integration/` (Phases 15–22).

## Install

The native desktop app ships from
[GitHub Releases](https://github.com/brunon80/sensme/releases). Every push
to `dev`/`main` builds both installers
([release.yml](.github/workflows/release.yml)): `main` publishes the
rolling full release (`v<ver>`), `dev` publishes per-push pre-releases
(`v<ver>-dev.<run>`).

| Platform | Asset | Run |
|---|---|---|
| Windows x64 | `Moodwave-<ver>-Setup.exe` | Inno Setup wizard — it asks whether to create a desktop shortcut; uninstall via *Apps & Features → Moodwave* |
| Linux x64 | `Moodwave-<ver>-x86_64.AppImage` | `chmod +x` and run — self-contained, runs from any directory (needs FUSE, or use `--appimage-extract-and-run`) |

## Repository layout

```
crates/
  sensme-orig/          frozen reverse-engineered PSP engine (byte-pinned,
                        integrity-gated, workspace-excluded — never edit)
  moodwave-psp-orig/    maintained adapter: PCM contract, native input chain,
                        analysis-window policy, mask → 13-channel mapping
  moodwave-audio/       decode (symphonia) → interleaved i16 PCM at original
                        rate; bounded-memory streaming; loudness measurement
  moodwave-core/        domain models, library scan (lofty tags + embedded
                        artwork), SQLite persistence (schema v2)
  moodwave-wasm/        wasm-bindgen surface for the web app
  moodwave-ffi/         UniFFI bindings (Kotlin/Swift) — frozen engine only
  moodwave-cli/         `moodwave psp-analyze | scan | export`
apps/
  web/                  React + Three.js + WASM core (the shipped shell)
  macroquad/            Macroquad native shell (PSP-faithful; workspace
                        member since Dec 2026)
contracts/
  generated/            TypeScript types generated from Rust (ts-rs)
  design-tokens/        shared visual identity tokens (PSP fidelity layer)
fixtures/               audio test files (synthetic + CC-licensed)
bench/                  reference classification datasets (historical;
                        the bench tooling was retired with the v1 classifier)
baseline/               frozen web-app capture baselines (fidelity probes)
docs/                   ARCHITECTURE, ROADMAP, TECHNICAL_DECISIONS, UI_SPEC,
                        RELATED_PROJECTS, UI_REFERENCES, integration/
                        (frozen-engine phases 15–22 + SensMe architecture
                        reports)
```

The native Rust app lives in `apps/macroquad/` — integrated in December 2026
from the standalone `~/projects/sensme-macroquad-poc` workspace; as a member
of this workspace it consumes the engine crates directly through its
`src/appcore/` layer.

## Companion repositories

The reverse-engineering effort that produced the frozen classifier, and the
Macroquad PoC that became the native shell, live in sibling workspaces —
versioned as their own **private** GitHub repositories:

| Repository | Local path | What it is |
|---|---|---|
| [sensme-channels-re](https://github.com/brunon80/sensme-channels-re) | `~/projects/decomps/sensme_channels` | The reverse-engineering workspace: Ghidra decompiles of the PSP SensMe Channels EBOOT, phase studies (`phase2`–`phase18c`), DSP/feature specs and validation reports, golden/differential test vectors, and the **frozen `sensme-orig` engine source** vendored byte-pinned into `crates/sensme-orig/` here. |
| [sensme-orig-draft](https://github.com/brunon80/sensme-orig-draft) | `~/projects/sensme_channels` | The earliest single-file draft of the engine port — superseded by the frozen release in `sensme-channels-re`; kept for provenance. |
| [sensme-macroquad-poc](https://github.com/brunon80/sensme-macroquad-poc) | `~/projects/sensme-macroquad-poc` | The standalone Macroquad exploration (Phases 1–8) that validated the PSP-faithful UI in hardware and became `apps/macroquad/` in December 2026. |

Full details — layout, what each repo tracks vs. keeps local-only, and the IP
rules that govern them — in
[docs/RELATED_PROJECTS.md](docs/RELATED_PROJECTS.md).

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — system design, analysis pipeline, data model
- [docs/ROADMAP.md](docs/ROADMAP.md) — phases and measurable milestones
- [docs/TECHNICAL_DECISIONS.md](docs/TECHNICAL_DECISIONS.md) — ADR log
- [docs/UI_SPEC.md](docs/UI_SPEC.md) — PSP-faithful UI specification (fidelity gate)
- [docs/RELATED_PROJECTS.md](docs/RELATED_PROJECTS.md) — companion repos (RE
  workspace, engine draft, Macroquad PoC), their GitHub links and local paths
- [docs/integration/](docs/integration/) — frozen-engine integration record
  (discovery, decisions, audits, hardening; Phases 15–22)
- [AGENTS.md](AGENTS.md) — engineering rules for humans and AI agents

## Development prerequisites

- Rust (stable, via [rustup](https://rustup.rs)) — pinned in `rust-toolchain.toml`
- A C compiler (`build-essential` / Xcode CLT / MSVC) — required by bundled SQLite
- Node.js ≥ 22 + pnpm ≥ 9 (web app only)
- wasm-pack (web app: rebuilding the WASM package)

## Quick start

```sh
cargo build                 # workspace
cargo test                  # all tests (incl. vendored-engine tests in CI)
cargo run -p moodwave-cli -- psp-analyze track.mp3    # analyze one file
cargo run -p moodwave-cli -- scan <dir>               # scan into SQLite
pnpm install                # JS workspaces
pnpm --filter @moodwave/web dev    # web app (dev server)
pnpm --filter @moodwave/web wasm         # rebuild WASM from Rust sources
pnpm --filter @moodwave/web build        # production build
```

The web app's behavior gates (Chromium/Firefox loops, media session, mobile,
normalizer, marquee, grid, mouse, metadata) live in `apps/web/scripts/*.mjs`
(Playwright) — see `docs/ROADMAP.md` Phase 4.

## Legal

Moodwave is an independent implementation. It is not affiliated with, endorsed
by, or containing code or assets from Sony Corporation. Original Sony assets
(icon, fonts, backgrounds) are used only as internal study references and are
never shipped; all shipped visual assets are clean-room reimplementations.
The `sensme-orig` crate is a clean-room Rust reconstruction of the original
analysis algorithm, validated against captures — not Sony code.
See `docs/UI_REFERENCES/PROVENANCE.md`.
