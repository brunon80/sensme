//! Adapter around the frozen PSP SensMe engine (`sensme-orig`) — Phase 16.
//!
//! This crate is the single production classification path. It owns:
//!   * the PCM contract (interleaved i16 at the original rate/channels),
//!   * the native input chain + `Session` feeding, capped at the PSP analysis
//!     window (969 output chunks, D-8),
//!   * the gate-block fallback with the **corrected DB-column-bit** layout (D-9),
//!   * the PSP-category → Moodwave core-channel mapping (fixes the legacy
//!     category-ID-bit mis-mapping).
//!
//! It depends only on the frozen `sensme-orig` crate and never exposes engine
//! internals (`Session.mem`, debug setters, tables) across its boundary.
//!
//! Provenance tags (frozen API contract): **[N]** native-proven, **[V]**
//! validated vs captures, **[I]** inferred, **[U]** unvalidated.

use sensme_orig::tables::SLOT_CAT;
use sensme_orig::{NativeChain, Session, CATEGORY_TO_BIT};

/// Engine version pin recorded on every analysis (`algorithm_version` /
/// `weights_version`). Bump only on a re-vendor of a new frozen release.
pub const PSP_ENGINE_VERSION: &str = "psp-orig-0.1.0-frozen";

/// Analysis-window policy version (Phase 20, GAP-2b). The native PSP seeks
/// the raw decoder stream before analyzing (Phase 18B: raw sample 661 248 =
/// MPEG frame 574 = 14.994286 s at 44 100 Hz for 9/10 verified sources;
/// Trust at frame 573 — one frame earlier, mechanism unresolved, ±1-frame
/// fidelity bound). Bump when the window-selection policy below changes;
/// this is *adapter* policy, not engine code, so `PSP_ENGINE_VERSION` stays
/// byte-true for the frozen release.
pub const ANALYSIS_WINDOW_VERSION: &str = "seek15-1";

/// The PSP analysis window: the native app analyzed exactly 969 output chunks
/// (~45 s @ 22050 Hz) in every capture. The adapter feeds at most this many
/// chunks to the `Session` (D-8).
pub const MAX_CHUNKS: usize = 969;

/// Words per session chunk (1024 Q14 words @ 22050 Hz).
const CHUNK_WORDS: usize = 1024;
/// The engine's internal sample rate after the native input chain.
const ENGINE_RATE: u64 = 22_050;

/// PSP category names in `CATEGORY_NAMES` order (category-ID order, 0..12).
/// Exposed for diagnostics only; the mask itself is DB-column bits.
pub const PSP_CATEGORY_NAMES: [&str; 13] = [
    "jazz", "midnight", "morning", "night", "daytime", "active", "slow", "happy", "rock",
    "twilight", "sad", "ballad", "dance",
];

/// PSP category index (0..12, `PSP_CATEGORY_NAMES` order) → index into
/// `moodwave_core::Channel::ALL`. This is the authoritative channel mapping.
///
/// core order: energetic, relax, upbeat, mellow, lounge, emotional, dance,
/// extreme, morning, daytime, evening, night, midnight.
pub const PSP_TO_CORE: [usize; 13] = [
    4,  // jazz     → lounge
    12, // midnight → midnight
    8,  // morning  → morning
    11, // night    → night
    9,  // daytime  → daytime
    0,  // active   → energetic
    1,  // slow     → relax
    2,  // happy    → upbeat
    7,  // rock     → extreme
    10, // twilight → evening
    5,  // sad      → emotional
    3,  // ballad   → mellow
    6,  // dance    → dance
];

/// Minimum **input frames** at a supported rate that provably produce the
/// full 969-chunk analysis window bit-identically (Phase 17E, M-5).
///
/// Derived from the frozen resampler contract (verified against the vendored
/// implementation, not assumed):
///   * 22050: verbatim copy — 969 × 1024 Q14 words = 992 256 frames.
///   * 32000 / 48000: the polyphase resampler is chunk-synchronous — each
///     full `RS_IN_FRAMES[ridx]`-frame input chunk contributes exactly 1024
///     output words (partial tails are dropped), and its reads only reach
///     backward into the carried history, never past the current chunk —
///     so 969 full input chunks (969 × IN frames) are exactly sufficient.
///   * 44100: the decimation FIR emits `floor(dm.len() / 2)` words and word
///     `g` reads `dm[2g−37 ..= 2g+2]`, but only taps up to the last
///     non-zero one contribute — the frozen table's final tap is 0, so the
///     effective forward reach is index `2g+1` (derived from the table, not
///     assumed). The last word of chunk 969 (g = 992 255) then reads index
///     1 984 511, so 1 984 512 frames are needed (tight: one frame less
///     drops the final full chunk, asserted by test).
///
/// Feeding a PCM sliced to this prefix through the adapter yields a
/// bit-identical `PspOutcome` for any track at least this long (asserted
/// by test at every supported rate and channel count). With the Phase 20
/// window offset, the bounded pipeline retains `analysis_retention_frames`
/// (offset + this prefix) and the adapter selects the window itself.
pub fn analysis_prefix_frames(rate: u32) -> Option<usize> {
    let ridx = sensme_orig::native_rate_index(rate)?;
    let words = MAX_CHUNKS * CHUNK_WORDS; // 969 × 1024 = 992 256
    Some(match ridx {
        0 => words,
        1 => MAX_CHUNKS * sensme_orig::tables_resample::RS_IN_FRAMES[1] as usize,
        2 => {
            // Word g reads dm[2g−37+j] for tap j (base offset −37 is fixed
            // by the frozen FUN_0010d860 port). The last word needed is
            // g = words−1; only taps up to the last non-zero one change
            // the output, so the required length is one past that read.
            let taps = &sensme_orig::tables_resample::FIR_44100;
            let last_nz = taps.iter().rposition(|&t| t != 0).unwrap_or(taps.len() - 1) as i64;
            let idx_max = 2 * (words as i64 - 1) - 37 + last_nz;
            (idx_max + 1) as usize
        }
        3 => MAX_CHUNKS * sensme_orig::tables_resample::RS_IN_FRAMES[3] as usize,
        _ => unreachable!(),
    })
}

/// Native analysis-window seek offset in **input frames** (per-channel
/// sample positions) at a supported rate (Phase 20, GAP-2b).
///
/// The Phase 18B evidence (frozen repo, `SENSME_GAP2B_WINDOW_OFFSET_REPORT.md`)
/// shows the native app seeks the raw decoder stream to the last MPEG frame
/// boundary at or before exactly 15.000 s — `floor(15 × rate / 1152) × 1152`
/// raw decoder samples — then analyzes one contiguous 969 × 2048-frame
/// window. The native decoder performs no gapless trim, so the app decodes
/// in raw coordinates too (`gapless(false)` in `moodwave-audio`) and applies
/// this constant directly.
///
/// The 1152-sample floor is frame-aligned at every supported rate: MPEG-1
/// Layer III frames are 1152 samples (32 000/44 100/48 000 Hz); MPEG-2 Layer
/// III frames are 576 samples, which divides 1152 (22 050 Hz).
///
/// | Rate | Offset frames | Time |
/// |---|---|---|
/// | 22 050 | 330 624 | 14.994286 s |
/// | 32 000 | 479 232 | 14.976000 s |
/// | 44 100 | 661 248 | 14.994286 s (native frame 574) |
/// | 48 000 | 720 000 | 15.000000 s |
///
/// Trust's capture sits one frame (1 152 samples, 26.1 ms) earlier; the
/// mechanism is unresolved (18B) and no per-track heuristic is justified —
/// the accepted fidelity bound is ±1 MPEG frame.
pub fn analysis_window_offset_frames(rate: u32) -> Option<usize> {
    sensme_orig::native_rate_index(rate)?;
    Some((15_usize.saturating_mul(rate as usize) / 1152) * 1152)
}

/// Total input frames a bounded streaming decode must retain for the
/// offset window: seek offset + analysis prefix (Phase 20). `None` for
/// unsupported rates (full retention, unchanged rejection path).
pub fn analysis_retention_frames(rate: u32) -> Option<usize> {
    let off = analysis_window_offset_frames(rate)?;
    let prefix = analysis_prefix_frames(rate)?;
    off.checked_add(prefix)
}

/// Resolve the window for one decoded track: `(offset_frames, window_start_ms)`.
/// Short-file clamp (Phase 20 policy §5.1): a track no longer than the
/// offset is analyzed from sample 0 (native behavior for <15 s tracks is
/// unevidenced; this is the conservative deterministic fallback and keeps
/// short-file behavior identical to pre-Phase-20). Pure function of
/// `(rate, frames)` — deterministic, content-independent.
fn resolve_window(rate: u32, frames: usize) -> (usize, u64) {
    match analysis_window_offset_frames(rate) {
        Some(off) if frames > off => (off, (off as u64 * 1000) / rate as u64),
        _ => (0, 0),
    }
}

/// Interleaved i16 PCM at the original decoded rate and channel count — the
/// engine's input contract (D-3). No downmix, no resample, no normalization is
/// applied before the engine; the native input chain inside `sensme-orig` does
/// the PSP-faithful downmix + resample.
#[derive(Debug, Clone)]
pub struct Pcm {
    pub sample_rate: u32,
    pub channels: u16,
    /// Interleaved samples: frame `i` channel `c` is `samples[i * channels + c]`.
    pub samples: Vec<i16>,
}

/// Typed errors for inputs the frozen engine cannot faithfully process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PspError {
    /// Sample rate outside the native set {22050, 32000, 44100, 48000}. The
    /// engine returns 0 for these; production rejects instead (D-10).
    UnsupportedRate(u32),
    /// Channel count other than 1 (mono) or 2 (stereo).
    UnsupportedChannels(u16),
    /// The native input chain rejected the input (defensive; rate is gated first).
    ChainRejected,
}

impl core::fmt::Display for PspError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            PspError::UnsupportedRate(r) => write!(
                f,
                "unsupported sample rate {r} Hz (native engine accepts 22050/32000/44100/48000)"
            ),
            PspError::UnsupportedChannels(c) => {
                write!(f, "unsupported channel count {c} (mono or stereo only)")
            }
            PspError::ChainRejected => write!(f, "native input chain rejected the PCM"),
        }
    }
}

impl std::error::Error for PspError {}

/// Full result of one PSP-faithful analysis.
#[derive(Debug, Clone)]
pub struct PspOutcome {
    /// Final DB-column-bit mask (engine mask, or the fallback if applied).
    pub mask: u32,
    /// Faithful engine mask before any fallback (0 when the gate blocks).
    pub engine_mask: u32,
    /// True when the gate blocked and the product fallback supplied a channel.
    pub fallback_applied: bool,
    /// Category IDs from `record_query(2)` (IDs 0..4).
    pub kind2: Vec<i32>,
    /// Category IDs from `record_query(3)` (IDs 5..12).
    pub kind3: Vec<i32>,
    /// 20 accumulated classifier pair scores.
    pub pairs: [i64; 20],
    /// Classifier run counter.
    pub runs: i32,
    /// Chunk counter inside the session.
    pub chunks: i32,
    /// Output chunks actually fed to the session (≤ `MAX_CHUNKS`).
    pub fed_chunks: usize,
    /// Duration of the analyzed window in milliseconds.
    pub window_ms: u64,
    /// Start of the analyzed window in the decoded (raw-coordinate) track, in
    /// milliseconds (Phase 20, GAP-2b): the native seek offset, or 0 when the
    /// short-file clamp applied (track shorter than the offset).
    pub window_start_ms: u64,
    /// Channel count the analysis ran on (1 or 2).
    pub analysis_channels: u16,
    /// GAP-6: mono path is implemented but NOT_EXERCISED against a native
    /// capture; mono results are flagged unverified.
    pub mono_unverified: bool,
}

/// Gate-block fallback (D-9): same selection heuristic as the legacy
/// `fallback_mask` (argmin over pair slots with a real category), but emits a
/// **DB-column bit** via `CATEGORY_TO_BIT` instead of `1 << category_id`.
///
/// This is a product heuristic, not native behavior — the real PSP leaves a
/// gate-blocked track with no channel. Callers must flag it (`fallback_applied`).
fn fallback_mask_db(pairs: &[i64; 20]) -> u32 {
    let mut best: Option<(i64, usize)> = None;
    for s in 0..20 {
        let cat = SLOT_CAT[s];
        if cat < 0 {
            continue;
        }
        let v = pairs[s];
        if best.is_none_or(|(bv, _)| v < bv) {
            best = Some((v, cat as usize));
        }
    }
    best.map_or(0, |(_, c)| CATEGORY_TO_BIT[c])
}

/// Map a DB-column-bit mask to 13 core-channel scores (1.0 = member, 0.0 = not).
///
/// Reads the mask as **DB-column bits** (`CATEGORY_TO_BIT`), the layout the
/// frozen `channel_mask()` and the corrected fallback both produce. This is the
/// fix for the legacy `mask >> cat & 1` mis-mapping.
pub fn channel_scores(mask: u32) -> [f32; 13] {
    let mut scores = [0.0f32; 13];
    for cat in 0..13 {
        if mask & CATEGORY_TO_BIT[cat] != 0 {
            scores[PSP_TO_CORE[cat]] = 1.0;
        }
    }
    scores
}

/// Streaming handle that retains the `Session` + `NativeChain` so a caller can
/// feed chunks in batches (progress/cancel) and finish. Streaming and whole-track
/// results are bit-identical: both drive the same `Session`/`NativeChain` pair
/// through the same capped loop (the frozen path is pure integer arithmetic).
pub struct PspStream {
    chain: NativeChain,
    session: Session,
    fed: usize,
    exhausted: bool,
    channels: u16,
    mono_unverified: bool,
    window_start_ms: u64,
}

impl PspStream {
    /// Create a stream, gating rate/channels, then applying the native
    /// analysis-window seek (Phase 20, GAP-2b): the frozen engine is fed the
    /// PCM slice `[offset, offset + prefix]` in raw decoder coordinates —
    /// the engine itself has no seek and stays untouched. Short tracks fall
    /// back to offset 0 (see `resolve_window`). Does not feed any chunks yet.
    pub fn new(pcm: &Pcm) -> Result<Self, PspError> {
        if sensme_orig::native_rate_index(pcm.sample_rate).is_none() {
            return Err(PspError::UnsupportedRate(pcm.sample_rate));
        }
        if pcm.channels != 1 && pcm.channels != 2 {
            return Err(PspError::UnsupportedChannels(pcm.channels));
        }
        let ch = pcm.channels as usize;
        let frames = pcm.samples.len() / ch;
        let (offset, window_start_ms) = resolve_window(pcm.sample_rate, frames);
        let start = offset * ch;
        let window_len = analysis_prefix_frames(pcm.sample_rate)
            .unwrap_or(frames - offset)
            .saturating_mul(ch);
        let end = start.saturating_add(window_len).min(pcm.samples.len());
        let chain = NativeChain::new(
            &pcm.samples[start..end],
            pcm.sample_rate,
            pcm.channels as u32,
        )
        .ok_or(PspError::ChainRejected)?;
        Ok(Self {
            chain,
            session: Session::configured(),
            fed: 0,
            exhausted: false,
            channels: pcm.channels,
            mono_unverified: pcm.channels == 1,
            window_start_ms,
        })
    }

    /// Feed up to `n` more chunks (bounded by `MAX_CHUNKS` and the chain end).
    /// Returns the number actually fed.
    pub fn push(&mut self, n: usize) -> usize {
        let mut done = 0;
        while done < n && self.fed < MAX_CHUNKS {
            match self.chain.next_chunk() {
                Some(c) => {
                    self.session.push_chunk_native(&c);
                    self.fed += 1;
                    done += 1;
                }
                None => {
                    self.exhausted = true;
                    break;
                }
            }
        }
        done
    }

    /// True when the window is full or the chain is exhausted.
    pub fn is_done(&self) -> bool {
        self.fed >= MAX_CHUNKS || self.exhausted
    }

    /// Chunks fed so far.
    pub fn fed_chunks(&self) -> usize {
        self.fed
    }

    /// Finish: run the record-open backfill, read the mask/queries/diagnostics,
    /// and apply the gate-block fallback if the engine mask is empty.
    pub fn finish(self) -> PspOutcome {
        let Self {
            mut session,
            fed,
            channels,
            mono_unverified,
            window_start_ms,
            ..
        } = self;
        session.record_open_backfill();
        let engine_mask = session.channel_mask();
        let kind2 = session.record_query(2);
        let kind3 = session.record_query(3);
        let pairs = session.debug_pairs();
        let (_p, runs, chunks) = session.debug_state();

        let (mask, fallback_applied) = if engine_mask == 0 {
            (fallback_mask_db(&pairs), true)
        } else {
            (engine_mask, false)
        };

        PspOutcome {
            mask,
            engine_mask,
            fallback_applied,
            kind2,
            kind3,
            pairs,
            runs,
            chunks,
            fed_chunks: fed,
            window_ms: (fed as u64 * CHUNK_WORDS as u64 * 1000) / ENGINE_RATE,
            window_start_ms,
            analysis_channels: channels,
            mono_unverified,
        }
    }
}

/// Analyze a whole track through the frozen engine (default path, D-4).
///
/// Equivalent to a `PspStream` fed to completion; bit-identical by construction.
pub fn analyze_pcm(pcm: &Pcm) -> Result<PspOutcome, PspError> {
    let mut stream = PspStream::new(pcm)?;
    stream.push(usize::MAX);
    Ok(stream.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_stereo(rate: u32, seconds: usize) -> Pcm {
        let n = (rate as usize) * seconds;
        let mut samples = Vec::with_capacity(n * 2);
        for i in 0..n {
            let v = (8000.0 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / rate as f64).sin())
                as i16;
            samples.push(v);
            samples.push(-v);
        }
        Pcm {
            sample_rate: rate,
            channels: 2,
            samples,
        }
    }

    #[test]
    fn channel_scores_reads_db_column_bits() {
        // jazz(0) + morning(2) + active(5) → DB bits 0x400|0x001|0x020.
        let mask = sensme_orig::categories_to_mask(&[0, 2], &[5]);
        assert_eq!(mask, 0x400 | 0x001 | 0x020);
        let s = channel_scores(mask);
        // lounge(4), morning(8), energetic(0) set; everything else clear.
        assert_eq!(s[4], 1.0);
        assert_eq!(s[8], 1.0);
        assert_eq!(s[0], 1.0);
        let set: Vec<usize> = (0..13).filter(|i| s[*i] >= 0.5).collect();
        assert_eq!(set, vec![0, 4, 8]);
    }

    #[test]
    fn channel_scores_empty_mask_is_all_zero() {
        let s = channel_scores(0);
        assert!(s.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn fallback_emits_db_bit_not_category_bit() {
        // Make slot 0 (SLOT_CAT[0] = 4 = daytime) the argmin → DB bit 0x002.
        let mut pairs = [1000i64; 20];
        pairs[0] = -5000;
        let m = fallback_mask_db(&pairs);
        assert_eq!(m, CATEGORY_TO_BIT[4]); // daytime DB bit
        assert_eq!(m, 0x002);
        assert_ne!(m, 1 << 4); // NOT the category-ID-bit layout
    }

    #[test]
    fn rate_gate_rejects_unsupported() {
        let pcm = Pcm {
            sample_rate: 16_000,
            channels: 2,
            samples: vec![0; 4096],
        };
        assert_eq!(
            PspStream::new(&pcm).err(),
            Some(PspError::UnsupportedRate(16_000))
        );
    }

    #[test]
    fn channel_gate_rejects_three_channels() {
        let pcm = Pcm {
            sample_rate: 44_100,
            channels: 3,
            samples: vec![0; 4096],
        };
        assert_eq!(
            PspStream::new(&pcm).err(),
            Some(PspError::UnsupportedChannels(3))
        );
    }

    #[test]
    fn short_clip_matches_analyze_native() {
        // A clip shorter than the window: the adapter feeds every full chunk,
        // so its engine mask must equal the frozen analyze_native exactly.
        let pcm = sine_stereo(44_100, 2);
        let out = analyze_pcm(&pcm).unwrap();
        let want = sensme_orig::analyze_native(&pcm.samples, pcm.sample_rate, pcm.channels as u32);
        assert_eq!(out.engine_mask, want);
        assert!(out.fed_chunks < MAX_CHUNKS);
    }

    #[test]
    fn streaming_equals_whole_track() {
        let pcm = sine_stereo(44_100, 3);
        let whole = analyze_pcm(&pcm).unwrap();

        let mut st = PspStream::new(&pcm).unwrap();
        while !st.is_done() {
            st.push(7); // arbitrary batch size
        }
        let streamed = st.finish();

        assert_eq!(whole.mask, streamed.mask);
        assert_eq!(whole.engine_mask, streamed.engine_mask);
        assert_eq!(whole.pairs, streamed.pairs);
        assert_eq!(whole.runs, streamed.runs);
        assert_eq!(whole.chunks, streamed.chunks);
        assert_eq!(whole.fed_chunks, streamed.fed_chunks);
    }

    #[test]
    fn window_caps_at_max_chunks() {
        // 60 s at 44100 = offset (15 s) + window (45 s) exactly: far more
        // than 969 output chunks inside the window; feeding must cap.
        let pcm = sine_stereo(44_100, 60);
        let out = analyze_pcm(&pcm).unwrap();
        assert_eq!(out.fed_chunks, MAX_CHUNKS);
    }

    // --- exhaustive mask-mapping gate (the latent-bug fix) -----------------

    #[test]
    fn every_single_db_bit_maps_to_its_core_channel() {
        for cat in 0..13 {
            let mask = CATEGORY_TO_BIT[cat];
            let s = channel_scores(mask);
            let set: Vec<usize> = (0..13).filter(|i| s[*i] >= 0.5).collect();
            assert_eq!(
                set,
                vec![PSP_TO_CORE[cat]],
                "category {cat} ({}) mis-mapped",
                PSP_CATEGORY_NAMES[cat]
            );
        }
    }

    #[test]
    fn full_mask_sets_all_thirteen_core_channels() {
        let all_db: u32 = CATEGORY_TO_BIT.iter().fold(0, |m, b| m | b);
        let s = channel_scores(all_db);
        assert_eq!((0..13).filter(|i| s[*i] >= 0.5).count(), 13);
    }

    #[test]
    fn unknown_high_bits_are_ignored() {
        // Bits above the 13 DB columns (bit 13 and up) must not create phantom
        // channels. (Bit 12 = 0x1000 is rock's real DB bit, so it is excluded.)
        let s = channel_scores(0xFFFF_E000);
        assert!(s.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn category_ids_round_trip_through_scores() {
        // kind2 (0..4) + kind3 (5..12) → mask → scores must equal mapping the
        // category IDs directly through PSP_TO_CORE.
        let kind2: Vec<i32> = vec![0, 2, 4];
        let kind3: Vec<i32> = vec![5, 8, 11];
        let mask = sensme_orig::categories_to_mask(&kind2, &kind3);
        let s = channel_scores(mask);
        let mut expect = [0.0f32; 13];
        for id in kind2.iter().chain(kind3.iter()) {
            expect[PSP_TO_CORE[*id as usize]] = 1.0;
        }
        assert_eq!(s, expect);
    }

    // --- sample-rate parity matrix (Phase 17C, M-4) ------------------------
    //
    // Differential parity between the adapter's execution paths at every
    // rate the frozen contract supports (`native_rate_index`). No expected
    // masks are hardcoded: whole vs streamed vs the frozen `analyze_native`
    // are compared against each other on identical PCM. Per-rate engine
    // correctness against native captures lives in the frozen repo corpus;
    // these tests pin that the adapter drives it identically on every path.

    const SUPPORTED_RATES: [u32; 4] = [22_050, 32_000, 44_100, 48_000];

    fn sine_mono(rate: u32, seconds: usize) -> Pcm {
        let n = (rate as usize) * seconds;
        let samples = (0..n)
            .map(|i| {
                (8000.0 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / rate as f64).sin())
                    as i16
            })
            .collect();
        Pcm {
            sample_rate: rate,
            channels: 1,
            samples,
        }
    }

    /// Compare every contract-visible value of two outcomes (the API surface
    /// `PspOutcome` exposes; engine internals are not part of the contract).
    fn assert_outcome_eq(a: &PspOutcome, b: &PspOutcome, ctx: &str) {
        assert_eq!(a.mask, b.mask, "{ctx}: mask");
        assert_eq!(a.engine_mask, b.engine_mask, "{ctx}: engine_mask");
        assert_eq!(a.pairs, b.pairs, "{ctx}: pairs");
        assert_eq!(a.runs, b.runs, "{ctx}: runs");
        assert_eq!(a.chunks, b.chunks, "{ctx}: chunks");
        assert_eq!(a.fed_chunks, b.fed_chunks, "{ctx}: fed_chunks");
        assert_eq!(a.kind2, b.kind2, "{ctx}: kind2");
        assert_eq!(a.kind3, b.kind3, "{ctx}: kind3");
        assert_eq!(a.window_ms, b.window_ms, "{ctx}: window_ms");
        assert_eq!(
            a.window_start_ms, b.window_start_ms,
            "{ctx}: window_start_ms"
        );
        assert_eq!(a.fallback_applied, b.fallback_applied, "{ctx}: fallback");
    }

    /// Drive a stream in fixed-size batches until done (batch sizes here are
    /// chosen to straddle the 969-chunk cap and chunk boundaries).
    fn stream_batched(pcm: &Pcm, batch: usize) -> PspOutcome {
        let mut st = PspStream::new(pcm).unwrap();
        while !st.is_done() {
            st.push(batch);
        }
        st.finish()
    }

    #[test]
    fn parity_short_stereo_all_rates_matches_analyze_native() {
        // Below the window: the adapter feeds every full chunk, so whole and
        // batched streaming must equal the frozen `analyze_native` exactly at
        // every supported rate. 2 s fixtures leave a partial trailing chunk
        // at every rate (no chunk period divides the frame count), pinning
        // the tail-drop semantics across all four resampler paths.
        for rate in SUPPORTED_RATES {
            let pcm = sine_stereo(rate, 2);
            let whole = analyze_pcm(&pcm).unwrap();
            let streamed = stream_batched(&pcm, 7);
            assert_outcome_eq(&whole, &streamed, &format!("{rate} short stereo"));
            let want = sensme_orig::analyze_native(&pcm.samples, rate, 2);
            assert_eq!(
                whole.engine_mask, want,
                "{rate} short stereo vs analyze_native"
            );
            assert!(
                whole.fed_chunks < MAX_CHUNKS,
                "{rate}: short clip hit the cap"
            );
        }
    }

    #[test]
    fn parity_long_stereo_all_rates_straddle_window_cap() {
        // 60 s at every supported rate = offset (15 s) + window (45 s)
        // exactly, so the full 969-chunk window fits and the cap must engage
        // (verified per rate: 1076 full input chunks available at every rate
        // before the cap), and whole-track and batched streaming must agree
        // bit-for-bit across the cap boundary.
        for rate in SUPPORTED_RATES {
            let pcm = sine_stereo(rate, 60);
            let whole = analyze_pcm(&pcm).unwrap();
            assert_eq!(
                whole.fed_chunks, MAX_CHUNKS,
                "{rate} long stereo: cap not reached"
            );
            let streamed = stream_batched(&pcm, 13);
            assert_outcome_eq(&whole, &streamed, &format!("{rate} long stereo"));
        }
    }

    #[test]
    fn parity_short_mono_all_rates_matches_analyze_native() {
        // Mono (the other contract-supported channel count): differential
        // parity only — this does NOT close GAP-6 (no native mono capture
        // exists); it pins that all adapter paths agree on the mono chain.
        for rate in SUPPORTED_RATES {
            let pcm = sine_mono(rate, 2);
            let whole = analyze_pcm(&pcm).unwrap();
            let streamed = stream_batched(&pcm, 7);
            assert_outcome_eq(&whole, &streamed, &format!("{rate} short mono"));
            let want = sensme_orig::analyze_native(&pcm.samples, rate, 1);
            assert_eq!(
                whole.engine_mask, want,
                "{rate} short mono vs analyze_native"
            );
            assert!(whole.mono_unverified, "{rate}: mono flag missing");
            assert!(
                whole.fed_chunks < MAX_CHUNKS,
                "{rate}: short mono hit the cap"
            );
        }
    }

    #[test]
    fn parity_long_mono_all_rates_straddle_window_cap() {
        for rate in SUPPORTED_RATES {
            let pcm = sine_mono(rate, 60);
            let whole = analyze_pcm(&pcm).unwrap();
            assert_eq!(
                whole.fed_chunks, MAX_CHUNKS,
                "{rate} long mono: cap not reached"
            );
            let streamed = stream_batched(&pcm, 13);
            assert_outcome_eq(&whole, &streamed, &format!("{rate} long mono"));
        }
    }

    #[test]
    fn dropped_stream_leaves_no_state_affecting_later_analysis() {
        // State isolation (M-4): all engine state is stream-local. Dropping a
        // partially fed stream mid-feed must not perturb a subsequent
        // analysis of the same PCM at any supported rate.
        for rate in SUPPORTED_RATES {
            let pcm = sine_stereo(rate, 3);
            let mut st = PspStream::new(&pcm).unwrap();
            st.push(5); // partial feed, then drop without finish()
            drop(st);
            let after = analyze_pcm(&pcm).unwrap();
            let fresh = analyze_pcm(&pcm).unwrap();
            assert_outcome_eq(&after, &fresh, &format!("{rate} after dropped stream"));
        }
    }

    // --- analysis-window prefix slicing (Phase 17E, M-5; Phase 20 offset) --
    //
    // The bounded-memory pipeline retains `analysis_retention_frames`
    // (seek offset + prefix) and the adapter feeds the engine the window
    // slice at the offset. These tests pin that the retention bound is
    // exactly sufficient (bit-identical outcome vs the full track) and
    // exactly tight (one frame less changes the outcome) at every rate.

    fn sine_pcm(rate: u32, frames: usize, channels: u16) -> Pcm {
        let samples = (0..frames * channels as usize)
            .map(|i| {
                (8000.0 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / rate as f64).sin())
                    as i16
            })
            .collect();
        Pcm {
            sample_rate: rate,
            channels,
            samples,
        }
    }

    #[test]
    fn prefix_slice_is_bit_identical_at_every_rate() {
        for rate in SUPPORTED_RATES {
            for ch in [1u16, 2] {
                let need = analysis_retention_frames(rate).unwrap();
                // retention + 3 s of extra audio: the full track produces
                // more than 969 chunks; the slice produces exactly 969.
                let full = sine_pcm(rate, need + 3 * rate as usize, ch);
                let sliced = sine_pcm(rate, need, ch);
                let want = analyze_pcm(&full).unwrap();
                assert_eq!(want.fed_chunks, MAX_CHUNKS, "{rate}/{ch}: cap not reached");
                let got = analyze_pcm(&sliced).unwrap();
                assert_outcome_eq(&want, &got, &format!("{rate} ch{ch} prefix slice"));
            }
        }
    }

    #[test]
    fn prefix_bound_is_tight() {
        // One frame below the retention bound must change the outcome: at
        // 22050/32000/48000 the final full chunk is lost (fed_chunks drops);
        // at 44100 the FIR's last word reads a zero instead of a real
        // sample, changing the pair accumulators. Either way the outcome is
        // NOT equal — proving the bound is minimal, not merely sufficient.
        for rate in SUPPORTED_RATES {
            let need = analysis_retention_frames(rate).unwrap();
            let full = sine_pcm(rate, need + 100, 2);
            let short = sine_pcm(rate, need - 1, 2);
            let want = analyze_pcm(&full).unwrap();
            let got = analyze_pcm(&short).unwrap();
            let differs = want.fed_chunks != got.fed_chunks
                || want.pairs != got.pairs
                || want.mask != got.mask;
            assert!(
                differs,
                "{rate}: retention-1 unexpectedly equals full outcome"
            );
        }
    }

    // --- GAP-2b analysis-window offset (Phase 20) --------------------------

    #[test]
    fn offset_exact_at_all_rates() {
        // The 18B seek model: floor(15 × rate / 1152) × 1152.
        assert_eq!(analysis_window_offset_frames(22_050), Some(330_624));
        assert_eq!(analysis_window_offset_frames(32_000), Some(479_232));
        assert_eq!(analysis_window_offset_frames(44_100), Some(661_248)); // native frame 574
        assert_eq!(analysis_window_offset_frames(48_000), Some(720_000));
        assert_eq!(analysis_window_offset_frames(16_000), None);
        assert_eq!(analysis_window_offset_frames(8_000), None);
    }

    #[test]
    fn offset_is_frame_boundary_floored_and_never_exceeds_15s() {
        for rate in SUPPORTED_RATES {
            let off = analysis_window_offset_frames(rate).unwrap();
            assert_eq!(off % 1152, 0, "{rate}: offset not 1152-floored");
            assert!(
                (off as f64) <= 15.0 * rate as f64,
                "{rate}: offset past 15 s"
            );
            assert!(
                (off as f64) > 15.0 * rate as f64 - 1152.0,
                "{rate}: offset more than one 1152-block below 15 s"
            );
            // Frame-aligned at the real MPEG frame size too (576 | 1152).
            assert_eq!(off % 576, 0, "{rate}: offset not 576-aligned");
        }
    }

    #[test]
    fn retention_is_offset_plus_prefix() {
        for rate in SUPPORTED_RATES {
            let want = analysis_window_offset_frames(rate).unwrap()
                + analysis_prefix_frames(rate).unwrap();
            assert_eq!(analysis_retention_frames(rate), Some(want));
        }
        assert_eq!(analysis_retention_frames(16_000), None);
    }

    #[test]
    fn window_start_recorded_at_offset_for_long_tracks() {
        for rate in SUPPORTED_RATES {
            let pcm = sine_pcm(rate, analysis_retention_frames(rate).unwrap() + 1000, 2);
            let out = analyze_pcm(&pcm).unwrap();
            let off = analysis_window_offset_frames(rate).unwrap();
            assert_eq!(out.window_start_ms, (off as u64 * 1000) / rate as u64);
            assert_eq!(out.fed_chunks, MAX_CHUNKS);
        }
    }

    #[test]
    fn short_file_clamp_analyzes_from_zero() {
        // len ≤ offset → offset 0, outcome identical to the pre-Phase-20
        // from-zero analysis (== frozen analyze_native on the same PCM).
        for rate in SUPPORTED_RATES {
            let off = analysis_window_offset_frames(rate).unwrap();
            for frames in [off, off - 1, off / 2] {
                let pcm = sine_pcm(rate, frames, 2);
                let out = analyze_pcm(&pcm).unwrap();
                assert_eq!(out.window_start_ms, 0, "{rate}/{frames}: clamp missed");
                let want = sensme_orig::analyze_native(&pcm.samples, rate, 2);
                assert_eq!(
                    out.engine_mask, want,
                    "{rate}/{frames}: clamp changed result"
                );
            }
        }
    }

    #[test]
    fn partial_window_above_offset_uses_tail_drop() {
        // offset < len < offset + prefix: window = [offset, len); the
        // outcome must equal analyze_native on exactly that slice.
        for rate in SUPPORTED_RATES {
            let off = analysis_window_offset_frames(rate).unwrap();
            let frames = off + analysis_prefix_frames(rate).unwrap() / 2;
            let pcm = sine_pcm(rate, frames, 2);
            let out = analyze_pcm(&pcm).unwrap();
            assert_eq!(out.window_start_ms, (off as u64 * 1000) / rate as u64);
            let slice = &pcm.samples[off * 2..frames * 2];
            let want = sensme_orig::analyze_native(slice, rate, 2);
            assert_eq!(out.engine_mask, want, "{rate}: partial window mismatch");
            assert!(
                out.fed_chunks < MAX_CHUNKS,
                "{rate}: unexpected full window"
            );
        }
    }

    #[test]
    fn offset_window_equals_frozen_engine_on_hand_sliced_window() {
        // The adapter's internal slicing must feed the frozen engine exactly
        // the [offset, offset+prefix] window: compare against
        // `analyze_native` run directly on that hand slice.
        for rate in SUPPORTED_RATES {
            for ch in [1u16, 2] {
                let off = analysis_window_offset_frames(rate).unwrap();
                let prefix = analysis_prefix_frames(rate).unwrap();
                let full = sine_pcm(rate, off + prefix + 5 * rate as usize, ch);
                let via_adapter = analyze_pcm(&full).unwrap();
                assert_eq!(via_adapter.fed_chunks, MAX_CHUNKS, "{rate}/{ch}: cap");
                let slice = &full.samples[off * ch as usize..(off + prefix) * ch as usize];
                let want = sensme_orig::analyze_native(slice, rate, ch as u32);
                assert_eq!(
                    via_adapter.engine_mask, want,
                    "{rate} ch{ch} offset window vs frozen engine on hand slice"
                );
            }
        }
    }

    #[test]
    fn window_moved_relative_to_track_start() {
        // The analyzed window is the offset slice, not the track start:
        // `window_start_ms` pins the seek, and the fed window content equals
        // the offset slice (pinned bit-for-bit via the frozen engine in the
        // test above). A stationary sine gives no reliable mask delta, so
        // the provenance field is the observable here.
        let rate = 44_100;
        let off = analysis_window_offset_frames(rate).unwrap();
        let long = sine_pcm(rate, off + analysis_prefix_frames(rate).unwrap() + 1000, 2);
        let out = analyze_pcm(&long).unwrap();
        assert_eq!(out.window_start_ms, (off as u64 * 1000) / rate as u64);
        assert_eq!(out.fed_chunks, MAX_CHUNKS);
    }

    #[test]
    fn offset_deterministic_across_repeats() {
        let pcm = sine_pcm(44_100, 60 * 44_100, 2);
        let a = analyze_pcm(&pcm).unwrap();
        for _ in 0..3 {
            let b = analyze_pcm(&pcm).unwrap();
            assert_outcome_eq(&a, &b, "repeat determinism");
        }
    }
}
