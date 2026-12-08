//! Decoding to interleaved i16 PCM at the original rate/channels (ADR-015,
//! Phase 16).
//!
//! Decode via symphonia (pure Rust, ADR-002). The frozen PSP engine performs
//! its own PSP-faithful downmix + resample internally, so this crate hands it
//! the **original-rate interleaved i16 PCM** it was validated against — no
//! downmix, no resample, no normalization here (D-3).

use std::fs::File;

use thiserror::Error;

use moodwave_psp_orig::Pcm;

/// Version pin for the f32→i16 PCM conversion (D-12). Bump only if the
/// conversion formula changes; recorded alongside analyses for reproducibility.
pub const PCM_CONVERSION_VERSION: &str = "f32i16-1";

/// Errors from the decode stage.
#[derive(Debug, Error)]
pub enum AudioError {
    #[error("cannot read file {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("no decodable audio track in {0}")]
    NoAudioTrack(String),

    #[error("decode error in {0}")]
    Decode(String),

    #[error("decoded audio is empty: {0}")]
    Empty(String),
}

/// Accounting for recoverable decode errors (Phase 17D, M-6). A decode that
/// completes with `skipped_packets > 0` analyzed **incomplete audio** and must
/// be reported as degraded, not as a clean success.
///
/// Counting rule (deterministic for the same input + symphonia version):
/// only packets the decoder itself rejected with a per-packet `DecodeError`
/// are counted — that is the only layer that sees those packets, so no
/// double-counting is possible. Limitation: symphonia's format readers may
/// internally resync past corrupt frames before the decoder sees them; such
/// corruption is *not* observable and therefore not counted (see
/// `docs/integration/PHASE17D_WP3_M6_REPORT.md`). Clean stream end,
/// `ResetRequired`, and file truncation are normal termination, not
/// corruption, and are never counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodeReport {
    /// Packets decoded successfully and included in the PCM.
    pub decoded_packets: u64,
    /// Packets skipped because the decoder reported a recoverable per-packet
    /// decode error (corrupt audio data). Zero for clean files.
    pub skipped_packets: u64,
}

impl DecodeReport {
    /// True when any packet was skipped: the analysis used incomplete audio.
    pub fn degraded(&self) -> bool {
        self.skipped_packets > 0
    }
}

/// Decode `path` to interleaved i16 PCM at the **original** decoded rate and
/// channel count — the frozen engine's input contract (D-3). No downmix, no
/// resample, no normalization.
pub fn load_pcm(path: &str) -> Result<Pcm, AudioError> {
    load_pcm_with_report(path).map(|(pcm, _)| pcm)
}

/// Decode `path`, also returning the recoverable-error accounting (M-6).
pub fn load_pcm_with_report(path: &str) -> Result<(Pcm, DecodeReport), AudioError> {
    let file = File::open(path).map_err(|source| AudioError::Io {
        path: path.to_string(),
        source,
    })?;
    let mut hint = symphonia::core::formats::probe::Hint::new();
    if let Some(ext) = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
    {
        hint.with_extension(ext);
    }
    decode_pcm_reader(path, file, &hint)
}

/// Decode in-memory audio bytes (filename `label` used only for the format hint
/// and error messages) to interleaved i16 PCM at the original rate/channels.
/// This is the analysis entry point for the frozen PSP engine (web/wasm).
pub fn load_pcm_bytes(label: &str, bytes: &[u8]) -> Result<Pcm, AudioError> {
    load_pcm_bytes_with_report(label, bytes).map(|(pcm, _)| pcm)
}

/// Decode in-memory bytes, also returning the recoverable-error accounting
/// (M-6). The wasm analysis path uses this entry so degraded results are
/// reported instead of silently classified.
pub fn load_pcm_bytes_with_report(
    label: &str,
    bytes: &[u8],
) -> Result<(Pcm, DecodeReport), AudioError> {
    let mut hint = symphonia::core::formats::probe::Hint::new();
    if let Some(ext) = std::path::Path::new(label)
        .extension()
        .and_then(|e| e.to_str())
    {
        hint.with_extension(ext);
    }
    decode_pcm_reader(label, std::io::Cursor::new(bytes.to_vec()), &hint)
}

/// Result of the bounded-memory streaming decode (Phase 17E, M-5).
#[derive(Debug)]
pub struct StreamedDecode {
    /// Interleaved i16 PCM retained for the analysis window: at most
    /// `analysis_retention_frames(rate)` frames (native seek offset +
    /// ≈ 45 s window at every supported rate, Phase 20), or the whole track
    /// when shorter / the rate is unsupported.
    pub pcm: Pcm,
    /// Recoverable-error accounting over the **whole** file (WP-3, M-6).
    pub report: DecodeReport,
    /// Loudness measured over the **whole** decoded track, bit-identical to
    /// `measure(measurement_mono(full_pcm))` (ADR-018 semantics preserved).
    pub loudness: crate::loudness::Loudness,
}

/// Decode in-memory bytes with bounded working memory (M-5): the PCM kept
/// for the frozen engine is capped at the analysis-window prefix
/// (`moodwave_psp_orig::analysis_prefix_frames`), loudness accumulates
/// incrementally over the full track, and the WP-3 packet accounting is
/// unchanged. Every packet is still decoded (loudness needs the full
/// track); only the retained PCM is bounded.
///
/// Same error taxonomy as [`load_pcm_bytes_with_report`]: fatal failures
/// never produce a result; recoverable skips are counted.
pub fn load_pcm_streaming(label: &str, bytes: &[u8]) -> Result<StreamedDecode, AudioError> {
    let mut hint = symphonia::core::formats::probe::Hint::new();
    if let Some(ext) = std::path::Path::new(label)
        .extension()
        .and_then(|e| e.to_str())
    {
        hint.with_extension(ext);
    }
    decode_core(label, std::io::Cursor::new(bytes.to_vec()), &hint, true)
}

fn decode_pcm_reader<R>(
    label: &str,
    reader: R,
    hint: &symphonia::core::formats::probe::Hint,
) -> Result<(Pcm, DecodeReport), AudioError>
where
    R: symphonia::core::io::MediaSource + 'static,
{
    let streamed = decode_core(label, reader, hint, false)?;
    Ok((streamed.pcm, streamed.report))
}

/// The single decode loop shared by every entry point (no second decoder).
/// `streaming` selects the bounded-memory mode: PCM retention capped at the
/// rate's analysis prefix + incremental loudness accumulation. With
/// `streaming == false` the behavior is the pre-M-5 full-track decode
/// (loudness still accumulated — a few f64 ops per sample — but the full
/// PCM is retained and the loudness result is discarded by callers).
fn decode_core<R>(
    label: &str,
    reader: R,
    hint: &symphonia::core::formats::probe::Hint,
    streaming: bool,
) -> Result<StreamedDecode, AudioError>
where
    R: symphonia::core::io::MediaSource + 'static,
{
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::codecs::CodecParameters;
    use symphonia::core::errors::Error;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let mss = MediaSourceStream::new(Box::new(reader), Default::default());
    let mut reader = symphonia::default::get_probe()
        .probe(
            hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|_| AudioError::NoAudioTrack(label.to_string()))?;

    let track = reader
        .default_track(TrackType::Audio)
        .ok_or_else(|| AudioError::NoAudioTrack(label.to_string()))?;
    let track_id = track.id;
    let audio_params = match track.codec_params.as_ref() {
        Some(CodecParameters::Audio(a)) => a.clone(),
        _ => return Err(AudioError::NoAudioTrack(label.to_string())),
    };

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(
            &audio_params,
            &AudioDecoderOptions::default().gapless(false),
        )
        .map_err(|_| AudioError::Decode(label.to_string()))?;

    // Bounded retention target: seek offset + analysis prefix for rates the
    // frozen engine supports (Phase 20, GAP-2b; unsupported rates keep full
    // retention so the adapter's rejection path — and its error kind — is
    // unchanged).
    //
    // `gapless(false)` (Phase 20): the decoded stream stays in **raw decoder
    // coordinates** — frame-aligned, encoder delay/padding included — which
    // is the coordinate system of the Phase 18B native captures (the native
    // decoder performs no gapless trim). The adapter's window offset
    // (`analysis_window_offset_frames`) is defined in these coordinates.
    // Sample values are unchanged where the two modes overlap (verified
    // bit-exact, Phase 20 policy §1.3); only the trim is disabled.
    let rate = audio_params.sample_rate.map(|r| r as usize).unwrap_or(0);
    let prefix_frames: Option<usize> = if streaming {
        moodwave_psp_orig::analysis_retention_frames(rate as u32)
    } else {
        None
    };

    let mut samples: Vec<i16> = Vec::new();
    let mut channels = 0usize;
    let mut report = DecodeReport {
        decoded_packets: 0,
        skipped_packets: 0,
    };
    let mut loud = crate::loudness::LoudnessAccumulator::new();
    // Frame-alignment carry across packets: reproduces the whole-track
    // `chunks(ch)` semantics of the Phase 16 measurement downmix exactly,
    // whatever packet boundaries the decoder produces.
    let mut carry: Vec<i16> = Vec::new();

    loop {
        let packet = match reader.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(Error::ResetRequired) => break,
            Err(err) => {
                return Err(AudioError::Decode(format!("{label}: {err}")));
            }
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                report.decoded_packets += 1;
                if channels == 0 {
                    channels = decoded.num_planes();
                }
                // Convert this packet only: pinned f32→i16 (D-12), then the
                // f32 buffer is dropped — no whole-track f32 retention.
                let mut buf: Vec<f32> = Vec::new();
                decoded.copy_to_vec_interleaved(&mut buf);
                let mut sv: Vec<i16> = Vec::with_capacity(carry.len() + buf.len());
                sv.append(&mut carry);
                sv.extend(buf.iter().map(|&f| f32_to_i16(f)));
                drop(buf);
                // Retention: keep at most the analysis prefix (frame-
                // aligned); never grow the buffer past the cap so the
                // allocation itself stays bounded (truncate alone would
                // keep the full-track capacity).
                if let Some(pf) = prefix_frames {
                    let cap = pf.saturating_mul(channels.max(1));
                    let keep = cap.saturating_sub(samples.len()).min(sv.len());
                    samples.extend_from_slice(&sv[..keep]);
                } else {
                    samples.extend_from_slice(&sv);
                }
                // Loudness: mono frames in exact global sample order; the
                // sub-frame remainder carries into the next packet so the
                // frame boundaries match the whole-track `chunks(ch)`
                // semantics of the Phase 16 measurement downmix exactly
                // (`max(1)` mirrors its channel guard; `channels` is set
                // from the first decoded packet above).
                let ch = channels.max(1);
                let frames = sv.len() / ch;
                for f in 0..frames {
                    loud.push(crate::loudness::mono_frame(&sv[f * ch..(f + 1) * ch], ch));
                }
                carry = sv[frames * ch..].to_vec();
            }
            // Recoverable per-packet corruption: skip, but count it (M-6) —
            // this is the only layer that sees the packet, so the count
            // cannot double-count. The skip must never be silent.
            Err(Error::DecodeError(_)) => report.skipped_packets += 1,
            Err(err) => {
                return Err(AudioError::Decode(format!("{label}: {err}")));
            }
        }
    }

    // Trailing partial frame (only possible on malformed streams): the
    // whole-track `chunks(ch)` oracle would process it as a short frame —
    // reproduce that exactly.
    if !carry.is_empty() && channels > 0 {
        loud.push(crate::loudness::mono_frame(&carry, channels));
    }

    // Error taxonomy and check order identical to the pre-M-5 path:
    // channels default, then unknown-rate fatal, then empty.
    if channels == 0 {
        channels = 1;
    }
    if rate == 0 {
        return Err(AudioError::Decode(format!("{label}: unknown sample rate")));
    }
    if samples.is_empty() {
        return Err(AudioError::Empty(label.to_string()));
    }
    Ok(StreamedDecode {
        pcm: Pcm {
            sample_rate: rate as u32,
            channels: channels as u16,
            samples,
        },
        report,
        loudness: loud.finish(),
    })
}

/// Pinned f32 (−1..=1) → i16 conversion (D-12). Deterministic on every platform.
///
/// * scale ×32767 (maps [−1,1] → [−32767,32767])
/// * round half away from zero (`f32::round`)
/// * clamp to the i16 range after rounding
/// * NaN → 0; +Inf → +32767; −Inf → −32768
fn f32_to_i16(f: f32) -> i16 {
    if f.is_nan() {
        return 0;
    }
    let scaled = (f * 32767.0).round();
    if scaled >= 32767.0 {
        32767
    } else if scaled <= -32768.0 {
        -32768
    } else {
        scaled as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scratch dir under the platform temp dir, unique per test. Tests must
    /// not hardcode a machine-specific path: CI runners have no
    /// `/tmp/opencode`, and parallel tests must not collide.
    fn scratch_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("moodwave-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Write a mono PCM16 WAV for tests (no external fixture needed).
    pub fn write_test_wav(path: &str, rate: usize, samples: &[f32]) {
        let data_len = (samples.len() * 2) as u32;
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
        bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
        bytes.extend_from_slice(&(rate as u32).to_le_bytes());
        bytes.extend_from_slice(&((rate * 2) as u32).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(path, bytes).expect("write wav");
    }

    fn write_test_wav_stereo(path: &str, rate: usize, samples: &[f32]) {
        // duplicate the mono signal to both channels
        let frames = samples.len();
        let data_len = (frames * 2 * 2) as u32;
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
        bytes.extend_from_slice(&2u16.to_le_bytes()); // stereo
        bytes.extend_from_slice(&(rate as u32).to_le_bytes());
        bytes.extend_from_slice(&((rate * 4) as u32).to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            bytes.extend_from_slice(&v.to_le_bytes());
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(path, bytes).expect("write wav");
    }

    fn sine(freq: f32, secs: f32, rate: usize) -> Vec<f32> {
        (0..(secs * rate as f32) as usize)
            .map(|n| (2.0 * std::f32::consts::PI * freq * n as f32 / rate as f32).sin() * 0.8)
            .collect()
    }

    #[test]
    fn decode_preserves_amplitude_scale() {
        // decoded f32 stays in -1..=1 (symphonia normalized), so the i16 PCM
        // peak tracks the source amplitude, not a raw integer scale.
        let dir = scratch_dir("audio-amp");
        let wav = dir.join("amp.wav");
        let wav = wav.to_str().unwrap();
        write_test_wav(wav, 44_100, &sine(440.0, 1.0, 44_100));
        let pcm = load_pcm(wav).expect("decode");
        let peak = pcm.samples.iter().map(|s| s.abs()).fold(0i16, i16::max);
        assert!(
            ((peak as f32 / 32767.0) - 0.8).abs() < 0.05,
            "decoded peak amplitude {peak}, expected ~0.8 full-scale"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decode_missing_file_errors() {
        let missing = scratch_dir("audio-missing")
            .join("definitely-missing.wav")
            .to_str()
            .unwrap()
            .to_string();
        let err = load_pcm(&missing);
        assert!(matches!(err, Err(AudioError::Io { .. })));
    }

    // --- PCM-preserving decode entry (Phase 16) ---------------------------

    #[test]
    fn f32_to_i16_pinned_vectors() {
        assert_eq!(f32_to_i16(0.0), 0);
        assert_eq!(f32_to_i16(1.0), 32767);
        assert_eq!(f32_to_i16(-1.0), -32767);
        assert_eq!(f32_to_i16(f32::NAN), 0);
        assert_eq!(f32_to_i16(f32::INFINITY), 32767);
        assert_eq!(f32_to_i16(f32::NEG_INFINITY), -32768);
        // round half away from zero: 0.5 * 32767 = 16383.5 → 16384
        assert_eq!(f32_to_i16(0.5), 16384);
        assert_eq!(f32_to_i16(-0.5), -16384);
        // beyond full scale clamps
        assert_eq!(f32_to_i16(2.0), 32767);
        assert_eq!(f32_to_i16(-2.0), -32768);
    }

    #[test]
    fn load_pcm_bytes_preserves_rate_and_channels() {
        let dir = scratch_dir("audio-pcm");
        let wav = dir.join("pcm.wav");
        let wav = wav.to_str().unwrap();
        write_test_wav(wav, 44_100, &sine(440.0, 1.0, 44_100));
        let bytes = std::fs::read(wav).unwrap();
        let pcm = load_pcm_bytes("pcm.wav", &bytes).expect("decode pcm");
        assert_eq!(pcm.sample_rate, 44_100); // original rate, NOT resampled
        assert_eq!(pcm.channels, 1); // mono stays mono
        assert!((pcm.samples.len() as i64 - 44_100).abs() < 200);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_pcm_bytes_stereo_is_interleaved() {
        let dir = scratch_dir("audio-pcm-st");
        let wav = dir.join("st.wav");
        let wav = wav.to_str().unwrap();
        write_test_wav_stereo(wav, 48_000, &sine(440.0, 1.0, 48_000));
        let bytes = std::fs::read(wav).unwrap();
        let pcm = load_pcm_bytes("st.wav", &bytes).expect("decode pcm stereo");
        assert_eq!(pcm.sample_rate, 48_000);
        assert_eq!(pcm.channels, 2);
        assert_eq!(pcm.samples.len() % 2, 0); // interleaved frames
        let _ = std::fs::remove_dir_all(&dir);
    }
}
