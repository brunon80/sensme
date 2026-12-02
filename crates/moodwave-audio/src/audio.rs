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

fn decode_pcm_reader<R>(
    label: &str,
    reader: R,
    hint: &symphonia::core::formats::probe::Hint,
) -> Result<(Pcm, DecodeReport), AudioError>
where
    R: symphonia::core::io::MediaSource + 'static,
{
    let (rate, interleaved, channels, report) = decode_interleaved_f32(label, reader, hint)?;
    if interleaved.is_empty() {
        return Err(AudioError::Empty(label.to_string()));
    }
    let samples: Vec<i16> = interleaved.iter().map(|&f| f32_to_i16(f)).collect();
    let pcm = Pcm {
        sample_rate: rate as u32,
        channels: channels as u16,
        samples,
    };
    Ok((pcm, report))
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

fn decode_interleaved_f32<R>(
    path: &str,
    reader: R,
    hint: &symphonia::core::formats::probe::Hint,
) -> Result<(usize, Vec<f32>, usize, DecodeReport), AudioError>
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
        .map_err(|_| AudioError::NoAudioTrack(path.to_string()))?;

    let track = reader
        .default_track(TrackType::Audio)
        .ok_or_else(|| AudioError::NoAudioTrack(path.to_string()))?;
    let track_id = track.id;
    let audio_params = match track.codec_params.as_ref() {
        Some(CodecParameters::Audio(a)) => a.clone(),
        _ => return Err(AudioError::NoAudioTrack(path.to_string())),
    };

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
        .map_err(|_| AudioError::Decode(path.to_string()))?;

    let mut out: Vec<f32> = Vec::new();
    let mut channels = 0usize;
    let mut report = DecodeReport {
        decoded_packets: 0,
        skipped_packets: 0,
    };
    let rate = audio_params.sample_rate.map(|r| r as usize).unwrap_or(0);

    loop {
        let packet = match reader.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(Error::ResetRequired) => break,
            Err(err) => {
                return Err(AudioError::Decode(format!("{path}: {err}")));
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
                let mut buf: Vec<f32> = Vec::new();
                decoded.copy_to_vec_interleaved(&mut buf);
                out.extend_from_slice(&buf);
            }
            // Recoverable per-packet corruption: skip, but count it (M-6) —
            // this is the only layer that sees the packet, so the count
            // cannot double-count. The skip must never be silent.
            Err(Error::DecodeError(_)) => report.skipped_packets += 1,
            Err(err) => {
                return Err(AudioError::Decode(format!("{path}: {err}")));
            }
        }
    }

    if channels == 0 {
        channels = 1;
    }
    if rate == 0 {
        return Err(AudioError::Decode(format!("{path}: unknown sample rate")));
    }
    Ok((rate, out, channels, report))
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
