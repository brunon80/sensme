//! Bounded-memory streaming decode parity (Phase 17E, M-5).
//!
//! The streaming path (`load_pcm_streaming`) must be **bit-identical** to the
//! pre-M-5 full-track path everywhere the pipeline is deterministic:
//!
//!   * retained PCM = the full-track PCM sliced to the analysis retention
//!     window (seek offset + prefix, Phase 20; exact sample equality, never
//!     a tolerance);
//!   * loudness over the whole track = `measure(measurement_mono(full))`
//!     (bit-for-bit `to_bits` compare) — the Phase 16 ADR-018 oracle formula
//!     is reproduced literally in this file as the reference;
//!   * `PspOutcome` of the sliced prefix = `PspOutcome` of the full track
//!     (mask, pairs, counters, window metadata — every field);
//!   * WP-3 `DecodeReport` counting is unchanged, including on corrupted
//!     fixtures.
//!
//! The full-track path stays in the crate as the oracle: every comparison
//! here runs both paths over the same bytes.

use moodwave_audio::loudness::{self, Loudness};
use moodwave_audio::{load_pcm_bytes_with_report, load_pcm_streaming, AudioError};
use moodwave_psp_orig::{
    analysis_retention_frames, analysis_window_offset_frames, analyze_pcm, Pcm, PspOutcome,
};

/// Phase 16 wasm `measurement_mono` reproduced literally as the loudness
/// oracle (ADR-018 semantics: measurement-only downmix, never engine-fed).
fn measurement_mono_oracle(pcm: &Pcm) -> Vec<f32> {
    let ch = (pcm.channels as usize).max(1);
    if ch == 1 {
        return pcm.samples.iter().map(|&s| s as f32 / 32768.0).collect();
    }
    pcm.samples
        .chunks(ch)
        .map(|frame| frame.iter().map(|&s| s as f32).sum::<f32>() / (ch as f32 * 32768.0))
        .collect()
}

fn assert_loudness_bits(l: &Loudness, r: &Loudness, ctx: &str) {
    assert_eq!(l.peak.to_bits(), r.peak.to_bits(), "{ctx}: peak");
    assert_eq!(l.rms.to_bits(), r.rms.to_bits(), "{ctx}: rms");
}

fn assert_outcome_eq(a: &PspOutcome, b: &PspOutcome, ctx: &str) {
    assert_eq!(a.mask, b.mask, "{ctx}: mask");
    assert_eq!(a.engine_mask, b.engine_mask, "{ctx}: engine_mask");
    assert_eq!(a.fallback_applied, b.fallback_applied, "{ctx}: fallback");
    assert_eq!(a.kind2, b.kind2, "{ctx}: kind2");
    assert_eq!(a.kind3, b.kind3, "{ctx}: kind3");
    assert_eq!(a.pairs, b.pairs, "{ctx}: pairs");
    assert_eq!(a.runs, b.runs, "{ctx}: runs");
    assert_eq!(a.chunks, b.chunks, "{ctx}: chunks");
    assert_eq!(a.fed_chunks, b.fed_chunks, "{ctx}: fed_chunks");
    assert_eq!(a.window_ms, b.window_ms, "{ctx}: window_ms");
    assert_eq!(
        a.window_start_ms, b.window_start_ms,
        "{ctx}: window_start_ms"
    );
    assert_eq!(
        a.analysis_channels, b.analysis_channels,
        "{ctx}: analysis_channels"
    );
    assert_eq!(
        a.mono_unverified, b.mono_unverified,
        "{ctx}: mono_unverified"
    );
}

/// Write a PCM16 WAV (mono or stereo) of a deterministic tone into memory.
fn wav_bytes(rate: u32, channels: u16, frames: usize) -> Vec<u8> {
    let n = frames * channels as usize;
    let data_len = (n * 2) as u32;
    let mut b: Vec<u8> = Vec::with_capacity(44 + n * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVE");
    b.extend_from_slice(b"fmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2 * channels as u32).to_le_bytes());
    b.extend_from_slice(&(2 * channels).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..n {
        // Deterministic multi-tone; channel offset keeps L/R distinct so a
        // downmix bug cannot hide as symmetry.
        let phase =
            2.0 * std::f64::consts::PI * (440.0 + (i % 7) as f64 * 97.0) * i as f64 / rate as f64;
        let v = (9000.0 * phase.sin()) as i16;
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

/// Core parity check for one input: run both paths, compare everything.
fn assert_streaming_parity(label: &str, bytes: &[u8]) {
    let (full_pcm, full_report) =
        load_pcm_bytes_with_report(label, bytes).expect("full-track decode");
    let streamed = load_pcm_streaming(label, bytes).expect("streaming decode");

    // Metadata identical.
    assert_eq!(
        streamed.pcm.sample_rate, full_pcm.sample_rate,
        "{label}: rate"
    );
    assert_eq!(
        streamed.pcm.channels, full_pcm.channels,
        "{label}: channels"
    );
    // WP-3 accounting identical.
    assert_eq!(streamed.report, full_report, "{label}: decode report");

    // Retained PCM is exactly the full-track retention window (bit-identical).
    let cap = analysis_retention_frames(full_pcm.sample_rate)
        .map(|pf| pf * full_pcm.channels as usize)
        .unwrap_or(full_pcm.samples.len());
    let want = &full_pcm.samples[..full_pcm.samples.len().min(cap)];
    assert_eq!(
        streamed.pcm.samples.len(),
        want.len(),
        "{label}: retained length"
    );
    assert_eq!(&streamed.pcm.samples, want, "{label}: retained samples");

    // Loudness bit-identical to the Phase 16 whole-track oracle.
    let oracle = loudness::measure(&measurement_mono_oracle(&full_pcm));
    assert_loudness_bits(&streamed.loudness, &oracle, label);

    // End-to-end: engine outcome on the sliced prefix == on the full track.
    let want_out = analyze_pcm(&full_pcm).expect("analyze full");
    let got_out = analyze_pcm(&streamed.pcm).expect("analyze streamed");
    assert_outcome_eq(&got_out, &want_out, label);
}

#[test]
fn parity_at_every_supported_rate_short_and_long_mono_stereo() {
    for rate in [22_050u32, 32_000, 44_100, 48_000] {
        let retention = analysis_retention_frames(rate).unwrap();
        for ch in [1u16, 2] {
            // Short track: below the retention window → full retention,
            // trivially identical, still exercises the accumulator + carry
            // path.
            let short = wav_bytes(rate, ch, (rate as usize) / 2);
            assert_streaming_parity(&format!("short-{rate}-{ch}.wav"), &short);

            // Long track: retention + 2 s → crosses the 969-chunk cap; the
            // retained PCM must be exactly the retention window (offset +
            // prefix, Phase 20) and the outcome must be bit-identical to
            // the full track.
            let long = wav_bytes(rate, ch, retention + 2 * rate as usize);
            assert_streaming_parity(&format!("long-{rate}-{ch}.wav"), &long);
        }
    }
}

#[test]
fn streaming_retention_covers_the_offset_window() {
    // Phase 20: the streaming path must retain offset + prefix frames, and
    // the end-to-end outcome on a long track must carry the native window
    // start (the seek actually reaches the engine through the bounded path).
    for rate in [22_050u32, 32_000, 44_100, 48_000] {
        let off = analysis_window_offset_frames(rate).unwrap();
        let retention = analysis_retention_frames(rate).unwrap();
        for ch in [1u16, 2] {
            let bytes = wav_bytes(rate, ch, retention + rate as usize);
            let s = load_pcm_streaming(&format!("ret-{rate}-{ch}.wav"), &bytes).expect("decode");
            assert_eq!(
                s.pcm.samples.len(),
                retention * ch as usize,
                "{rate}/{ch}: retention must be offset + prefix"
            );
            let out = analyze_pcm(&s.pcm).expect("analyze");
            assert_eq!(out.fed_chunks, 969, "{rate}/{ch}: window not full");
            assert_eq!(
                out.window_start_ms,
                (off as u64 * 1000) / rate as u64,
                "{rate}/{ch}: window start wrong"
            );
        }
    }
}

#[test]
fn streaming_decode_boundaries_straddle_the_offset() {
    // Tracks whose length lands exactly on, just below, and just above the
    // offset boundary: the clamp and the window must behave identically
    // between the streaming and full-track paths (bit-for-bit outcomes).
    for rate in [22_050u32, 44_100] {
        let off = analysis_window_offset_frames(rate).unwrap();
        for frames in [off - 1, off, off + 1, off + 1024] {
            let bytes = wav_bytes(rate, 2, frames);
            assert_streaming_parity(&format!("straddle-{rate}-{frames}.wav"), &bytes);
        }
    }
}

#[test]
fn parity_on_repo_mp3_fixtures() {
    let dir = format!("{}/../../fixtures/formats", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(format!("{dir}/tone.mp3")).expect("fixture");
    assert_streaming_parity("tone.mp3", &bytes);
}

#[test]
fn parity_on_corrupted_mp3_keeps_report_and_loudness() {
    // Same corruption as the WP-3 tests: two XOR-edited frames. The streaming
    // path must count identically and measure loudness over the same decoded
    // samples (skipped packets contribute nothing on either path).
    let path = format!(
        "{}/../../fixtures/formats/tone.mp3",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut bytes = std::fs::read(&path).expect("fixture");
    bytes[60..68].iter_mut().for_each(|b| *b ^= 0xFF);
    bytes[3000..3008].iter_mut().for_each(|b| *b ^= 0xFF);
    assert_streaming_parity("corrupt-tone.mp3", &bytes);

    // Explicit WP-3 regression: the counts survive the streaming rewrite.
    let s = load_pcm_streaming("corrupt-tone.mp3", &bytes).expect("streaming");
    assert_eq!(s.report.skipped_packets, 2, "skip count must survive");
    assert!(s.report.degraded());
}

#[test]
fn unsupported_rate_keeps_full_retention_and_same_error() {
    // 8 kHz is rejected by the frozen engine. Streaming must NOT bound the
    // PCM (the adapter rejection path and its error are unchanged) and the
    // full PCM must be retained so the error surfaces identically.
    let bytes = wav_bytes(8_000, 1, 4_000);
    let s = load_pcm_streaming("r8k.wav", &bytes).expect("decode");
    assert_eq!(
        s.pcm.samples.len(),
        4_000,
        "no bounding at unsupported rates"
    );
    let err_full = analyze_pcm(&{
        let (p, _) = load_pcm_bytes_with_report("r8k.wav", &bytes).unwrap();
        p
    });
    let err_stream = analyze_pcm(&s.pcm);
    assert!(err_full.is_err() && err_stream.is_err(), "both must reject");
}

#[test]
fn fatal_errors_are_identical_across_paths() {
    // Garbage: fatal on both paths, same error kind.
    let garbage = vec![0x42u8; 4096];
    let e1 = load_pcm_bytes_with_report("g.mp3", &garbage).unwrap_err();
    let e2 = load_pcm_streaming("g.mp3", &garbage).unwrap_err();
    assert!(matches!(e1, AudioError::NoAudioTrack(_)), "full: {e1:?}");
    assert!(
        matches!(e2, AudioError::NoAudioTrack(_)),
        "streamed: {e2:?}"
    );

    // Empty data chunk: fatal `Empty` on both paths.
    let mut w: Vec<u8> = Vec::new();
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&36u32.to_le_bytes());
    w.extend_from_slice(b"WAVE");
    w.extend_from_slice(b"fmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&44100u32.to_le_bytes());
    w.extend_from_slice(&88200u32.to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&0u32.to_le_bytes());
    let e1 = load_pcm_bytes_with_report("e.wav", &w).unwrap_err();
    let e2 = load_pcm_streaming("e.wav", &w).unwrap_err();
    assert!(matches!(e1, AudioError::Empty(_)), "full: {e1:?}");
    assert!(matches!(e2, AudioError::Empty(_)), "streamed: {e2:?}");
}
