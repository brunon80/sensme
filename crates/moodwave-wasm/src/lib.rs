//! WebAssembly surface over the Moodwave core (ADR-016).
//!
//! The web shell owns persistence (IndexedDB) and I/O; this crate exposes
//! the deterministic analysis + classification pipeline to JavaScript.
//! Every returned object follows the `contracts/generated/` ts-rs types.
//!
//! All functions are pure: same input bytes ⇒ same output vectors on every
//! platform (determinism discipline, AGENTS.md §2; cross-arch decode
//! determinism is gated by the aarch64 CI job).

use wasm_bindgen::prelude::*;

use moodwave_core::models::{Channel, ChannelScores, Classification, FeatureVector, ToneAxes};

/// Surface Rust panics (with backtrace text) in the browser console instead
/// of a bare `RuntimeError: unreachable`.
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
}

/// Analyze + classify result bundle returned to JS (camelCase per the
/// contract types).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AnalysisResult {
    feature_vector: moodwave_core::models::FeatureVector,
    classification: Classification,
    /// Per-track loudness for the Dynamic Normalizer (ADR-018).
    #[serde(default)]
    loudness: Option<moodwave_audio::loudness::Loudness>,
    /// Static playback gain for the Dynamic Normalizer (ADR-018).
    #[serde(default)]
    normalizer_gain: Option<f32>,
    /// Recoverable decode-error accounting (M-6): `skippedPackets > 0` means
    /// the analysis used incomplete audio and the result is **degraded**, not
    /// a clean success. Fatal decode failures never reach this bundle — they
    /// reject the call.
    decode_report: moodwave_audio::DecodeReport,
    /// Start of the analyzed window in the decoded track, in milliseconds
    /// (Phase 20, GAP-2b): the native seek offset (≈15 s), or 0 when the
    /// short-file clamp applied.
    analysis_window_start_ms: u64,
}

/// Feature-vector layout version for PSP-engine outputs (Phase 16 layout).
const PSP_FEATURE_VECTOR_VERSION: u32 = 2;

/// Decode + analyze + classify with the frozen PSP SensMe Channels engine
/// (`sensme-orig`, vendored; driven through the `moodwave-psp-orig` adapter).
///
/// PCM contract: interleaved i16 at the original decoded rate/channels — no
/// downmix or resample before the engine. The engine analyzes the PSP analysis
/// window (≤ 969 output chunks). Feature-vector layout v2:
///   `[0..20)` 20 classifier pair accumulators; `[20]` final DB-column mask;
///   `[21]` run count; `[22]` session chunk count; `[23]` output chunks fed;
///   `[24]` faithful engine mask before fallback; `[25]` fallback applied (0/1);
///   `[26]` analysis channel count; `[27]` mono-unverified flag (GAP-6).
///
/// Channel scores are 1.0 for channels set by the mask (mapped onto the core
/// set via `moodwave_psp_orig::PSP_TO_CORE`), 0.0 otherwise; tone axes stay 0.
///
/// # Errors
/// JS `Error` when the bytes contain no decodable audio, or the PCM rate or
/// channel count is outside the native engine's supported set. Recoverable
/// per-packet corruption does not reject the call: it is reported through
/// `decodeReport` (M-6), and the classification is then degraded.
#[wasm_bindgen]
pub fn psp_analyze_and_classify(label: &str, bytes: &[u8]) -> Result<JsValue, JsError> {
    let inner = std::panic::catch_unwind(|| {
        // Bounded-memory streaming decode (Phase 17E, M-5): the PCM handed to
        // the engine is capped at the analysis-window prefix (bit-identical
        // outcome, asserted in `moodwave-psp-orig` tests), loudness is
        // accumulated incrementally over the whole track (bit-identical to
        // `measure(measurement_mono(full))`, asserted in `moodwave-audio`
        // differential tests), and the WP-3 packet accounting is unchanged.
        let streamed = moodwave_audio::load_pcm_streaming(label, bytes)
            .map_err(|e| JsError::new(&format!("{e}")))?;
        let out = moodwave_psp_orig::analyze_pcm(&streamed.pcm)
            .map_err(|e| JsError::new(&format!("{e}")))?;
        // Dynamic Normalizer inputs (ADR-018): loudness measured on a
        // measurement-only mono downmix of the decoded PCM (never fed to the
        // engine); gain is a pure function of it, stored for playback.
        let loud = streamed.loudness;
        let result = AnalysisResult {
            feature_vector: psp_feature_vector(&out),
            classification: psp_classification(&out),
            loudness: Some(loud),
            normalizer_gain: Some(moodwave_audio::loudness::normalizer_gain(&loud)),
            decode_report: streamed.report,
            analysis_window_start_ms: out.window_start_ms,
        };
        serde_wasm_bindgen::to_value(&result).map_err(|e| JsError::new(&e.to_string()))
    });
    match inner {
        Ok(r) => r,
        Err(p) => {
            let msg = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_string()))
                .unwrap_or_else(|| "panic in psp_analyze_and_classify".into());
            Err(JsError::new(&format!("psp engine panic: {msg}")))
        }
    }
}

/// Measurement-only mono downmix of interleaved i16 PCM for loudness (ADR-018).
/// Never fed to the engine — the engine performs its own native downmix.
///
/// Production streaming measures loudness incrementally during decode via
/// `moodwave_audio::loudness::mono_frame` (Phase 17E, M-5); this whole-track
/// form is retained as the test oracle for that formula's semantics.
#[cfg(test)]
fn measurement_mono(pcm: &moodwave_psp_orig::Pcm) -> Vec<f32> {
    let ch = (pcm.channels as usize).max(1);
    if ch == 1 {
        return pcm.samples.iter().map(|&s| s as f32 / 32768.0).collect();
    }
    pcm.samples
        .chunks(ch)
        .map(|frame| frame.iter().map(|&s| s as f32).sum::<f32>() / (ch as f32 * 32768.0))
        .collect()
}

fn psp_feature_vector(out: &moodwave_psp_orig::PspOutcome) -> FeatureVector {
    let mut values: Vec<f32> = Vec::with_capacity(28);
    for p in out.pairs {
        values.push(p as f32);
    }
    values.push(out.mask as f32);
    values.push(out.runs as f32);
    values.push(out.chunks as f32);
    values.push(out.fed_chunks as f32);
    values.push(out.engine_mask as f32);
    values.push(out.fallback_applied as u8 as f32);
    values.push(out.analysis_channels as f32);
    values.push(out.mono_unverified as u8 as f32);
    FeatureVector {
        algorithm_version: moodwave_psp_orig::PSP_ENGINE_VERSION.into(),
        feature_vector_version: PSP_FEATURE_VECTOR_VERSION,
        values,
    }
}

fn psp_classification(out: &moodwave_psp_orig::PspOutcome) -> Classification {
    // The mask is read as DB-column bits (the frozen `channel_mask()` layout,
    // and the corrected fallback layout) and mapped to core channels. This
    // replaces the legacy `mask >> cat & 1` category-ID-bit mis-mapping.
    let scores = moodwave_psp_orig::channel_scores(out.mask);
    Classification {
        axes: ToneAxes {
            scores: [0.0; 12],
            weights_version: moodwave_psp_orig::PSP_ENGINE_VERSION.into(),
        },
        channels: ChannelScores {
            scores,
            weights_version: moodwave_psp_orig::PSP_ENGINE_VERSION.into(),
        },
    }
}

/// Contract metadata the shell needs: engine version pins + channel ids
/// (display order). A plain struct so serde-wasm-bindgen emits a JS object
/// (not a Map).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ContractMeta {
    psp_algorithm_version: &'static str,
    pcm_conversion_version: &'static str,
    loudness_version: u32,
    analysis_window_version: &'static str,
    channels: [&'static str; 13],
}

#[wasm_bindgen]
pub fn contract_meta() -> JsValue {
    let meta = ContractMeta {
        psp_algorithm_version: moodwave_psp_orig::PSP_ENGINE_VERSION,
        pcm_conversion_version: moodwave_audio::PCM_CONVERSION_VERSION,
        loudness_version: moodwave_audio::loudness::LOUDNESS_VERSION,
        analysis_window_version: moodwave_psp_orig::ANALYSIS_WINDOW_VERSION,
        channels: Channel::ALL.map(|c| c.id()),
    };
    serde_wasm_bindgen::to_value(&meta).unwrap_or(JsValue::NULL)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome_with_mask(mask: u32) -> moodwave_psp_orig::PspOutcome {
        moodwave_psp_orig::PspOutcome {
            mask,
            engine_mask: mask,
            fallback_applied: false,
            kind2: vec![],
            kind3: vec![],
            pairs: [7; 20],
            runs: 61,
            chunks: 64,
            fed_chunks: 64,
            window_ms: 2975,
            window_start_ms: 14_994,
            analysis_channels: 2,
            mono_unverified: false,
        }
    }

    #[test]
    fn psp_mask_maps_to_core_channels() {
        // DB-column bits: jazz (0x400) → lounge (4), dance (0x800) → dance (6).
        let mask = 0x400 | 0x800;
        let c = psp_classification(&outcome_with_mask(mask));
        assert_eq!(c.channels.scores[4], 1.0);
        assert_eq!(c.channels.scores[6], 1.0);
        assert_eq!(c.channels.scores.iter().filter(|s| **s > 0.0).count(), 2);
        assert_eq!(c.axes.scores, [0.0; 12]);
        assert_eq!(
            c.channels.weights_version,
            moodwave_psp_orig::PSP_ENGINE_VERSION
        );
    }

    #[test]
    fn psp_feature_vector_layout_v2() {
        let mask = 0x400 | 0x800;
        let fv = psp_feature_vector(&outcome_with_mask(mask));
        assert_eq!(fv.feature_vector_version, PSP_FEATURE_VECTOR_VERSION);
        assert_eq!(fv.algorithm_version, moodwave_psp_orig::PSP_ENGINE_VERSION);
        assert_eq!(fv.values.len(), 28);
        assert_eq!(fv.values[0], 7.0); // first pair
        assert_eq!(fv.values[20], mask as f32); // final mask
        assert_eq!(fv.values[21], 61.0); // runs
        assert_eq!(fv.values[22], 64.0); // chunks
        assert_eq!(fv.values[23], 64.0); // fed chunks
        assert_eq!(fv.values[24], mask as f32); // engine mask
        assert_eq!(fv.values[25], 0.0); // fallback applied
        assert_eq!(fv.values[26], 2.0); // analysis channels
        assert_eq!(fv.values[27], 0.0); // mono unverified
    }

    #[test]
    fn psp_to_core_is_a_permutation() {
        let mut seen = [false; 13];
        for &i in &moodwave_psp_orig::PSP_TO_CORE {
            assert!(!seen[i], "duplicate core index {i}");
            seen[i] = true;
        }
        assert!(seen.iter().all(|s| *s));
    }

    #[test]
    fn measurement_mono_downmixes_stereo() {
        let pcm = moodwave_psp_orig::Pcm {
            sample_rate: 44_100,
            channels: 2,
            samples: vec![1000, -1000, 2000, 2000],
        };
        let mono = measurement_mono(&pcm);
        assert_eq!(mono.len(), 2);
        // frame 0 mean of (1000, -1000) = 0
        assert!((mono[0]).abs() < 1e-6);
        // frame 1 mean of (2000, 2000) = 2000/32768
        assert!((mono[1] - 2000.0 / 32768.0).abs() < 1e-6);
    }
}
