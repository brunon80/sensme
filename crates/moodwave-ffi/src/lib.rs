//! UniFFI bindings surface for Moodwave shells (ADR-007).
//!
//! This crate is a thin translation layer: it exposes the frozen PSP SensMe
//! classification engine (via `moodwave-psp-orig` + `moodwave-audio`'s PCM
//! decode) with FFI-safe records. All logic stays in the Rust crates
//! (AGENTS.md §2: shells never contain business logic).

use moodwave_core::models::{Channel, TONE_AXES};

uniffi::setup_scaffolding!("moodwave_ffi");

/// Errors surfaced to shells.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    #[error("analysis failed: {detail}")]
    Analysis { detail: String },
}

/// Versioned feature vector crossing the FFI boundary (PSP engine layout v2).
#[derive(uniffi::Record)]
pub struct FfiFeatureVector {
    pub algorithm_version: String,
    pub feature_vector_version: u32,
    /// Ordered per the PSP engine layout (see `moodwave-wasm` docs).
    pub values: Vec<f32>,
}

/// Tone-axis + channel scores for one track. The frozen PSP engine produces
/// channel scores only; the 12 tone axes stay in the contract shape but are
/// filled empty (the v1 tone-axis classifier was removed in Phase 16).
#[derive(uniffi::Record)]
pub struct FfiClassification {
    /// Axis scores, ordered to match `axis_names` (all zero for the PSP engine).
    pub axis_scores: Vec<f32>,
    pub axis_names: Vec<String>,
    /// Channel scores, ordered to match `channel_ids`.
    pub channel_scores: Vec<f32>,
    pub channel_ids: Vec<String>,
    pub weights_version: String,
}

/// Analyze + classify result bundle.
#[derive(uniffi::Record)]
pub struct FfiAnalysisResult {
    pub features: FfiFeatureVector,
    pub classification: FfiClassification,
}

/// Decode + analyze + classify one audio file with the frozen PSP engine.
///
/// # Errors
/// [`FfiError::Analysis`] when the file cannot be decoded, or its PCM rate or
/// channel count is outside the native engine's supported set.
#[uniffi::export]
pub fn analyze_and_classify(path: String) -> Result<FfiAnalysisResult, FfiError> {
    let pcm = moodwave_audio::load_pcm(&path).map_err(|e| FfiError::Analysis {
        detail: e.to_string(),
    })?;
    let out = moodwave_psp_orig::analyze_pcm(&pcm).map_err(|e| FfiError::Analysis {
        detail: e.to_string(),
    })?;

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

    let features = FfiFeatureVector {
        algorithm_version: moodwave_psp_orig::PSP_ENGINE_VERSION.into(),
        feature_vector_version: 2,
        values,
    };
    let classification = FfiClassification {
        axis_scores: vec![0.0; 12],
        axis_names: TONE_AXES.iter().map(|s| (*s).to_string()).collect(),
        channel_scores: moodwave_psp_orig::channel_scores(out.mask).to_vec(),
        channel_ids: Channel::ALL.iter().map(|c| c.id().to_string()).collect(),
        weights_version: moodwave_psp_orig::PSP_ENGINE_VERSION.into(),
    };
    Ok(FfiAnalysisResult {
        features,
        classification,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyze_and_classify_wav_roundtrip() {
        // reuse the formats fixture (3 s 440 Hz tone)
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/formats/tone.wav"
        );
        let res = analyze_and_classify(path.to_string()).unwrap();
        let fv = &res.features;
        let cls = &res.classification;
        assert_eq!(fv.algorithm_version, moodwave_psp_orig::PSP_ENGINE_VERSION);
        assert_eq!(fv.feature_vector_version, 2);
        assert_eq!(fv.values.len(), 28);
        assert_eq!(cls.axis_scores.len(), 12);
        assert!(cls.axis_scores.iter().all(|v| *v == 0.0));
        assert_eq!(cls.channel_scores.len(), 13);
        assert_eq!(cls.axis_names.len(), 12);
        assert_eq!(cls.channel_ids.len(), 13);
        assert!(cls.channel_scores.iter().all(|v| *v == 0.0 || *v == 1.0));
        assert_eq!(cls.weights_version, moodwave_psp_orig::PSP_ENGINE_VERSION);
    }

    #[test]
    fn analyze_missing_file_errors() {
        // Platform temp dir: CI runners have no `/tmp/opencode`.
        let missing = std::env::temp_dir()
            .join(format!(
                "moodwave-definitely-missing-{}.wav",
                std::process::id()
            ))
            .to_string_lossy()
            .into_owned();
        assert!(matches!(
            analyze_and_classify(missing),
            Err(FfiError::Analysis { .. })
        ));
    }
}
