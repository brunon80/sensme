//! Startup jingle synthesis (UI_SPEC §10).
//!
//! The product-owner's PSP capture has audio throughout the animated opening.
//! This module makes an ORIGINAL, sustained startup soundscape with a soft
//! D-add9 pad and a few slow bell tones. It does not copy the recording or
//! claim that the original engine synthesizes its audio (AGENTS.md §7).
//!
//! Fully deterministic: pure arithmetic, no RNG, no clock — the same
//! buffer on every run and every platform (the `jingle_is_deterministic`
//! test guards it). Generated at startup, never stored.

use crate::tokens::splash::JINGLE_MS;

/// Playback rate of the synthesized buffer (Hz).
pub const SAMPLE_RATE: u32 = 44_100;

/// One soft voice with decaying harmonics, raised-cosine attack and
/// exponential decay. `t0` is the note onset in seconds.
fn voice(out: &mut [f32], t0: f32, freq: f32, amp: f32, tau: f32, attack: f32) {
    let start = (t0 * SAMPLE_RATE as f32) as usize;
    let atk_samples = (attack * SAMPLE_RATE as f32) as usize;
    let decay_per_sample = (-1.0 / (tau * SAMPLE_RATE as f32)).exp();
    let mut env = 1.0f32;
    let mut phase = 0.0f32;
    let two_pi = 2.0 * std::f32::consts::PI;
    for (i, s) in out.iter_mut().enumerate().skip(start) {
        let n = i - start;
        // Raised-cosine attack over `attack` seconds.
        let a = if atk_samples > 0 && n < atk_samples {
            0.5 - 0.5 * (std::f32::consts::PI * n as f32 / atk_samples as f32).cos()
        } else {
            1.0
        };
        env *= decay_per_sample;
        phase += two_pi * freq / SAMPLE_RATE as f32;
        let v = (phase.sin() + 0.22 * (2.0 * phase).sin() + 0.06 * (3.0 * phase).sin()) / 1.28;
        *s += amp * a * env * v;
    }
}

/// Synthesize an original startup soundscape (mono f32, ±1.0, 44.1 kHz).
///
/// A slow D-add9 bed supports a small number of gentle, staggered bell
/// tones. The long tail carries the opening instead of ending as a short
/// attention-grabbing notification chime.
pub fn synth() -> Vec<f32> {
    let n = (JINGLE_MS as usize) * SAMPLE_RATE as usize / 1000;
    let mut out = vec![0.0f32; n];

    // Slow, sustained D-add9 pad.
    voice(&mut out, 0.00, 146.83, 0.30, 4.8, 0.85); // D3
    voice(&mut out, 0.08, 220.00, 0.19, 4.2, 1.00); // A3
    voice(&mut out, 0.18, 293.66, 0.12, 3.8, 1.10); // D4
    voice(&mut out, 0.28, 369.99, 0.10, 3.6, 1.15); // F#4
    voice(&mut out, 0.42, 440.00, 0.08, 3.2, 1.20); // A4

    // A few restrained high notes give the opening a recognizable lift.
    voice(&mut out, 0.35, 587.33, 0.16, 2.8, 0.10); // D5
    voice(&mut out, 1.10, 739.99, 0.12, 2.7, 0.14); // F#5
    voice(&mut out, 2.05, 659.25, 0.10, 2.3, 0.18); // E5
    voice(&mut out, 3.15, 440.00, 0.08, 2.0, 0.20); // A4

    // Keep the decorative opening below normal music playback level.
    let peak = out.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
    let gain = 0.42 / peak.max(1e-6);
    let fade_start = n - SAMPLE_RATE as usize / 4;
    for (i, s) in out.iter_mut().enumerate() {
        *s *= gain;
        if i >= fade_start {
            let f = (n - i) as f32 / (n - fade_start) as f32;
            *s *= f;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jingle_is_deterministic() {
        let a = synth();
        let b = synth();
        assert_eq!(a, b, "synth must be byte-identical across runs");
    }

    #[test]
    fn jingle_length_matches_token() {
        let s = synth();
        let expected = JINGLE_MS as usize * SAMPLE_RATE as usize / 1000;
        assert_eq!(s.len(), expected);
    }

    #[test]
    fn jingle_stays_in_bounds_and_is_not_silent() {
        let s = synth();
        assert!(s.iter().all(|v| v.abs() <= 1.0));
        assert!(
            s.iter().any(|v| v.abs() > 0.4),
            "jingle must have a clearly audible peak"
        );
        // The slow attack and release avoid a click at either boundary.
        assert!(s[0].abs() < 0.05);
        assert!(s[s.len() - 1].abs() < 0.05);
        assert!(s[2 * SAMPLE_RATE as usize..].iter().any(|v| v.abs() > 0.01));
        let peak = s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((0.40..=0.421).contains(&peak));
    }
}
