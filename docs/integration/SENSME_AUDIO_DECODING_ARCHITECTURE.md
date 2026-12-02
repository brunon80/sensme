# SensMe Integration — Audio Decoding Architecture (Phase 15)

Design only. No decoding code was implemented or modified.

---

## 1. Current decoding in the application (from source)

### 1.1 Analysis decoding (worker → WASM → symphonia)

- Entry: `moodwave_audio::load_mono_bytes(label, bytes, target_rate)`
  (`crates/moodwave-audio/src/audio.rs:74`).
- Pipeline: **symphonia 0.6** (`all` features) → interleaved **f32 at the
  original decoded rate** → **mono downmix** → **rubato FFT resampler to
  `target_rate`** → (peak normalize).
- The PSP path calls it with `target_rate = 44_100`
  (`crates/moodwave-wasm/src/lib.rs:106`), then `moodwave_psp::analyze_f32`.
- Format support (symphonia `all`): MP3, FLAC, OGG/Vorbis, WAV/AIFF,
  AAC-LC (incl. MP4/M4A container), Opus. Matches the importer's extension
  list `mp3, flac, ogg, oga, m4a, mp4, wav, aac` (`apps/web/src/engine/importer.ts:9`).
- Runs identically on every platform that runs the WASM build (pure Rust,
  no platform codecs) — a determinism property the app enforces (AGENTS.md §2).

### 1.2 Playback decoding (main thread)

- `HTMLAudioElement` + Blob URL of the stored bytes
  (`apps/web/src/engine/player.ts:126`); browser-native codec choice by MIME.
- Completely separate from analysis decoding. Not affected by this design.

### 1.3 What does **not** exist

- No `decodeAudioData`, no WebCodecs, no native/OS decoder adapters, no
  desktop wrapper (Phase 5 plans Tauri/RN but nothing is implemented).

---

## 2. The frozen engine's PCM contract (why the current path is wrong for it)

Authoritative contract (`SENSME_RUST_API_CONTRACT.md`, verified against
`sensme-orig/src/lib.rs`):

| Property | Requirement | Current app path |
|---|---|---|
| Sample type | `i16` signed | ❌ f32 |
| Channels | original count (1 or 2), interleaved | ❌ pre-downmixed to mono |
| Sample rate | **original** decoded rate ∈ {22 050, 32 000, 44 100, 48 000} | ❌ resampled to 44 100 by rubato |
| Downmix | engine does `((L+R)<<13)` internally | ❌ done by caller (different math) |
| Resampling | engine does FIR/polyphase internally, bit-exact vs PSP | ❌ done by caller (rubato, different math) |

**Double-resampling prevention (hard rule):** the analysis decode entry for
the frozen engine must stop at *interleaved PCM at the original rate and
channel count*. No `downmix_mono`, no `resample`, no peak normalization on
this path. The validated PSP path is **stereo**; feeding pre-downmixed mono
hits the NOT_EXERCISED mono branch (GAP-6) and skips the native downmix —
forbidden for faithful results.

---

## 3. Decoding options compared

### Option 1 — symphonia in WASM (new PCM-preserving entry) — **recommended**

New function (design): `load_pcm_bytes(label, bytes) -> Pcm { sample_rate,
channels, samples: Vec<i16> }` in `moodwave-audio` (or the new adapter crate):

- symphonia decode → `SampleBuffer` per packet → concatenate interleaved
  samples → convert to `i16` (see §4) → **no resample, no downmix**.
- Where the codec's native output format is S16 (e.g. FLAC 16-bit), samples
  can be taken bit-exact from `SampleBuffer::samples::<i16>()`; where the
  codec emits f32 (symphonia's MP3 decoder), the conversion in §4 applies.

| Criterion | Assessment |
|---|---|
| Browser compat | ✅ pure Rust in WASM; identical in every WASM browser |
| Desktop compat | ✅ same crate compiles natively (Tauri, CLI already use it) |
| Mobile compat | ✅ same crate via UniFFI (Phase 5) |
| Memory | holds whole-file bytes + whole-track PCM (see §5) |
| Streaming | symphonia is packet-incremental, but the frozen API needs whole-track PCM anyway (§5) |
| PCM extraction | ✅ direct |
| Channel preservation | ✅ interleaved, original count |
| Sample-rate preservation | ✅ original decoded rate |
| Decoder consistency | ✅ one decoder everywhere (web = desktop = mobile) |
| Licensing | MPL-3.0 (symphonia) — compatible with MIT/Apache-2.0 dual app under OSS attribution; already a shipped dependency |
| Formats | MP3, FLAC, OGG, WAV, AAC/M4A, Opus — matches importer list |

### Option 2 — Web Audio `decodeAudioData` (main thread or worker)

- ❌ Resamples to the AudioContext rate in some browsers (Chrome resamples;
  Safari behavior varies) — **violates the original-rate requirement**
  unless an OfflineAudioContext at the file's rate is used (extra complexity,
  still f32-only).
- ❌ Codec set is browser-dependent (Safari lacks some; Firefox/Chromium
  differ on Opus/AAC) — breaks cross-platform determinism.
- ❌ f32 output only; no native equivalent on desktop/mobile shells.
- Verdict: rejected for analysis. Keep browser decoding for **playback only**
  (status quo).

### Option 3 — HTMLAudioElement (no PCM access)

- ❌ No PCM extraction at all. Rejected.

### Option 4 — WebCodecs `AudioDecoder`

- ✅ Original rate/channels preserved; incremental.
- ❌ Codec registration is browser-dependent (AAC support varies; MP3 support
  only recent Chromium); no desktop/mobile equivalent; significant glue code.
- Would only pay off if whole-track memory (Option 1) proves unacceptable —
  but the frozen API still requires whole-track PCM, so WebCodecs buys only
  decode-time incrementality, not analysis incrementality.
- Verdict: not recommended for v1; revisit if memory limits are hit.

### Option 5 — OS/native decoders (Tauri commands, MediaExtractor, AVFoundation)

- ❌ Different decoders per platform → different PCM → different
  classifications. Violates the one-core determinism rule (AGENTS.md §2).
- Verdict: rejected for analysis; Phase 5 shells must route analysis decode
  through the same Rust crate.

**Recommendation: Option 1.** One pure-Rust decoder path (symphonia) feeding
the frozen engine on every platform; playback decoding stays browser-native.

---

## 4. f32 → i16 conversion policy (must be pinned in Phase 16)

The frozen engine consumes the i16 range the PSP's HLE decoders produced.
Where symphonia yields f32 (MP3), the boundary must convert:

- Proposed: `i16 = clamp(round(f * 32767.0), -32768, 32767)` with f in
  [-1.0, 1.0]; symphonia f32 is already full-scale.
- Alternatives (×32768, truncation) differ by ≤1 LSB — irrelevant to the
  DSP math's stability but **relevant to bit-exactness of the input**, so the
  constant must be recorded in the analysis record and never changed silently.
- **Decoder provenance caveat (must be documented in UI/reports, never
  claimed away):** all native captures are PPSSPP HLE-decoded PCM; physical
  Sony hardware decoder equivalence is NOT established
  (`SENSME_RELEASE_COMPATIBILITY.md §5`). Host-decoded PCM ≠ PSP-decoded PCM
  in general. The engine is bit-exact *given* the PCM; end-to-end equivalence
  to a physical PSP's classifications for the same file is not guaranteed.

---

## 5. Whole-track buffering and memory

The frozen public API is whole-track: `NativeChain::new(pcm, rate, channels)`
computes the full Q14 word stream before the Session consumes chunks
(`lib.rs:1633-1665`; the whole-stream model reproduces the native
chunk-synchronous phase/history carry bit-exactly). There is **no public
incremental resampler feed**. Therefore the app must hold, per track:

| Buffer | Size (assumptions: 3 min, 44 100 Hz stereo) | Notes |
|---|---|---|
| Encoded file bytes (IndexedDB) | ~3–12 MB | already stored today |
| Interleaved i16 PCM | 44 100×180×2×2 ≈ **31.8 MB** | new requirement |
| Intermediate f32 (symphonia, if not converted in place) | up to ≈ 63.5 MB | avoidable by per-packet conversion into the i16 buffer |
| Q14 word stream (`NativeChain`) | 22 050×180×4 ≈ **15.9 MB** | engine-internal |
| `Session` | ≈ 21 KB | engine-internal |
| **Peak estimate** | **≈ 50–115 MB** depending on conversion strategy | labeled estimate, not measured |

Mitigations (design):
- Convert f32→i16 per decoded packet into a single growing i16 buffer
  (no full f32 copy).
- Analyze one track at a time in the worker (no parallel tracks in v1).
- Long tracks (>10 min) may need a documented cap or the analysis-window
  policy (see DISCOVERY §6) — unresolved, flagged for Phase 16.

---

## 6. Format matrix (analysis path, Option 1)

| Format | symphonia decode | Typical decoded rate | Frozen-engine rate gate | Notes |
|---|---|---|---|---|
| MP3 | ✅ (f32 out) | 16/22.05/24/32/44.1/48 kHz | 22 050/32 000/44 100/48 000 ✅; 16/24 kHz ❌ rejected | 16/24 kHz MP3s exist; policy needed (DISCOVERY §6) |
| FLAC | ✅ (S16/S24/S32 native) | any (incl. 88.2/96) | >48 kHz ❌ rejected | 16-bit FLAC can be bit-exact i16 |
| OGG/Vorbis | ✅ (f32 out) | 44.1 kHz typical (48 possible) | ✅ | |
| WAV | ✅ (S16 native) | any | gate applies | |
| M4A/AAC | ✅ (f32 out) | 44.1/48/32/22.05 typical | ✅ | symphonia AAC-LC only (no HE-AAC) — decode failure must surface |
| Opus | ✅ | 48 kHz | ✅ | not in importer list today |

Decoder failures (corrupt file, unsupported profile) → typed error at the
WASM boundary → per-track error state in the library (see PERSISTENCE doc).
