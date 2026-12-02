# SensMe Integration — Classification Pipeline (Phase 15)

End-to-end data flow design: file → PCM → frozen engine → mask → persistence →
existing PSP UI. Design only; nothing implemented.

---

## 1. End-to-end flow (target state)

```
1. User imports folder (File System Access API / webkitdirectory)      [unchanged]
2. importer.ts: per file — bytes, dedup key, music-metadata tags       [unchanged]
3. engine.analyze(label, bytes, psp=true) → worker                     [unchanged]
4. worker: psp_analyze_and_classify(label, bytes)                      [same JS signature]
   4a. symphonia decode → interleaved i16 PCM @ ORIGINAL rate/channels [NEW entry]
   4b. adapter: rate/channel gate → NativeChain → Session chunks →
        record_open_backfill → mask + kind2/kind3 + pairs/runs/chunks  [NEW engine]
   4c. loudness/normalizerGain measured on decode (ADR-018)            [see §6]
5. worker → { featureVector v2, classification(13 binary), loudness }  [unchanged shape]
6. importer: putRecord(rec, bytes) → IndexedDB                         [unchanged]
7. UI reads classification via memberChannels/entryTracks              [unchanged]
8. Playback via HTMLAudioElement + Blob URL + GainNode                 [unchanged]
```

The only changed stages are 4a/4b (inside WASM). Stages 1–3 and 5–8 keep their
current contracts, which is what guarantees PSP UI preservation.

## 2. Decode → PCM specifics

- New decode entry (see AUDIO_DECODING doc): symphonia → interleaved i16 at
  original rate/channels. **No downmix, no resample, no normalization.**
- Stereo is the validated path; mono is passed through but flagged
  (GAP-6 NOT_EXERCISED) in the analysis record.
- Rate gate at the adapter: {22 050, 32 000, 44 100, 48 000}. Outside →
  typed error `UnsupportedRate` (v1 policy; host-resample alternative
  documented and rejected for v1 because it breaks the bit-exact claim).

## 3. Chunking, tail handling, and session state

- The frozen engine consumes **full 1024-word Q14 chunks**; a partial trailing
  chunk is **dropped silently — native parity**. The integration must NOT pad
  the tail (no zero-padding, no repeat): padding would deviate from validated
  native behavior. This is verified behavior, not invented:
  `NativeChain::next_chunk` returns `None` below 1024 words (`lib.rs:1654`).
- Consequence: tracks shorter than one full chunk of 22 050 Hz words
  (≈46 ms after resampling) produce mask 0 with `chunks == 0`; the adapter
  surfaces `TooShort` instead of a silent 0.
- Session state (`Session.mem`, 5320 i32) + resampler phase/history
  (inside `NativeChain`) persist across chunk calls; a stream must never be
  processed with more than one `Session`/`NativeChain` pair.
- Because `NativeChain::new` requires the whole PCM, "incremental analysis"
  is incremental **only on the Session side** (chunk batches), never on the
  decode side.

## 4. Progress, cancellation, and yielding

- Worker loop (streaming form): `PspStream::push_chunks(BATCH)` per tick,
  `postMessage({type:'progress', id, done, total})` every batch; yield with
  `await new Promise(r => setTimeout(r, 0))` between batches so the worker
  stays responsive (WASM is synchronous; the JS event loop is the yield point).
  BATCH sized so each tick ≈ 50–100 ms (tune in Phase 16; no measured number
  claimed here).
- Cancellation: per-track generation token in the worker; on cancel the main
  thread sends `{type:'cancel', id}`; the worker drops the stream (registry
  entry freed) and stops posting. No wasm-thread termination exists — the
  token check between batches is the cancellation point.
- Import-level cancel (abort whole folder import): stop scheduling new tracks;
  in-flight track cancelled as above.

## 5. Failure handling

| Failure | Behavior |
|---|---|
| Undecodable/corrupt file | decode error → `{type:'error', id, message}` → record stored with `analysisError` state, no classification (UI already tolerates missing? — importer today skips persisting on error; keep: file listed as failed, bytes not stored) |
| Unsupported rate | `UnsupportedRate` error → same error path, message names the rate |
| Too short | `TooShort` error path |
| Gate-blocked (mask 0, chunks > 0) | **not an error**: product decision — keep current `fallback_mask` rule (with corrected bit layout) or store empty mask; decision required in Phase 16 (DISCOVERY §6) |
| Panic in engine | `catch_unwind` → `JsError` (existing pattern) |

## 6. Loudness / Dynamic Normalizer interaction

Today `loudness` + `normalizerGain` are measured on the **mono 44 100 f32**
decode the old PSP path used (ADR-018). The new decode is stereo/original-rate.
Decision for Phase 16: measure loudness on the new interleaved PCM (downmix
for measurement only, never fed to the engine) and bump `LOUDNESS_VERSION`
since the measurement input changes. Flagged as an open item; the normalizer
is a playback feature, not part of the frozen engine.

## 7. Throughput and parallelism

- One analysis worker, one track at a time (v1). The frozen engine has no
  internal threads; `Session` is per-track independent (API contract §9), so
  parallel workers are *safe* but multiply peak memory (§5 of DECODING doc) —
  deferred until memory numbers are measured.
- Avoid repeated decoding: bytes are stored once in IndexedDB; analysis runs
  once per (track, engine version). Re-analysis only on version bump
  (`rebuildLibrary()` exists, `importer.ts:153-185`).
- A single `Session` must **never** process multiple tracks — state is not
  resettable via the public API except by constructing a new `Session`.

## 8. Resume / interrupted analysis

- Analysis is per-track atomic: an interrupted track simply has no
  classification record; the next import/rebuild pass re-analyzes it.
- Whole-track buffering means mid-track resume is not meaningful (PCM must be
  complete anyway); resume granularity = track granularity.

## 9. Analysis window policy (open, must decide in Phase 16)

Native captures analyzed 969 chunks ≈ 45 s (PSP seek + fixed excerpt). The
frozen crate analyzes everything it is given. Options:

- **A. Whole track** (current app behavior): more pairs accumulation than the
  PSP ever produced → results may diverge from MUSICDB ground truth on long
  tracks. Cheapest decode-wise (already decoding whole file).
- **B. PSP-style window**: analyze first ~45 s (+ optional leading-silence
  seek heuristic — note the frozen crate has no seek; windowing is done by
  slicing PCM before the adapter). Highest fidelity to captured native
  behavior; needs a documented window constant.
- Recommendation: **B** for PSP fidelity (the product's stated mission), with
  the window constant recorded in the analysis record. Not decided here.
