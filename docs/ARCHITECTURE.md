# Moodwave Architecture

Status: updated 2026-12-21 to describe the built MVP — the frozen PSP engine
integration (Phases 15–22, `docs/integration/`), the web shell, and the native
Rust app workstream. Changes to anything marked **Decision** require a new
ADR in `docs/TECHNICAL_DECISIONS.md`.

> History note: this document originally described a v1 pipeline (in-house
> feature extraction → 12 tone axes → channel scoring, 22.05 kHz mono). That
> pipeline was built, benchmarked, and then **replaced** by the reverse-
> engineered frozen PSP engine (ADR-021). The retired design survives in git
> history and in `docs/BENCH_FINDINGS.md`; sections below describe the
> current, shipped architecture.

## 1. System overview

```
┌──────────────────────────────────────────────────────────────────┐
│  Shells (thin; presentation + I/O only)                          │
│  ├─ apps/web — React 18 + Three.js, core via wasm-bindgen        │
│  │             (IndexedDB persistence, HTMLAudio playback)       │
│  └─ apps/macroquad — native Rust shell (ex sensme-macroquad-poc) │
│      Macroquad presentation, engine linked directly,             │
│      SQLite persistence, rodio playback, native folder picker    │
├──────────────────────────────────────────────────────────────────┤
│  moodwave-wasm (web)   │   appcore layer (native app)            │
│  moodwave-ffi (UniFFI) │   moodwave-cli                          │
├──────────────────────────────────────────────────────────────────┤
│  moodwave-psp-orig — adapter: PCM contract, native input chain,  │
│                      analysis-window policy, mask → channels     │
│  moodwave-audio — decode → interleaved i16 PCM (original rate),  │
│                   bounded-memory streaming, loudness             │
│  moodwave-core — models, scan (lofty + artwork), SQLite (v2)     │
├──────────────────────────────────────────────────────────────────┤
│  sensme-orig — FROZEN reverse-engineered PSP engine (vendored,   │
│  byte-pinned to the Phase 14 release, SHA-256 integrity-gated,   │
│  excluded from workspace linting; never edited)                  │
└──────────────────────────────────────────────────────────────────┘
```

**Decision — one Rust core, thin shells** (ADR-001, unchanged). Two shells
consume it today:

- **Web** (`apps/web/`): the primary shipped shell. React + Three.js UI over
  `moodwave-wasm`; library persists in IndexedDB (ADR-016); playback via
  `HTMLAudioElement` + Media Session API (ADR-017).
- **Native Rust app** (`apps/macroquad`): a Macroquad shell that links the
  engine crates directly (no WASM, no browser). A typed `appcore` layer owns
  a worker thread holding the single `Library` connection; the Macroquad UI
  drains typed events per frame. Playback via rodio; settings/favourites
  persist as JSON; import uses the native OS folder dialog (`rfd`). It grew
  out of the standalone
  [`sensme-macroquad-poc`](https://github.com/brunon80/sensme-macroquad-poc)
  workspace — see [RELATED_PROJECTS.md](RELATED_PROJECTS.md).

Tauri (desktop) and React Native (mobile) remain the planned shells of
ADR-008; neither is built. The native Rust app is the de-facto desktop
validation vehicle for the engine.

## 2. Crate map

| Crate | Responsibility | Key deps |
|---|---|---|
| `sensme-orig` | **Frozen** PSP SensMe analysis engine (clean-room Rust reconstruction of the original algorithm). Byte-identical to the Phase 14 release; `tests/integrity.rs` re-hashes the vendored files and fails on drift. Workspace-excluded: never formatted, never lint-edited. | (self-contained; `libm` declared) |
| `moodwave-psp-orig` | Maintained adapter around the frozen engine: PCM contract + rate gate, native input chain, streaming session state, analysis-window offset policy, channel-mask → 13-channel mapping, engine version constant. | sensme-orig |
| `moodwave-audio` | Decode (symphonia) → **interleaved i16 PCM at the file's original rate/channels** (no downmix, no resample before the engine); bounded-memory `load_pcm_streaming`; loudness measurement for the Dynamic Normalizer (ADR-018); decode-degradation reporting. | symphonia, moodwave-psp-orig (PCM contract) |
| `moodwave-core` | Domain models (Track incl. embedded artwork, FeatureVector, Classification, ChannelScores), directory scan (lofty tags + embedded album art), SQLite persistence (schema v2: migrations, `delete_track` eviction, clear-all). | rusqlite (bundled), lofty, serde, ts-rs |
| `moodwave-wasm` | wasm-bindgen surface: `psp_analyze_and_classify(label, bytes)`, `contract_meta()` (engine fingerprint components). | wasm-bindgen, moodwave-audio |
| `moodwave-ffi` | UniFFI `analyze_and_classify(path)` — frozen engine only. | uniffi, moodwave-audio |
| `moodwave-cli` | `psp-analyze`, `scan`, `export`. | clap, all of the above |

Dependency direction is strictly one-way: `psp-orig → sensme-orig`,
`audio → psp-orig`, `{wasm, ffi, cli} → audio + core`, shells → wasm/ffi.
No cycles. The vendored `sensme-orig` is consumed only through
`moodwave-psp-orig`.

Retired crates (removed in the frozen-engine replacement, commit `8cce13a`):
`moodwave-classify`, `moodwave-bench`, `moodwave-psp` (legacy FFT-512
classifier), and the v1 tone-axis DSP modules in `moodwave-audio`
(chroma/features/hpss/mfcc/onset/spectral).

## 3. Analysis pipeline (the heart)

**Decision (ADR-021) — the frozen PSP engine is the canonical
classifier.** There are no hand-tuned tone axes: the original SensMe
algorithm, reconstructed clean-room and validated against PSP captures,
assigns tracks directly to channels. End-to-end flow (detailed in
`docs/integration/SENSME_CLASSIFICATION_PIPELINE.md`):

```
1. import (File System Access API / native folder picker)
2. decode: symphonia → interleaved i16 PCM @ ORIGINAL rate/channels
   (rate gate {22 050, 32 000, 44 100, 48 000} Hz; mono passed through,
   flagged; anything else → typed UnsupportedRate error)
3. analysis-window policy (Phase 20 GAP-2b): native seek offset (~15 s)
   applied before classification; window start recorded per track
4. frozen engine: full 1024-word Q14 chunks, session state + resampler
   phase carried across chunks; partial trailing chunk dropped
   (native parity — never padded); too-short tracks → typed TooShort
5. channel mask → 13 binary channel memberships (DB-column-bit mapping;
   bit fallback only when the faithful mask is empty)
6. loudness measured on decode → Dynamic Normalizer gain (ADR-018)
7. persist: versioned record + engine fingerprint; UI reads stored
   classification — re-classification never re-decodes current tracks
```

Key invariants (all tested):

- **Determinism.** The frozen classifier is pure integer arithmetic —
  deterministic by construction on every target. Decode + PCM-conversion
  determinism is enforced in CI (x86-64 native + aarch64 under qemu-user).
  The legacy ±1e-4 golden-vector gate was retired with the v1 classifier.
- **Versioning (ADR-012).** Every record carries the engine fingerprint
  `psp-orig-0.1.0-frozen|f32i16-1|loud<loudness-version>|win-<window-version>`.
  Web stores it in IndexedDB and reprocesses the library automatically when
  a stored fingerprint goes stale; native shells compare against
  `PSP_ENGINE_VERSION` and re-analyze only tracks without a current
  classification.
- **Bounded memory.** Analysis streams (`load_pcm_streaming`); never
  full-library RAM (Phase 17D hardening).
- **Honest failures.** Per-track decode/analysis failures are reported and
  counted, never fatal and never silently swallowed; decode degradation is
  surfaced explicitly.

## 4. Persistence

Two store implementations, same domain model:

- **SQLite** (`moodwave-core`, rusqlite bundled) — CLI + native app.
  Schema v2 (additive migration from v1): `tracks` (tags, timing,
  `artwork BLOB` — embedded album art stored verbatim, NULL = none),
  `analyses` (versioned feature vector BLOB), `classifications`
  (channel scores + `weights_version` = engine fingerprint), cascade
  deletes. `delete_track` supports the native app's location-reference
  contract: a track whose file is missing at playback time is evicted
  (row + cascaded analysis/classification), and the queue continues with
  the next track.
- **IndexedDB** (web shell, ADR-016) — records carry tags, feature vector,
  classification, loudness/normalizer gain, decode report, analysis-window
  start, MusicBrainz enrichment fields (ADR-019), favourite/blocked flags,
  and embedded artwork; audio bytes live in a separate store. Version v2
  carries the engine fingerprint for automatic library reprocessing.

**Decision — re-classify never re-decodes.** Classification reads stored
vectors/masks only; only engine-version changes trigger re-analysis.

## 5. Shells and cross-platform strategy

- **Parity by construction:** pure-Rust engine, f32/int determinism, CI
  decode/PCM parity across x86-64 + aarch64.
- **Web:** core → WASM (`wasm-pack`, package committed under
  `crates/moodwave-wasm/pkg`); decode in WASM; File System Access API for
  import; HTMLAudio playback + Media Session; installable PWA; mobile
  landscape-locked touch adaptation (UI_SPEC §9).
- **Native Rust app (separate repo):** engine linked directly; one worker
  thread owns the `Library` connection (rusqlite is `Send` but not `Sync`);
  playback via rodio (WASAPI on Windows, ALSA/PulseAudio on Linux, honest
  "built without audio support" when disabled); native folder dialog via
  `rfd` (Windows IFileDialog / macOS NSOpenPanel / Linux XDG portal with
  zenity fallback) on its own thread with a tokio runtime; **location-
  reference library** — the picked folder path is persisted and audio is
  loaded on demand, never copied (eviction handles missing files).
- **Planned (not built):** Tauri 2 desktop reuse of the React UI, React
  Native mobile via UniFFI (ADR-008); mobile platform players behind a
  shell-level `Player` interface.

## 6. UI fidelity layer

**Decision — shared tokens, not shared components** (ADR-013, ADR-014,
unchanged). Web and the native app implement the same `docs/UI_SPEC.md`
(PSP reference spec) independently, consuming identical values from
`contracts/design-tokens/` (the native app reads a read-only copy at
`reference/tokens.json`). No modern-player drift; input is adapted per
platform, never redesigned (AGENTS.md §6).

Web rendering highlights (all post-4d fidelity passes): channel-selection
globe grid, now-playing card stack in Three.js (DOM fallback), water-surface
reflection scene tuned against PSP footage, marquee metadata scroll,
backdrop photos per channel, boot/empty/update states.

Fidelity gate per screen: layout, color, typography, icons, animation
timing, behavior — reviewed against `docs/UI_REFERENCES/`. The native app
additionally freezes pixel baselines (`shots/`) and runs native input probes
on both platforms. IP: clean-room assets only; provenance log mandatory.

## 7. Data flow (happy path)

```
pick folder / import
  → scan (lofty tags + embedded artwork; dedupe by path+mtime+size)
  → per pending track: decode → i16 PCM → window offset → frozen engine
      → 13-channel mask → store (SQLite / IndexedDB) with fingerprint
  → channel queues built from stored classifications
  → playback (HTMLAudio / rodio) with Dynamic Normalizer gain
  → missing file at play time → evict track → continue with next
```

## 8. Testing strategy

- **Integrity gate:** `crates/sensme-orig/tests/integrity.rs` re-hashes the
  vendored engine files against the Phase 14 pins; the crate is
  workspace-excluded so `cargo fmt`/`clippy` never touch it; its tests run
  explicitly in CI (`cargo test --manifest-path crates/sensme-orig/Cargo.toml`).
- **Engine parity:** `moodwave-psp-orig` suite (28 tests) covers the
  adapter across sample rates, chunking, tail handling, mask mapping, and
  the window-offset policy; `moodwave-audio` covers decode of every format
  fixture, streaming parity, bounded memory, and degraded-decode reporting.
- **Cross-arch determinism:** `moodwave-audio` suite executed on aarch64
  under qemu-user in CI (decode + pinned f32→i16 vectors).
- **Core:** schema migration + eviction + scan tests (in-memory SQLite).
- **Web:** Playwright behavior gates per feature (`apps/web/scripts/*.mjs`:
  four-channel loop in Chromium+Firefox, media session, mobile, normalizer,
  marquee, grid, mouse, metadata, migration) and frozen capture baselines
  (`baseline/`).
- **Native app:** 121 unit tests + engine tests + integrity gate; native
  input probes on Linux (WSL2) and Windows.
- UI: visual comparison against spec + frozen baselines; fidelity checklist
  in `docs/UI_SPEC.md`.

## 9. Known risks

| Risk | Mitigation |
|---|---|
| Frozen engine can't be improved in place | Re-vendor a new frozen release; fingerprint bump triggers automatic library reprocessing. Adapter-level fixes live in `moodwave-psp-orig`. |
| Rate-gated decode (4 rates only) | Typed `UnsupportedRate` error surfaced honestly; host-resample alternative documented and rejected for v1 (breaks bit-exact claim). |
| Float/decode non-determinism across arches | Integer classifier; CI aarch64 parity gate on decode/PCM. |
| No Sony ground truth | Engine validated against PSP captures in the reconstruction repo; bench datasets kept as historical directional evidence only. |
| Web WASM rebuild drift | `pnpm --filter @moodwave/web wasm` regenerates the committed package; CI checks the workspace. |
| Native app drifts from production crates | One-way vendored snapshots with integrity gate on the frozen engine; re-sync is a manual, documented step. |
| Mobile decode performance (planned shells) | Streaming decode, bounded memory, resumable queue design already in the engine path. |
