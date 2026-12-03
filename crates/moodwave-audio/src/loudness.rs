//! Per-track loudness measurement + Dynamic Normalizer gain (ADR-018).
//!
//! Reverse-engineering the original PSP feature (see the RE report referenced
//! in ADR-018) recovered the *contract* — a per-track loudness scalar feeding
//! a playback gain, ON/OFF setting defaulting to ON, gain changes ramped over
//! the mixer's 71 ms interval — but the audible algorithm itself lives inside
//! Sony's closed firmware codec libraries and is not recoverable. The
//! measurement and gain mapping below are therefore a clean-room design,
//! versioned like everything else.

use serde::{Deserialize, Serialize};

/// Version of the loudness measurement + gain mapping. Bump on any semantic
/// change (ADR-012 discipline). v2: measured on the original-rate interleaved
/// PCM via a measurement-only downmix (Phase 16), not the legacy 44.1 kHz
/// resampled mono.
pub const LOUDNESS_VERSION: u32 = 2;

/// Target RMS the normalizer steers every track toward (normalized amplitude,
/// −1..=1). ≈ −20 dBFS: a comfortable pop/rock-era average loudness without
/// a loudness-war squeeze.
pub const TARGET_RMS: f32 = 0.10;

/// Post-gain peak ceiling (normalized amplitude). Keeps the output inside the
/// headroom browsers handle cleanly; never a hard limiter, just a cap on the
/// static gain.
pub const PEAK_CEILING: f32 = 0.99;

/// Static-gain bounds: at most ≈ −14 dB cut / ≈ +9.5 dB boost, so quiet
/// passages never pump and near-silent tracks never get slammed up.
pub const MIN_GAIN: f32 = 0.2;
pub const MAX_GAIN: f32 = 3.0;

/// Tracks quieter than this RMS are treated as silence: gain stays 1.0 so we
/// never amplify a blank or near-blank recording.
pub const SILENCE_FLOOR_RMS: f32 = 1e-4;

/// Per-track loudness measured on decoded mono `f32` samples (−1..=1).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Loudness {
    /// True peak absolute amplitude, 0.0–1.0 normalized.
    pub peak: f32,
    /// Root-mean-square amplitude over all measured samples, 0.0–1.0
    /// normalized.
    pub rms: f32,
}

/// Incremental peak + sum-of-squares accumulator (Phase 17E, M-5).
///
/// Reproduces [`measure`] operation-for-operation: same `f32` peak compare,
/// same `f64` accumulation of `f64::from(s) * f64::from(s)` in sample order,
/// same finalization. Feeding samples in the global sample order through
/// `push` (any chunking) yields a **bit-identical** [`Loudness`] to
/// `measure` over the concatenated sequence — no parallel reduction, no
/// reordering, no approximation. `measure` itself is implemented on top of
/// this type so the two paths cannot drift.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LoudnessAccumulator {
    peak: f32,
    sum_sq: f64,
    len: u64,
}

impl LoudnessAccumulator {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold one mono sample, exactly as the `measure` loop body does.
    pub fn push(&mut self, s: f32) {
        let a = s.abs();
        if a > self.peak {
            self.peak = a;
        }
        self.sum_sq += f64::from(s) * f64::from(s);
        self.len += 1;
    }

    /// Finalize: identical to the tail of [`measure`].
    #[must_use]
    pub fn finish(&self) -> Loudness {
        let rms = if self.len == 0 {
            0.0
        } else {
            (self.sum_sq / self.len as f64).sqrt() as f32
        };
        Loudness {
            peak: self.peak,
            rms,
        }
    }
}

/// Measurement-only mono downmix of one interleaved i16 frame (ADR-018).
///
/// Exactly the Phase 16 `measurement_mono` formula, per frame: the sum of
/// `s as f32` over the frame divided by `channels · 32768`. For mono this is
/// bit-identical to the legacy `s as f32 / 32768.0` path (the divisor
/// `1 · 32768.0` is exact). Never fed to the engine — the engine performs
/// its own native downmix.
#[must_use]
pub fn mono_frame(frame: &[i16], channels: usize) -> f32 {
    frame.iter().map(|&s| s as f32).sum::<f32>() / (channels as f32 * 32768.0)
}

/// Measure peak + RMS over mono normalized samples. Deterministic `f32`
/// accumulation in sample order (AGENTS §2: identical across platforms).
///
/// Empty input yields `peak = rms = 0.0`.
#[must_use]
pub fn measure(samples: &[f32]) -> Loudness {
    let mut acc = LoudnessAccumulator::new();
    for &s in samples {
        acc.push(s);
    }
    acc.finish()
}

/// Static playback gain for the Dynamic Normalizer (ADR-018, clean-room).
///
/// Strategy: scale RMS to [`TARGET_RMS`], clamp to [`MIN_GAIN`]/[`MAX_GAIN`],
/// then cap so the post-gain peak stays under [`PEAK_CEILING`] (no clipping).
/// Near-silent tracks (RMS < [`SILENCE_FLOOR_RMS`]) keep unity gain.
///
/// Deterministic pure function of the stored [`Loudness`] — re-classification
/// never needs the audio (AGENTS §2).
#[must_use]
pub fn normalizer_gain(l: &Loudness) -> f32 {
    if l.rms < SILENCE_FLOOR_RMS {
        return 1.0;
    }
    let mut g = TARGET_RMS / l.rms;
    g = g.clamp(MIN_GAIN, MAX_GAIN);
    if l.peak > 0.0 {
        let ceiling = PEAK_CEILING / l.peak;
        if g > ceiling {
            g = ceiling;
        }
    }
    if g < 0.0 {
        g = 0.0;
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, amp: f32, n: usize, rate: f32) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / rate).sin())
            .collect()
    }

    #[test]
    fn measure_sine_peak_and_rms() {
        let s = sine(440.0, 0.5, 44_100, 44_100.0);
        let l = measure(&s);
        assert!((l.peak - 0.5).abs() < 1e-3, "peak {}", l.peak);
        let expect = 0.5 / std::f32::consts::SQRT_2;
        assert!((l.rms - expect).abs() < 1e-3, "rms {}", l.rms);
    }

    #[test]
    fn measure_empty_is_zero() {
        let l = measure(&[]);
        assert_eq!(l.peak, 0.0);
        assert_eq!(l.rms, 0.0);
    }

    // --- incremental accumulator parity (Phase 17E, M-6 memory work) -----
    //
    // Every comparison is bit-for-bit (`to_bits`), never a tolerance: the
    // accumulator must reproduce `measure` exactly for ANY chunking of the
    // same sample order.

    fn assert_bit_identical(l: &Loudness, r: &Loudness, ctx: &str) {
        assert_eq!(l.peak.to_bits(), r.peak.to_bits(), "{ctx}: peak");
        assert_eq!(l.rms.to_bits(), r.rms.to_bits(), "{ctx}: rms");
    }

    #[test]
    fn accumulator_matches_measure_for_every_chunking() {
        let s = sine(440.0, 0.5, 44_100, 44_100.0);
        let want = measure(&s);
        for chunk in [1usize, 2, 7, 1157, 4096, 11111, 44_100, 44_101] {
            let mut acc = LoudnessAccumulator::new();
            for c in s.chunks(chunk) {
                for &v in c {
                    acc.push(v);
                }
            }
            assert_bit_identical(&acc.finish(), &want, &format!("chunk {chunk}"));
        }
    }

    #[test]
    fn accumulator_empty_and_single_sample_parity() {
        assert_bit_identical(&LoudnessAccumulator::new().finish(), &measure(&[]), "empty");
        let one = [0.37f32];
        let mut acc = LoudnessAccumulator::new();
        acc.push(one[0]);
        assert_bit_identical(&acc.finish(), &measure(&one), "single");
    }

    #[test]
    fn accumulator_matches_measure_on_long_signal() {
        // 10 minutes of samples: the f64 accumulator's exactness is what the
        // streaming decode path relies on; compare against the whole-slice
        // oracle bit-for-bit.
        let n = 10 * 60 * 22_050;
        let mut acc = LoudnessAccumulator::new();
        let mut oracle: Vec<f32> = Vec::with_capacity(n);
        for i in 0..n {
            let v = (2.0 * std::f32::consts::PI * 997.0 * i as f32 / 22_050.0).sin()
                * 0.31
                * ((i % 97) as f32 / 97.0 - 0.5);
            oracle.push(v);
            acc.push(v);
        }
        assert_bit_identical(&acc.finish(), &measure(&oracle), "10-min stream");
    }

    #[test]
    fn mono_frame_matches_phase16_measurement_mono() {
        // Phase 16 wasm formula, reproduced literally here as the oracle:
        // mono: s as f32 / 32768.0; stereo: (l + r) / (2 * 32768.0).
        for s in [0i16, 1, -1, 32767, -32768, 12345] {
            let want = s as f32 / 32768.0;
            assert_eq!(mono_frame(&[s], 1).to_bits(), want.to_bits(), "mono {s}");
        }
        for (l, r) in [(1000i16, -1000), (32767, 32767), (-32768, 1), (0, 0)] {
            let want = (l as f32 + r as f32) / (2.0 * 32768.0);
            assert_eq!(
                mono_frame(&[l, r], 2).to_bits(),
                want.to_bits(),
                "st {l},{r}"
            );
        }
    }

    #[test]
    fn silence_keeps_unity_gain() {
        assert_eq!(
            normalizer_gain(&Loudness {
                peak: 0.0,
                rms: 0.0
            }),
            1.0
        );
        assert_eq!(
            normalizer_gain(&Loudness {
                peak: 1e-5,
                rms: 1e-6
            }),
            1.0
        );
    }

    #[test]
    fn loud_track_is_cut() {
        // rms ≈ 0.354 → raw gain ≈ 0.283 (within bounds, peak ceiling 1.98).
        let g = normalizer_gain(&Loudness {
            peak: 0.5,
            rms: 0.354,
        });
        assert!((g - 0.1 / 0.354).abs() < 1e-4, "gain {g}");
    }

    #[test]
    fn quiet_track_is_boosted_up_to_max() {
        let g = normalizer_gain(&Loudness {
            peak: 0.01,
            rms: 0.007,
        });
        assert!((g - MAX_GAIN).abs() < 1e-6, "gain {g}");
    }

    #[test]
    fn peak_ceiling_prevents_clipping_boost() {
        // Sparse full-scale clicks: low rms wants a big boost, but the peak
        // ceiling must cap the gain just under PEAK_CEILING/peak.
        let g = normalizer_gain(&Loudness {
            peak: 1.0,
            rms: 0.02,
        });
        assert!((g - PEAK_CEILING).abs() < 1e-6, "gain {g}");
    }

    #[test]
    fn extreme_loud_is_cut_up_to_min() {
        let g = normalizer_gain(&Loudness {
            peak: 1.0,
            rms: 0.9,
        });
        assert!((g - MIN_GAIN).abs() < 1e-6, "gain {g}");
    }

    #[test]
    fn gain_is_deterministic_across_calls() {
        let s = sine(997.0, 0.31, 22_050, 22_050.0);
        let a = normalizer_gain(&measure(&s));
        let b = normalizer_gain(&measure(&s));
        assert_eq!(a.to_bits(), b.to_bits());
    }
}
