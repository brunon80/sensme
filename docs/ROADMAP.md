# Moodwave Roadmap

Each phase has a **done gate** — measurable criteria. A phase is not done
until every criterion passes. Phases may overlap where noted.

> Update 2026-12-21: status reconciled with what is actually built. The v1
> classifier/bench phases (2–3) were completed as written, then superseded
> by the frozen PSP engine integration (Phases 15–22, `docs/integration/`);
> the native shell direction changed from Tauri/RN to a standalone Rust app
> (separate repo) plus the web app. Historical gates are kept verbatim with
> outcome notes.

## Phase 0/1 — Toolchain, architecture, workspace skeleton

Scope: install toolchain, approve architecture, create docs and a buildable
workspace skeleton.

Done gate:
- [x] Architecture approved (docs/ARCHITECTURE.md, ADR log started)
- [x] README.md, AGENTS.md, docs/ present
- [x] Rust stable installed via rustup, pinned in `rust-toolchain.toml`
- [x] C toolchain available (`build-essential`, `pkg-config`)
- [x] `cargo check --workspace && cargo test --workspace` green on skeleton
- [x] git repo initialized, first commit tagged `phase-1`

## Phase 2 — Moodwave Core

Scope: decode → features → SQLite → classification v0 → CLI.

Work items:
1. `moodwave-audio`: symphonia decode, mono/22.05 kHz resample (rubato), shared STFT stage.
2. Feature extractors (see ARCHITECTURE §3B): tempo/beat tracking, onset
   stats, energy, spectral, chroma/mode, HPSS, MFCC.
3. `moodwave-core`: library scan, lofty tags, SQLite schema + migrations, versioned analysis records.
4. `moodwave-classify`: tone-axis scoring v0 + channel mapping v0 (hand-tuned weights).
5. `moodwave-cli`: `analyze`, `classify`, `library scan`, `export`.
6. UniFFI spike: core callable from a minimal RN screen (de-risked early, not in Phase 5).
7. Golden-vector fixtures: synthetic + real CC-licensed audio; CI on x86-64 + aarch64.

Done gate:
- [x] `moodwave analyze <file>` prints a versioned feature vector for MP3/FLAC/OGG/M4A/WAV
- [x] Tempo within ±2 BPM on 20 synthetic click-track fixtures (all common BPMs 60–180)
- [x] ≥100 unit tests passing; golden vectors identical (±1e-4) on x86-64 and aarch64
- [x] `moodwave classify` assigns channels from stored vectors without re-decoding
- [x] UniFFI spike: typed API, Kotlin binding generation, typed calls over JNA on the
      JVM, and aarch64-linux-android cdylib build (see `spike/rn-spike/README.md`);
      emulator/device run still pending mobile tooling

Outcome note (2026-12-21): items 1–2 and 4 built the v1 pipeline that passed
these gates. The v1 classifier, its DSP modules, and the golden-vector gate
were then **removed** in the frozen-engine replacement (`8cce13a`, ADR-021):
the CLI is now `psp-analyze | scan | export`, decode feeds the frozen engine
at original rate (no resample stage), and cross-arch determinism is enforced
on decode/PCM parity instead of golden vectors (integer classifier is
deterministic by construction). `moodwave-core` (item 3) survives and is the
persistence layer for CLI + native app.

## Phase 3 — Benchmarking and calibration

Scope: reference datasets, agreement metrics, weight tuning.

Work items:
1. `docs/BENCHMARK_FORMAT.md` + `bench/` dataset format (JSON/CSV, provenance required).
2. Importers: Media Go-era exports, manual labels, community labels.
3. `moodwave-bench`: per-channel precision/recall/F1, confusion matrix, systematic-error report.
4. Calibration tool: grid/coordinate search over axis weights with bench delta report.
5. Validate the 12 tone-axis working set; rename/merge axes if evidence demands.
6. Classifier v1 with tuned weights.

Done gate:
- [x] ≥200 labeled tracks in `bench/` with recorded provenance (216 in
      `bench/datasets/synthetic-v1.json`; synthetic intent labels — human-labeled
      data still needed, follow-up F-1 in docs/BENCH_FINDINGS.md)
- [x] `moodwave bench` produces per-channel agreement report vs. reference labels
- [x] A documented v0→v1 weights change shows measured improvement on the bench
      (macro F1 0.510 → 0.984; docs/BENCH_FINDINGS.md)
- [x] Report identifies ≥3 systematic error classes with follow-up issues
      (4 classes, F-1…F-4 in docs/BENCH_FINDINGS.md)

Outcome note (2026-12-21): completed against the v1 classifier. The bench
tooling (`moodwave-bench`) was retired with the v1 classifier (ADR-021);
the datasets and findings docs are kept as historical/directional evidence
(see the retirement banner in `docs/BENCHMARK_FORMAT.md`). No human-labeled
dataset exists yet — the frozen engine is instead validated against PSP
captures in the reconstruction repository.

## Phase 4 — Application (web first, PSP-faithful UI)

Scope: React web app implementing the PSP experience, core compiled to
wasm. Decided 2026-11-25 (product owner): web ships first; the same React
UI is embedded by Tauri in Phase 5, so no work is wasted.

Sub-phases (gates between each):
- **4a Reference research** *(done)*: PSP photos/recordings captured by
  product owner into `references-local/` (never committed); provenance +
  interaction model in `docs/UI_REFERENCES/`.
- **4b Visual spec**: `docs/UI_SPEC.md` — per-screen layout, tokens,
  interaction flows; `contracts/design-tokens/` generated.
  Gate: spec approved by product owner; tokens package published. ✅ done
- **4c Implementation** *(done)*: `moodwave-wasm` crate (wasm-bindgen surface
  over the core) + React shell: folder import (File System Access API /
  directory input), analysis progress, channel carousel → now-playing →
  Web Audio playback, options menu.
  Gate: full analyze→browse→play loop in Chromium and Firefox. ✅ Verified
  2026-11-25: loop passes in Chromium (dev + preview) and Firefox
  (`apps/web/scripts/fourc-firefox.mjs`, Playwright).
- **4d Fidelity review**: each screen scored against the checklist (layout,
  color, typography, icons, animation timing, behavior).
  Gate: all screens pass review or have explicit, documented deviations.
  ✅ done — fidelity passes landed per screen (backdrops, card stack,
  water scene, marquee, caption chips); deviations documented in git history
  citing UI_SPEC sections.

Done gate:
- [x] Golden feature vectors identical (±1e-4) to native on
      `wasm32-unknown-unknown`, enforced in CI
      *(superseded 2026-12-02: the gate was removed with the v1 classifier;
      the frozen engine is integer-deterministic and CI now enforces
      decode/PCM parity on aarch64 — see ADR-021)*
- [x] Full analyze→browse→play loop in Chromium and Firefox
- [x] Library persists across reloads (IndexedDB) with versioned vectors
      (now v2 with engine fingerprint + automatic reprocessing)
- [x] OS media integration: now-playing metadata + transport controls in
      Windows/Linux desktop environments (Media Session API, ADR-017;
      gate: `apps/web/scripts/mediasession.mjs`)
- [x] Mobile-friendly web app: landscape-locked PSP scene, touch gestures
      and caption-button controls (UI_SPEC §9;
      gate: `apps/web/scripts/mobile.mjs`)
- [x] Dynamic Normalizer: per-track loudness → playback gain, recovered
      contract from the original EBOOT, clean-room algorithm
      (ADR-018, `docs/RE_DYNAMIC_NORMALIZER.md`;
      gate: `apps/web/scripts/normalizer.mjs`; native Rust app implements
      the same contract — schema-v3 loudness store + rodio gain stage with
      the PSP 3136-sample ramp, ADR-018 addendum +
      `apps/macroquad/docs/DYNAMIC_NORMALIZER_REPORT.md`)
- [x] Mouse input path: wheel steps, clickable chips/tiles/cards, drag
      scrub (UI_SPEC §9; gate: `apps/web/scripts/mouse.mjs`)
- [x] Metadata enrichment: MusicBrainz + Cover Art Archive (ADR-019;
      gate: `apps/web/scripts/metadata.mjs`)
- [x] Now-playing card stack rendered in Three.js with DOM fallback
      (frozen pre-Three.js baselines in `baseline/`; fidelity probes
      `baseline/probe-*.mjs`)
- [ ] Visual regression screenshots committed per screen
      *(partially: `baseline/` holds committed web captures + geometry;
      a per-screen automated regression suite is still ad-hoc)*

## Phase 5 — Platform-specific shells

Scope (as originally written): Tauri desktop (reuses the Phase 4 React UI),
React Native mobile.

**Direction changed (2026-12):** the native desktop direction taken was a
standalone **Rust app** (`~/projects/sensme-macroquad-poc`, separate repo):
Macroquad presentation over the directly-linked engine — no browser, no
WASM, no Tauri. It is a working native MVP (import → analyze → browse →
play, native folder picker, location-reference library, rodio playback),
validated on Windows (RTX 5070, WASAPI) and WSL2 Linux, and serves as the
de-facto desktop validation vehicle for the engine. Tauri/RN remain
planned, not built; the UniFFI spike (Phase 2) de-risks the future RN path.

Done gate (original, kept for reference):
- [ ] Golden feature vectors identical (±1e-4) on Android device, iOS device, desktop
      *(superseded by the integer-determinism note above)*
- [ ] Full channel→play loop on Android and iOS
- [ ] UI fidelity review passed on desktop and mobile (same checklist as 4d)
      *(desktop: passed for the native Rust app via frozen baselines +
      input probes; mobile: not started)*
- [ ] Installers build in CI for Windows, Linux, macOS *(not started)*

## Frozen-engine integration (Phases 15–22) — DONE

Scope: vendor the reverse-engineered PSP SensMe engine (frozen Phase 14
release from the reconstruction repo) as the canonical classifier, migrate
all shells to it, audit and harden. Full record in `docs/integration/`:

- **15** discovery + architecture (`SENSME_INTEGRATION_DISCOVERY.md`,
  `SENSME_*_ARCHITECTURE.md`, test plan)
- **16** implementation decisions + vendoring + adapter + migration
  (`PHASE16_IMPLEMENTATION_DECISIONS.md`, report) — legacy classifier removed
- **17** integration audits + remediation (17A–17E reports)
- **19** reconstruction consolidation audit
- **20** GAP-2b: native PSP analysis-window offset policy
  (`PHASE20_GAP2B_OFFSET_POLICY.md`, implementation report)
- **21** post-Phase-20 audit
- **22** commit & release hardening (`PHASE22_RELEASE_HARDENING_REPORT.md`)

Plus follow-up hardening on the integrated engine: bounded-memory analysis,
explicit degraded-decode reporting, PSP adapter parity across sample rates,
native window offset (commit `2531aea`).

## Native Rust app workstream (sensme-macroquad-poc) — MVP working

Separate repo, standalone Cargo workspace, engine crates vendored verbatim
(frozen engine integrity-gated). Built in its own phase sequence (see that
repo's README + `docs/`): PoC → portability → hardware rendering → Windows
native validation → channel selection → fidelity completion → now-playing
furniture → direct Rust integration → web-fidelity sweep (Phase 10) →
native import (folder picker, location-reference library, missing-file
eviction, embedded album art). Not part of this workspace; changes here do
not flow back automatically (one-way vendored snapshots).

## Standing quality gates (every commit, all phases)

- `cargo check --workspace && cargo test --workspace` green
- `cargo test --manifest-path crates/sensme-orig/Cargo.toml` green
  (vendored engine: integrity pins + engine tests; it is lint-excluded)
- `cargo fmt --check` + `cargo clippy --workspace --all-targets -D warnings` green
- Classifier/engine changes ship with parity evidence (adapter suite, CI
  aarch64 decode/PCM determinism); bench deltas no longer apply (ADR-021)
- UI changes cite their spec section
