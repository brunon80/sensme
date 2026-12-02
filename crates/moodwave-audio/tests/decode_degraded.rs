//! Decode degradation semantics (Phase 17D, M-6): recoverable corrupt
//! packets are counted and reported; fatal failures never masquerade as
//! successful decodes; clean and truncated inputs stay non-degraded.
//!
//! Corruption fixtures are deterministic byte edits of the repo's own
//! `fixtures/formats/tone.mp3` (sha256-pinned by the repo, no network). The
//! exact skip counts were verified against symphonia 0.6.1 (pinned in
//! Cargo.lock): the MP3 decoder rejects the corrupted frame with a
//! per-packet `DecodeError`, which the decode loop counts exactly once.

use moodwave_audio::{
    load_pcm, load_pcm_bytes, load_pcm_bytes_with_report, load_pcm_with_report, AudioError,
};

fn fixture(name: &str) -> String {
    format!(
        "{}/../../fixtures/formats/{name}",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn tone() -> Vec<u8> {
    std::fs::read(fixture("tone.mp3")).expect("read tone.mp3 fixture")
}

/// 1. Clean audio: normal status, zero skipped packets.
#[test]
fn clean_mp3_reports_zero_skips() {
    let (pcm, report) = load_pcm_bytes_with_report("tone.mp3", &tone()).expect("decode clean");
    assert_eq!(
        report.skipped_packets, 0,
        "clean file must not report skips"
    );
    assert!(!report.degraded());
    assert!(report.decoded_packets > 0);
    assert!(!pcm.samples.is_empty());
}

/// 2. One recoverable corrupt packet increments the count exactly once.
///    (XOR of 8 bytes inside the second MP3 frame's bitstream region.)
#[test]
fn single_corrupt_frame_skipped_exactly_once() {
    let mut bytes = tone();
    bytes[3000..3008].iter_mut().for_each(|b| *b ^= 0xFF);
    let (_pcm, report) = load_pcm_bytes_with_report("tone.mp3", &bytes).expect("decode corrupt");
    assert_eq!(
        report.skipped_packets, 1,
        "one corrupt frame → exactly one skip"
    );
    assert!(report.degraded(), "skipped > 0 must be degraded");
}

/// 3. Multiple corrupt packets produce the expected deterministic count.
#[test]
fn multiple_corrupt_frames_count_deterministically() {
    let mut bytes = tone();
    bytes[60..68].iter_mut().for_each(|b| *b ^= 0xFF);
    bytes[3000..3008].iter_mut().for_each(|b| *b ^= 0xFF);
    let (_pcm, report) = load_pcm_bytes_with_report("tone.mp3", &bytes).expect("decode corrupt");
    assert_eq!(
        report.skipped_packets, 2,
        "two corrupt frames → exactly two skips"
    );
    assert!(report.degraded());
}

/// 4. Recoverable corruption does not stop decoding: valid packets after
///    the corrupt frame still decode, and the count is stable across runs.
#[test]
fn decoding_continues_after_corruption_and_is_deterministic() {
    let mut bytes = tone();
    bytes[3000..3008].iter_mut().for_each(|b| *b ^= 0xFF);
    let (pcm1, r1) = load_pcm_bytes_with_report("tone.mp3", &bytes).expect("decode run 1");
    let (pcm2, r2) = load_pcm_bytes_with_report("tone.mp3", &bytes).expect("decode run 2");
    assert_eq!(r1, r2, "counts must be deterministic for the same input");
    let (clean_pcm, clean) = load_pcm_bytes_with_report("tone.mp3", &tone()).expect("clean");
    assert_eq!(
        r1.skipped_packets, 1,
        "fixture must still produce exactly one skip"
    );
    // Decoding continued past the corrupt frame: nearly the whole track is
    // still there, and the PCM is non-trivial.
    assert!(r1.decoded_packets >= clean.decoded_packets - 2);
    assert!(pcm1.samples.len() > clean_pcm.samples.len() / 2);
    assert_eq!(pcm1.samples, pcm2.samples, "PCM must be deterministic too");
}

/// 5. Fatal decode failure: undecodable bytes produce an error, never a
///    PCM (and therefore never a classification downstream).
#[test]
fn garbage_bytes_are_fatal_not_degraded() {
    let garbage = vec![0x42u8; 4096];
    let err = load_pcm_bytes_with_report("tone.mp3", &garbage)
        .expect_err("garbage must be a fatal error");
    assert!(matches!(err, AudioError::NoAudioTrack(_)), "got {err:?}");
}

/// 6. A track with no usable PCM cannot decode successfully: an empty-data
///    WAV probes fine but yields zero samples → `Empty` fatal error.
#[test]
fn empty_data_chunk_is_fatal() {
    // Minimal PCM16 mono WAV with a zero-length data chunk.
    let mut bytes: Vec<u8> = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&36u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&44100u32.to_le_bytes());
    bytes.extend_from_slice(&88200u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let err = load_pcm_bytes_with_report("empty.wav", &bytes)
        .expect_err("zero-sample track must be fatal");
    assert!(matches!(err, AudioError::Empty(_)), "got {err:?}");
}

/// 7. Truncation is clean stream termination, not corruption: no skips are
///    counted (the demuxer ends normally).
#[test]
fn truncated_tail_is_not_degraded() {
    let all = tone();
    let (pcm, report) =
        load_pcm_bytes_with_report("tone.mp3", &all[..all.len() / 2]).expect("decode truncated");
    assert_eq!(
        report.skipped_packets, 0,
        "truncation must not count as corruption"
    );
    assert!(!report.degraded());
    let (full, clean) = load_pcm_bytes_with_report("tone.mp3", &all).expect("decode full");
    assert!(report.decoded_packets < clean.decoded_packets);
    assert!(pcm.samples.len() < full.samples.len());
}

/// 8. The report-free wrappers keep the exact same PCM (clean-track behavior
///    unchanged for CLI/FFI callers).
#[test]
fn wrappers_return_identical_pcm() {
    let path = fixture("tone.mp3");
    let via_report = load_pcm_with_report(&path).expect("decode with report");
    let plain = load_pcm(&path).expect("decode plain");
    assert_eq!(via_report.0.samples, plain.samples);
    assert_eq!(via_report.0.sample_rate, plain.sample_rate);
    assert_eq!(via_report.0.channels, plain.channels);
    assert_eq!(via_report.1.skipped_packets, 0);

    let bytes = tone();
    let a = load_pcm_bytes_with_report("tone.mp3", &bytes).expect("bytes with report");
    let b = load_pcm_bytes("tone.mp3", &bytes).expect("bytes plain");
    assert_eq!(a.0.samples, b.samples);
}
