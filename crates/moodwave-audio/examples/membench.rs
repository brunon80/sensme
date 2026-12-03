//! Peak-memory measurement for the audio pipeline (Phase 17E, M-5).
//!
//! One pipeline run per process so `VmHWM` (high-water mark RSS, reported at
//! exit) attributes cleanly to a single mode. Modes:
//!
//!   * `full`    — pre-M-5 path: whole-track decode, whole-track measurement
//!     mono copy, `loudness::measure`, `analyze_pcm` on the full PCM (the
//!     wasm `psp_analyze_and_classify` shape).
//!   * `stream`  — M-5 path: `load_pcm_streaming` (bounded retention +
//!     incremental loudness), `analyze_pcm` on the retained prefix.
//!
//! The input WAV bytes are built in memory identically for both modes (the
//! web worker likewise always holds the file bytes), so the delta isolates
//! the PCM/analysis working set, not the input.
//!
//! Usage: membench <full|stream> <minutes> <rate> <channels>

use moodwave_audio::{load_pcm_bytes_with_report, load_pcm_streaming};
use moodwave_psp_orig::{analyze_pcm, Pcm};

fn wav_bytes(rate: u32, channels: u16, frames: usize) -> Vec<u8> {
    let n = frames * channels as usize;
    let data_len = (n * 2) as u32;
    let mut b: Vec<u8> = Vec::with_capacity(44 + n * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVE");
    b.extend_from_slice(b"fmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2 * channels as u32).to_le_bytes());
    b.extend_from_slice(&(2 * channels).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    // Constant-amplitude fill: generation is cheap; content is irrelevant to
    // allocation sizes (symphonia WAV decode is size-driven).
    let chunk = vec![0x40u8; 1 << 16];
    for _ in 0..(n * 2) / chunk.len() {
        b.extend_from_slice(&chunk);
    }
    b.extend_from_slice(&chunk[..(n * 2) % chunk.len()]);
    b
}

/// Phase 16 wasm `measurement_mono` (the pre-M-5 loudness input copy).
fn measurement_mono(pcm: &Pcm) -> Vec<f32> {
    let ch = (pcm.channels as usize).max(1);
    if ch == 1 {
        return pcm.samples.iter().map(|&s| s as f32 / 32768.0).collect();
    }
    pcm.samples
        .chunks(ch)
        .map(|f| f.iter().map(|&s| s as f32).sum::<f32>() / (ch as f32 * 32768.0))
        .collect()
}

fn vm_hwm_kib() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").expect("/proc/self/status");
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest
                .trim()
                .trim_end_matches(" kB")
                .trim()
                .parse()
                .expect("VmHWM");
        }
    }
    panic!("VmHWM not found");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args[1].as_str();
    let minutes: u32 = args[2].parse().expect("minutes");
    let rate: u32 = args[3].parse().expect("rate");
    let channels: u16 = args[4].parse().expect("channels");

    let frames = minutes as usize * 60 * rate as usize;
    let bytes = wav_bytes(rate, channels, frames);
    let input_kib = bytes.len() as u64 / 1024;

    let (retained_frames, decoded_packets) = match mode {
        "full" => {
            let (pcm, report) = load_pcm_bytes_with_report("bench.wav", &bytes).expect("full");
            let mono = measurement_mono(&pcm);
            let loud = moodwave_audio::loudness::measure(&mono);
            let out = analyze_pcm(&pcm).expect("analyze full");
            // Touch results so nothing is optimized away.
            assert!(loud.rms >= 0.0 && out.fed_chunks > 0);
            (
                pcm.samples.len() / pcm.channels as usize,
                report.decoded_packets,
            )
        }
        "stream" => {
            let s = load_pcm_streaming("bench.wav", &bytes).expect("stream");
            let out = analyze_pcm(&s.pcm).expect("analyze streamed");
            assert!(s.loudness.rms >= 0.0 && out.fed_chunks > 0);
            (
                s.pcm.samples.len() / s.pcm.channels as usize,
                s.report.decoded_packets,
            )
        }
        m => panic!("unknown mode {m}"),
    };

    println!(
        "mode={mode} minutes={minutes} rate={rate} ch={channels} input_kib={input_kib} \
         retained_frames={retained_frames} decoded_packets={decoded_packets} vm_hwm_kib={}",
        vm_hwm_kib()
    );
}
