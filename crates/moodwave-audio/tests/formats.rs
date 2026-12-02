//! The frozen-engine decode entry (`load_pcm` / `load_pcm_bytes`) must produce
//! interleaved i16 PCM for every supported container/codec (Phase 16).

use moodwave_audio::{load_pcm, load_pcm_bytes};

const FORMATS: [&str; 5] = ["mp3", "flac", "ogg", "m4a", "wav"];

fn fixture(fmt: &str) -> String {
    format!(
        "{}/../../fixtures/formats/tone.{}",
        env!("CARGO_MANIFEST_DIR"),
        fmt
    )
}

#[test]
fn decodes_every_supported_format() {
    for fmt in FORMATS {
        let pcm = load_pcm(&fixture(fmt)).unwrap_or_else(|e| panic!("decode {fmt}: {e}"));
        assert!(pcm.sample_rate > 0, "{fmt}: zero sample rate");
        assert!(
            pcm.channels == 1 || pcm.channels == 2,
            "{fmt}: channels {}",
            pcm.channels
        );
        assert!(!pcm.samples.is_empty(), "{fmt}: empty PCM");
        assert_eq!(
            pcm.samples.len() % pcm.channels as usize,
            0,
            "{fmt}: not interleaved"
        );
    }
}

#[test]
fn bytes_entry_point_matches_file() {
    // The wasm/web path (ADR-016) decodes in-memory bytes: it must produce
    // bit-identical PCM to the file path for every format.
    for fmt in FORMATS {
        let bytes = std::fs::read(fixture(fmt)).unwrap();
        let from_file = load_pcm(&fixture(fmt)).unwrap();
        let from_bytes =
            load_pcm_bytes(&format!("tone.{fmt}"), &bytes).unwrap_or_else(|e| panic!("{fmt}: {e}"));
        assert_eq!(from_file.sample_rate, from_bytes.sample_rate, "{fmt}: rate");
        assert_eq!(from_file.channels, from_bytes.channels, "{fmt}: channels");
        assert_eq!(
            from_file.samples, from_bytes.samples,
            "{fmt}: bytes != file"
        );
    }
}
