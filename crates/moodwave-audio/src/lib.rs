//! Audio decoding for Moodwave (Phase 16).
//!
//! Pipeline design: see docs/ARCHITECTURE.md §3. Decode (symphonia) → original-
//! rate interleaved i16 PCM handed to the frozen PSP engine, which performs its
//! own PSP-faithful downmix + resample internally (ADR-015, D-3). Per-track
//! loudness (ADR-018) is measured on a measurement-only mono downmix. This
//! crate is free of C dependencies and platform-native DSP (AGENTS.md §2).

pub mod audio;
pub mod loudness;

pub use audio::{
    load_pcm, load_pcm_bytes, load_pcm_bytes_with_report, load_pcm_streaming, load_pcm_with_report,
    AudioError, DecodeReport, StreamedDecode, PCM_CONVERSION_VERSION,
};
pub use moodwave_psp_orig::Pcm;
