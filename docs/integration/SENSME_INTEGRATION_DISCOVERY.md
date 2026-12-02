# SensMe Integration — Discovery Report (Phase 15)

**Date:** 2026-12-02
**Scope:** repository discovery, architecture analysis, compatibility analysis. No
production code in either repository was modified. No commits or pushes were created.

---

## 1. Repository boundaries

### 1.1 Main application — `~/projects/sensme/`

- **Absolute path:** `/home/bruno/projects/sensme`
- **Git repository:** yes. Branch `main`, 106 commits, working tree clean at
  discovery start. Remote: `git@github.com:brunon80/sensme.git`.
- **Product name:** *Moodwave* — cross-platform SensMe-inspired music
  intelligence app with a PSP-faithful UI.
- **Workspace:** hybrid pnpm + Cargo workspace.
  - `pnpm-workspace.yaml`: `apps/*`, `contracts/*`; pnpm 11.20.0; Node ≥ 22.
  - `Cargo.toml` workspace: `crates/*`; Rust edition 2021, `rust-version 1.89`,
    toolchain pinned via `rust-toolchain.toml` (stable + rustfmt + clippy).
- **Key versions:** React 18.3.1, Three.js 0.187.0, TypeScript 5.7.2,
  Vite 6.0.5, `music-metadata` 11.0.0, symphonia 0.6, rusqlite 0.43 (bundled),
  rustfft 6, rubato 5, wasm-bindgen 0.2, uniffi 0.32, ts-rs 12.

### 1.2 Frozen Rust reconstruction — `/home/bruno/projects/decomps/sensme_channels/`

- **Release ID:** `sensme-orig-0.1.0-phase14-frozen` (verified in
  `release/release_manifest.json`, `status: FROZEN`).
- **Not a Git repository** (research workspace; no `.git`).
- **Candidate ambiguity resolved:** a second directory
  `/home/bruno/projects/sensme_channels/sensme-orig/` exists but contains only a
  stale partial `src/lib.rs` (no `Cargo.toml`, no `tables.rs`, no
  `tables_resample.rs`, content differs from the frozen `lib.rs`). It is **not**
  the release. The only directory containing the Phase 14 release artifacts
  (`release/release_manifest.json` with the matching release ID) is
  `/home/bruno/projects/decomps/sensme_channels/`.

### 1.3 Repository relationship

- Two **completely separate** projects. Neither references the other:
  `grep -r "sensme-orig"` across the app repo (toml/ts/tsx/json/md, excluding
  node_modules/target) returns **zero** hits.
- No submodules, no symlinks, no workspace or `path =` dependencies between them.
- The app repo contains its own, older PSP-faithful Rust port
  (`crates/moodwave-psp`, see §4.2) — an independent implementation, not derived
  from the frozen crate.
- The frozen repo additionally holds all research artifacts (EBOOT binaries,
  phase1–14 captures, golden vectors, Python oracles). Only the five-file
  production library inventory (§2.1) is consumable by the application.

---

## 2. Frozen baseline verification (Phase 14 integrity)

All hashes recomputed on 2026-12-02 and compared against
`release/release_manifest.json` + `release/release_integrity.json`:

| File | sha256 (recomputed) | Matches manifest |
|---|---|---|
| `sensme-orig/src/lib.rs` | `2145292f9f49e2ac…599a` | ✅ |
| `sensme-orig/src/tables.rs` | `f6a23351f895df4e…49d6` | ✅ |
| `sensme-orig/src/tables_resample.rs` | `fc65f4c26a659c7a…326d` | ✅ |
| `sensme-orig/Cargo.toml` | `d22993b07220c07b…80c4` | ✅ |
| `sensme-orig/Cargo.lock` | `ecbb549a9d439605…4f5a` | ✅ |
| `sensme-orig/tests/native_dsp.rs` | `5cb3b2223731c284…d0db` | ✅ |
| `sensme-orig/tests/selection.rs` | `0ed60aa3dbf07a09…8058` | ✅ |
| `sensme-orig/tests/query_gate.rs` | `4ce2b9ba288c79aa…972b` | ✅ |
| `docs/reverse-engineering/SENSME_RELEASE_SPEC.md` | `06a12bb395e28227…c96a` | ✅ |
| `docs/reverse-engineering/SENSME_RELEASE_COMPATIBILITY.md` | `0121d76bbd8adee1…dfe5` | ✅ |
| `docs/reverse-engineering/SENSME_RUST_API_CONTRACT.md` | `b4f5bc045f090d45…685` | ✅ |
| `docs/reverse-engineering/SENSME_WASM_READINESS.md` | `950ee17e166558e5…27e9` | ✅ |
| `release/production_inventory.json` | `c578d1dd793649b1…210a` | ✅ |
| `release/wasm_readiness.json` | `e7bdd429d186dc60…d893` | ✅ |

**Container-file note (not a violation):** the manifest records
`release/release_integrity.json` as `a2175335…` while the on-disk file hashes to
`f6288261…`. The release tool documents this itself in
`release_integrity.json → deliverable_hashes_note`: *"release_manifest.json and
release_integrity.json are containers; their hashes here are the values as
written before this finalize pass updated them."* The integrity file's own
`post_finalize_hashes == post_freeze_hashes` and
`production_unchanged_since_freeze: true`. Production sources, tables, tests,
golden vectors (219/219) and all other deliverables match exactly.

**WASM compile re-check (non-invasive):**
`cargo build --release --target wasm32-unknown-unknown --lib` re-run in the
frozen repo → rc 0, artifact `target/wasm32-unknown-unknown/release/libsensme_orig.rlib`
(rlib, not loadable). Only `target/` (build output, not part of the frozen
inventory) was written. Production hashes re-verified **unchanged after the
build**.

### 2.1 Frozen production inventory (the only consumable surface)

- `sensme-orig/src/lib.rs` — full pipeline, `Session`, `NativeChain`, entry points
- `sensme-orig/src/tables.rs` — GMM/normalization/Bark/window/slot/FFT tables
- `sensme-orig/src/tables_resample.rs` — FIR + polyphase tables + rate config
- `sensme-orig/Cargo.toml` — declares `libm 0.2` (unused in `src/`)
- `sensme-orig/Cargo.lock`

Everything else in the frozen repo (EBOOT binaries, phase captures, golden
vectors, Python oracles, PPSSPP harnesses, examples) is research material and
**must not** be copied into the application.

---

## 3. Main application architecture (from source)

### 3.1 Crates (all fully implemented; 0 `todo!()`/`unimplemented!()`)

| Crate | Role | Status |
|---|---|---|
| `moodwave-core` | domain models, SQLite library (rusqlite), lofty tagging, scan | implemented; `db` feature gates filesystem deps for wasm |
| `moodwave-audio` | symphonia decode → mono f32 → rubato resample → STFT (rustfft) → 30-dim feature vector v1; loudness/normalizer (ADR-018) | implemented, golden-vector tested |
| `moodwave-classify` | 12 tone axes + 13 channel scores, weighted linear model, v0/v1 weights | implemented |
| `moodwave-psp` | **older independent PSP port** (see §4.2), libm-only | implemented |
| `moodwave-wasm` | wasm-bindgen surface (`cdylib`+`rlib`), built by `wasm-pack --target web` | implemented |
| `moodwave-ffi` | UniFFI (Kotlin/Swift) surface | implemented (device run pending Phase 5) |
| `moodwave-cli` | `analyze/classify/scan/export/psp-analyze/bench/generate/tune` | implemented |
| `moodwave-bench` | datasets, P/R/F1 metrics, calibration | implemented |

### 3.2 Web shell (`apps/web`)

- **Screens:** `boot → empty | carousel | nowplaying` (`src/App.tsx:28`).
- **Import:** File System Access API `showDirectoryPicker()` with
  `<input webkitdirectory>` fallback (`src/engine/importer.ts:25-55`).
  Accepted extensions: `mp3, flac, ogg, oga, m4a, mp4, wav, aac`
  (`importer.ts:9`).
- **Analysis:** file bytes → `engine.analyze(label, bytes, psp=true)` →
  single module Web Worker (`src/engine/worker.ts`) → WASM
  `psp_analyze_and_classify(label, bytes)` (default path).
- **Tags:** `music-metadata.parseBlob` (title/artist/album/duration/artwork);
  optional MusicBrainz/CoverArt enrichment (ADR-019).
- **Persistence:** raw IndexedDB (no `idb` lib). DB `moodwave`, version 1,
  stores `tracks` (keyPath `id`, autoIncrement, value `LibraryRecord`) and
  `audio` (key `id`, value raw file `Uint8Array`) — `src/engine/library.ts:14-31`.
- **Playback:** hidden `HTMLAudioElement` + Blob URL from stored bytes
  (`src/engine/player.ts:126`); Web Audio `MediaElementAudioSourceNode →
  GainNode` for the Dynamic Normalizer. Playback decoding is browser-native and
  independent of the analysis path.
- **WASM delivery:** `crates/moodwave-wasm/pkg` (wasm-pack `--target web`)
  consumed as `file:` dependency; `.wasm` loaded in the worker via Vite `?url`
  import; `optimizeDeps.exclude` in `vite.config.ts`.
- **PWA:** hand-written `public/sw.js` (cache name `moodwave-v5`,
  network-first navigation, cache-first assets incl. `.wasm`),
  `manifest.webmanifest` (standalone, landscape).
- **OS integration:** Media Session API (`src/engine/mediaSession.ts`).

### 3.3 Classification contract consumed by the UI

- `Classification = { axes: ToneAxes(12), channels: ChannelScores(13) }`
  (`contracts/generated/`).
- Channel display order (`Channel::ALL`):
  `energetic, relax, upbeat, mellow, lounge, emotional, dance, extreme,
  morning, daytime, evening, night, midnight`.
- UI consumption points (these must keep working unchanged):
  - `memberChannels(rec)` / `topChannel(rec)` — `src/engine/types.ts:71-88`
    (score ≥ 0.5 membership).
  - `entryTracks()` — `src/ui/channels.ts:69` (channel → track list).
  - `membershipDots()` — `src/ui/channels.ts:113` (now-playing dot grid).
  - `Carousel.tsx` (channel tiles), `NowPlaying.tsx` (card stack),
    `Scene.tsx`/`scene3d.ts`/`cards3d.ts` (Three.js water + 3D cards).
- The PSP path stores binary scores (1.0/0.0) and a v2 feature vector
  (20 pair scores + mask + runs + chunks, 23 f32 values) —
  `crates/moodwave-wasm/src/lib.rs:88-147`.

---

## 4. Compatibility analysis

### 4.1 PCM input contract (frozen engine — authoritative)

From `SENSME_RUST_API_CONTRACT.md` + direct source verification of `lib.rs`:

| Property | Requirement |
|---|---|
| Sample format | signed 16-bit integer (`i16`), little-endian semantics |
| Channels | 1 (mono) or 2 (stereo), **interleaved**; stereo downmix `((L+R)<<13)` and mono `s<<14` happen **inside** the engine (`native_downmix`) |
| Sample rate | **original decoded rate**, must be one of 22 050 / 32 000 / 44 100 / 48 000; any other rate → `native_rate_index → None` → `analyze_native` returns `0` |
| Resampling | performed **inside** the engine (22 050 verbatim; 44 100 40-tap FIR decimate; 32 000/48 000 polyphase). The caller must **never** pre-resample |
| Chunking | full 1024-word Q14 chunks; partial trailing chunk silently dropped (native parity) |
| Streaming state | `Session` (flat `Vec<i32>`, 5320 ints ≈ 21 KB) + `NativeChain` must be retained across chunk calls |
| Whole-track input | `NativeChain::new(pcm, rate, channels)` and `native_input_chain` take the **entire track PCM up front** — the public API has no incremental decoder feed |
| Output | `u32` 13-bit mask (bits 0..12 = **PSP DB column order**, see §4.3); `record_query(2/3)` returns category IDs |
| Errors | no error type: `None`/`0`/empty conventions; mask `0` is ambiguous (unsupported rate vs. gate-blocked) — the boundary must pre-validate |

### 4.2 Current app PSP path vs. frozen engine — implementation divergence

The app's `moodwave-psp` is an **older, different implementation**:

| Aspect | `moodwave-psp` (app, today) | `sensme-orig` (frozen, authoritative) |
|---|---|---|
| Input to engine | mono f32 at 44 100 (pre-downmixed + pre-resampled by `moodwave-audio`) | interleaved i16 at **original** rate + original channel count |
| Input chain | none (expects mono 22 050-style chunks) | native downmix + 44 100 FIR + 32k/48k chunk-synchronous polyphase resamplers (bit-exact vs captures) |
| FFT | FFT-512 model | native FFT-1024 fixed-point (`fft1024_native_inplace`), bit-exact 17 442/17 442 |
| Normalization | older model | includes D11 fix (NORM_MISC log-product), bit-exact 138 816/138 816 |
| query_gate | present | corrected blocking branch, bit-exact 156/156 |
| Leading-silence skip | `first_content_chunk()` (product heuristic, `moodwave-psp/src/lib.rs:1316`) | not implemented (native app used a stored seek position; frozen crate analyzes whatever PCM it is given) |
| Validation | app golden tests only | 219 golden vectors + native differential corpus (PPSSPP captures) |

**Conclusion:** the frozen crate supersedes `moodwave-psp` as the PSP-faithful
engine. The integration replaces the engine behind the existing WASM contract,
not the UI or the contract.

### 4.3 Discovered incompatibility — mask bit-layout mismatch (latent bug)

The frozen engine's `channel_mask()` returns **PSP DB column bits**
(`CATEGORY_TO_BIT`: bit0=morning, bit1=daytime, bit2=twilight, bit3=night,
bit4=midnight, bit5=active, bit6=slow, bit7=sad, bit8=happy, bit9=ballad,
bit10=jazz, bit11=dance, bit12=rock — confirmed against
`phase5/musicdb_groundtruth.json` column order).

The current app layer mixes layouts:

- `moodwave-psp::channel_mask()` → DB column bits (same table as frozen).
- `moodwave-psp::fallback_mask()` → `1 << category_id` (**category-ID bits**).
- `moodwave-wasm::psp_classification()` (`crates/moodwave-wasm/src/lib.rs:158-163`)
  reads `mask >> cat & 1` with `cat` indexing `CATEGORY_NAMES` order
  (`jazz, midnight, morning, …`) — i.e. it assumes **category-ID bits**.

Consequence: today, a native DB-layout mask is mis-mapped (e.g. native bit0
*morning* is read as category 0 *jazz* → `lounge`). The Phase 16 wrapper must
map **category IDs** (`record_query(2/3)`) or invert `CATEGORY_TO_BIT` before
applying `PSP_TO_CORE`. This is documented here, **not fixed** (Phase 15 scope).

### 4.4 Other incompatibilities / open product decisions

1. **Pre-resampling violation:** the current pipeline
   (`load_mono_bytes(label, bytes, 44_100)` → mono downmix → rubato resample)
   is exactly the double-resampling the frozen contract forbids. A new
   decode entry preserving rate + channels is required.
2. **Analysis window:** native captures are 969 chunks ≈ 45 s of 22 050 Hz
   audio — the PSP analyzed a fixed excerpt (with a stored seek). The frozen
   crate processes *all* PCM given. Whole-track vs. PSP-style window is an
   open product decision (affects results and cost).
3. **Gate-blocked mask = 0:** the app applies a product fallback
   (`fallback_mask`, "every track gets ≥1 channel"). Native behavior leaves
   the mask empty. Keep-or-drop the fallback is a product decision; if kept,
   it must use the correct bit layout.
4. **Mono input:** frozen GAP-6 — mono path implemented but NOT_EXERCISED by
   any native evidence. Host libraries contain mono files; policy needed.
5. **Unsupported rates:** files decoded at rates outside
   {22 050, 32 000, 44 100, 48 000} (e.g. 16/24 kHz MP3s, 88.2/96 kHz FLACs)
   are rejected by the frozen engine. Reject vs. host-resample (breaking the
   bit-exact claim) is an open decision.
6. **f32→i16 quantization:** symphonia yields f32 samples for some codecs;
   the frozen engine expects the i16 the PSP decoders produced. Scaling/round
   policy must be pinned; host decoder PCM ≠ PSP hardware decoder PCM
   (decoder provenance, §5 of `SENSME_RELEASE_COMPATIBILITY.md`).

---

## 5. PSP UI preservation guarantee

The proposed integration changes only what sits **behind**
`psp_analyze_and_classify` (engine + decode entry). The UI contract
(`Classification`, `ChannelScores[13]`, `memberChannels ≥ 0.5`, IndexedDB
`LibraryRecord`) is unchanged, so `Carousel`, `NowPlaying`, `channels.ts`,
the Three.js scenes, playback, PWA and Media Session are untouched. No UI
redesign is proposed or required.

---

## 6. Unresolved items (carried to Phase 16 review)

- Analysis-window policy (whole track vs ~45 s PSP-style window + seek heuristic).
- Gate-block fallback rule (keep product rule or faithful empty mask + UI handling).
- Mono and unsupported-rate policies.
- f32→i16 conversion constant (32767 vs 32768 scale, rounding).
- Retirement plan for `moodwave-psp` (keep as legacy `analyze_and_classify`-style
  path, or delete after the frozen engine lands).
- Mask-layout bug fix (§4.3) — must ship together with the engine swap
  (version bump forces re-analysis anyway).
