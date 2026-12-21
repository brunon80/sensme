//! Marquee scroll math — a pure transcription of the production web
//! shell's now-playing line scroll (UI_SPEC §2).
//!
//! Source of truth (read-only reference `apps/web`):
//!
//! - `src/ui/NowPlaying.tsx` `Marquee` (measure): a line whose inner
//!   width overflows its container by more than 1 px runs the marquee;
//!   the scroll distance is the exact overflow plus 8 px of breathing
//!   room (`--marquee-px = over + 8`). A line that fits stays static
//!   with the CSS ellipsis path.
//! - `src/styles.css` `.marquee` / `.marquee-inner.marquee-run` /
//!   `@keyframes marquee-scroll`:
//!   `animation: marquee-scroll <1.5s + px·0.01s> linear infinite` with
//!   keyframes `0%, 12% → translateX(0)` and `88%, 100% →
//!   translateX(−px)` — a 12%-of-duration pause at each end and a
//!   linear scroll phase in between; the loop then snaps back to 0.
//!
//! Every line (title, second, and their `.np-text-reflect` copies) is
//! pinned to one shared `DocumentTimeline` in the web shell, so all of
//! them scroll in lockstep; the PoC reproduces that with a single phase
//! origin (`NpView::text_origin`, the track-change time — the web
//! remounts `.np-text` per track, restarting every animation together).
//!
//! The offset is a pure function of (scroll distance, time): shot mode
//! pins `sim_t`, so captures are deterministic.

use crate::tokens::np_text;

/// `NowPlaying.tsx` `measure`: `over <= 1` stays static (the CSS
/// ellipsis path); only a real overflow runs the marquee.
pub const OVERFLOW_EPS: f32 = 1.0;

/// `NowPlaying.tsx`: `--marquee-px = over + 8` — the extra 8 px lets
/// the line breathe before the loop restarts (px, not %: a unitless
/// custom property keeps both the translate and the duration calcs
/// valid).
pub const BREATH_PX: f32 = 8.0;

/// `styles.css` L286: `animation-duration: calc(1.5s + px * 0.01s)`.
pub const BASE_DURATION_S: f32 = 1.5;
/// Seconds added per scrolled px (styles.css L286 `* 0.01s`).
pub const PX_DURATION_S: f32 = 0.01;

/// `@keyframes marquee-scroll` (styles.css L288-291): the first 12%
/// hold `translateX(0)`; the last 12% hold `translateX(−px)`; the
/// middle 76% interpolate linearly (the animation timing function is
/// `linear`).
pub const PAUSE_START: f32 = 0.12;
pub const PAUSE_END: f32 = 0.88;

/// A line runs the marquee when its inner width overflows the container
/// (shrink-to-fit box) by more than [`OVERFLOW_EPS`].
pub fn runs(inner_w: f32, container_w: f32) -> bool {
    inner_w - container_w > OVERFLOW_EPS
}

/// Scroll distance in px for a running line: the exact overflow plus
/// [`BREATH_PX`] (valid only when [`runs`] is true).
pub fn scroll_px(inner_w: f32, container_w: f32) -> f32 {
    inner_w - container_w + BREATH_PX
}

/// One animation cycle length in seconds for a scroll distance of `px`
/// (styles.css L286).
pub fn duration_s(px: f32) -> f32 {
    BASE_DURATION_S + px * PX_DURATION_S
}

/// Scroll offset (px, `0..=px`) at time `t_s` seconds after the
/// animation started — the [`PAUSE_START`]…[`PAUSE_END`] keyframe
/// curve, looping with `rem_euclid` (the web animation is `infinite`;
/// the wrap snaps `px → 0`, which the end/start pauses and the +8 px
/// breathing room make unobtrusive — same as the web).
pub fn scroll_offset(px: f32, t_s: f32) -> f32 {
    let d = duration_s(px);
    let p = t_s.rem_euclid(d) / d;
    if p < PAUSE_START {
        0.0
    } else if p < PAUSE_END {
        px * (p - PAUSE_START) / (PAUSE_END - PAUSE_START)
    } else {
        px
    }
}

/// [`scroll_offset`] in the PoC's millisecond time base.
pub fn scroll_offset_ms(px: f32, t_ms: f64) -> f32 {
    scroll_offset(px, (t_ms * 0.001) as f32)
}

/// The container the lines are measured against: the shrink-to-fit
/// `.np-text` box (widest line, capped at 44 dvw — styles.css
/// `.np-text { max-width: 44dvw }`). Shared with `render::Renderer` so
/// the draw path and this module agree on the box.
pub fn container_w(title_w: f32, second_w: f32) -> f32 {
    title_w
        .max(second_w)
        .min(np_text::MAX_W * crate::tokens::CANVAS_W)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The gate's long title (apps/web/scripts/marquee.mjs META) at a
    /// realistic 16 px measure: overflow → runs, distance = over + 8.
    #[test]
    fn long_line_runs_with_breathing_room() {
        assert!(runs(800.0, 211.2));
        assert!((scroll_px(800.0, 211.2) - (800.0 - 211.2 + 8.0)).abs() < 1e-4);
        // The 1 px epsilon: exactly 1 px over stays static (CSS path).
        assert!(!runs(212.2, 211.2));
        // Just over the epsilon runs.
        assert!(runs(212.3, 211.2));
        // A line that fits (or is the widest, defining the box) never
        // runs: overflow <= 0.
        assert!(!runs(211.2, 211.2));
        assert!(!runs(100.0, 211.2));
    }

    /// styles.css L286: duration = 1.5 s + px · 0.01 s.
    #[test]
    fn duration_formula() {
        assert!((duration_s(0.0) - 1.5).abs() < 1e-6);
        assert!((duration_s(97.0) - 2.47).abs() < 1e-4);
        assert!((duration_s(627.0) - 7.77).abs() < 1e-3);
    }

    /// The keyframe curve: pause at 0 for the first 12%, linear across
    /// the middle 76%, hold at px for the last 12%.
    #[test]
    fn keyframe_curve() {
        let px = 100.0;
        let d = duration_s(px); // 2.5 s
                                // Phase 0 and inside the start pause: offset 0.
        assert_eq!(scroll_offset(px, 0.0), 0.0);
        assert_eq!(scroll_offset(px, 0.12 * d - 0.001), 0.0);
        // Exactly at 12%: the formula lands on 0 (continuous).
        assert!(scroll_offset(px, 0.12 * d).abs() < 1e-4);
        // Mid scroll phase: linear.
        let mid = scroll_offset(px, 0.5 * d);
        assert!((mid - px * (0.5 - 0.12) / 0.76).abs() < 1e-3, "mid {mid}");
        // Exactly at 88%: full distance (continuous).
        assert!((scroll_offset(px, 0.88 * d) - px).abs() < 1e-3);
        // End pause holds px.
        assert!((scroll_offset(px, 0.99 * d) - px).abs() < 1e-3);
        // Monotone non-decreasing across one cycle, t ∈ [0, d): the
        // loop's px → 0 snap happens exactly at t = d (covered by
        // `loops_exactly`).
        let mut prev = -1.0;
        for i in 0..1000 {
            let o = scroll_offset(px, (i as f32 / 1000.0) * d);
            assert!(o >= prev - 1e-6, "non-monotone at step {i}");
            assert!((0.0..=px + 1e-3).contains(&o), "out of range at {i}");
            prev = o;
        }
    }

    /// The animation is `infinite`: offset(t) == offset(t + n·duration)
    /// exactly (deterministic shot captures rely on this).
    #[test]
    fn loops_exactly() {
        let px = 627.0;
        let d = duration_s(px) as f64;
        for t in [0.3, 1.0, 2.5, 4.9, 7.7] {
            let a = scroll_offset_ms(px, t * 1000.0);
            let b = scroll_offset_ms(px, (t + d) * 1000.0);
            let c = scroll_offset_ms(px, (t + 3.0 * d) * 1000.0);
            assert!((a - b).abs() < 1e-3, "wrap t={t}: {a} vs {b}");
            assert!((a - c).abs() < 1e-3, "3x wrap t={t}: {a} vs {c}");
        }
    }

    /// Lockstep (the shared DocumentTimeline): two lines with the same
    /// distance and the same phase origin show the same offset — the
    /// title and its reflection copy, and the second line when both
    /// overflow by the same amount, never drift apart.
    #[test]
    fn lockstep_same_inputs_same_offset() {
        let px = 300.0;
        for t_ms in [0.0, 640.0, 1300.0, 2500.0, 9999.0] {
            let a = scroll_offset_ms(px, t_ms);
            let b = scroll_offset_ms(px, t_ms);
            assert_eq!(a, b);
        }
    }

    /// Negative elapsed time (defensive: the phase origin can sit after
    /// `now` only if a caller misorders state) wraps like the CSS
    /// timeline rather than returning garbage.
    #[test]
    fn negative_time_wraps() {
        let px = 100.0;
        let d = duration_s(px);
        let a = scroll_offset(px, -0.25 * d);
        let b = scroll_offset(px, 0.75 * d);
        assert!((a - b).abs() < 1e-3, "{a} vs {b}");
    }

    /// The container is the shrink-to-fit box: widest line, capped at
    /// 44 dvw (211.2 px on the 480-wide canvas).
    #[test]
    fn container_is_shrink_to_fit_capped() {
        let w = crate::tokens::CANVAS_W;
        assert!((container_w(150.0, 200.0) - 200.0).abs() < 1e-4);
        assert!((container_w(800.0, 200.0) - np_text::MAX_W * w).abs() < 1e-4);
        assert!((container_w(50.0, 60.0) - 60.0).abs() < 1e-4);
    }

    /// Scroll speed sanity: the CSS comment claims "~100 px/s". The
    /// exact formula gives px / (0.76·(1.5 + 0.01·px)) — asymptotic to
    /// ~131 px/s, ~100 px/s around px ≈ 330. Guard the transcription
    /// against a future "fix" that changes the curve.
    #[test]
    fn speed_matches_css_formula() {
        let px = 330.0;
        let d = duration_s(px);
        let speed = px / ((PAUSE_END - PAUSE_START) * d);
        assert!((90.0..115.0).contains(&speed), "speed {speed}");
    }
}
