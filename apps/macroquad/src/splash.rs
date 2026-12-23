//! Startup-splash state machine (UI_SPEC §10).
//!
//! Pure functions over the splash clock so the timing behaviour (fade in,
//! hold, skip, fade out, resolve) is testable without a window. The
//! visuals live in `shaders.rs` (backdrop) + `render.rs` (logo); the
//! jingle in `jingle.rs`.
//!
//! Behaviour (product-owner approved): the splash covers the engine
//! load — black, fade-in (1.5 s), hold (7 s) — and resolves to the
//! landing screen (now-playing / empty, via `App::boot_land`) once the
//! engine is ready AND the hold elapsed, or earlier on any user input
//! after [`MIN_SKIP_MS`]. The backdrop keeps animating (hue wheel, wave
//! ribbons) for the whole life, like the R-8 attract screen.

use crate::tokens::splash;

/// Earliest elapsed time (ms) at which a user input may skip the splash
/// (so a stray keypress at launch doesn't eat the opening).
pub const MIN_SKIP_MS: f64 = 600.0;

fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

/// Global splash alpha (0..1) at `elapsed_ms` since splash start.
///
/// Ramps 0→1 (smoothstep) over [`splash::FADE_IN_MS`], holds at 1, and
/// once `fadeout_t` (elapsed ms at resolve time) is set, ramps to 0 over
/// [`splash::FADE_OUT_MS`].
pub fn fade_alpha(elapsed_ms: f64, fadeout_t: Option<f64>) -> f32 {
    let a_in = smooth((elapsed_ms / splash::FADE_IN_MS).clamp(0.0, 1.0));
    match fadeout_t {
        None => a_in as f32,
        Some(t0) => {
            let a_out = 1.0 - smooth(((elapsed_ms - t0) / splash::FADE_OUT_MS).clamp(0.0, 1.0));
            (a_in * a_out) as f32
        }
    }
}

/// Hue-wheel phase (0..1) of the backdrop gradient at `now_s`.
/// Starts on the R-8 green (`HUE_PHASE0`) so the cycle reads as the
/// reference's green→teal→blue leg from the first visible frame.
pub fn hue_phase(now_s: f32) -> f32 {
    (splash::HUE_PHASE0 + now_s / splash::HUE_CYCLE_S).fract()
}

/// Crest-flare x position. R-8 holds the crest near x ≈ 0.70 and drifts
/// it slowly left (0.70→0.66 over 7 s), so start there and drift.
pub fn crest_x(now_s: f32) -> f32 {
    0.70 - now_s * splash::CREST_SPEED
}

/// Should the splash start fading out now? `ready` = engine loaded;
/// `skipped` = a user input arrived (after [`MIN_SKIP_MS`]).
pub fn should_resolve(elapsed_ms: f64, ready: bool, skipped: bool) -> bool {
    if !ready {
        return false;
    }
    let hold_done = elapsed_ms >= splash::FADE_IN_MS + splash::HOLD_MS;
    let skip_done = skipped && elapsed_ms >= MIN_SKIP_MS;
    hold_done || skip_done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_in_ramp() {
        assert!(fade_alpha(0.0, None) < 0.01);
        assert!((fade_alpha(splash::FADE_IN_MS, None) - 1.0).abs() < 0.01);
        // Monotone ramp in between.
        let a = fade_alpha(splash::FADE_IN_MS * 0.5, None);
        assert!(a > 0.2 && a < 0.8);
    }

    #[test]
    fn hold_then_fadeout() {
        let t_hold = splash::FADE_IN_MS + splash::HOLD_MS * 0.5;
        assert!((fade_alpha(t_hold, None) - 1.0).abs() < 0.01);
        let t0 = splash::FADE_IN_MS + splash::HOLD_MS;
        assert!(fade_alpha(t0, Some(t0)) > 0.9);
        assert!(fade_alpha(t0 + splash::FADE_OUT_MS, Some(t0)) < 0.01);
    }

    #[test]
    fn resolve_gates() {
        // Not ready → never, even past the hold.
        assert!(!should_resolve(99_999.0, false, true));
        // Ready + hold done → resolve.
        assert!(should_resolve(
            splash::FADE_IN_MS + splash::HOLD_MS,
            true,
            false
        ));
        // Ready + skip before min → no; after min → yes.
        assert!(!should_resolve(300.0, true, true));
        assert!(should_resolve(MIN_SKIP_MS, true, true));
        // Ready + hold not done + no skip → no.
        assert!(!should_resolve(1000.0, true, false));
    }

    #[test]
    fn hue_and_crest_are_deterministic_and_bounded() {
        for t in [0.0, 1.5, 24.0, 137.25] {
            let h = hue_phase(t);
            assert!((0.0..1.0).contains(&h));
            let c = crest_x(t);
            assert!((-0.8..0.8).contains(&c));
        }
        assert_eq!(hue_phase(0.0), hue_phase(0.0));
        assert_eq!(hue_phase(splash::HUE_CYCLE_S), hue_phase(0.0).abs() % 1.0);
    }
}
