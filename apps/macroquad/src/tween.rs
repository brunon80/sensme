//! Port of the cubic-bezier timing solver from `cards3d.ts` (Newton
//! iteration + bisection fallback), reproducing the CSS easings exactly.
//! Internals run in f64 like the reference (JavaScript); the result is
//! handed to the f32 render path.

/// cubic-bezier(x1,y1,x2,y2) timing solver.
pub fn bezier(x1: f64, y1: f64, x2: f64, y2: f64) -> impl Fn(f64) -> f64 {
    let cx = 3.0 * x1;
    let bx = 3.0 * (x2 - x1) - cx;
    let ax = 1.0 - cx - bx;
    let cy = 3.0 * y1;
    let by = 3.0 * (y2 - y1) - cy;
    let ay = 1.0 - cy - by;
    move |x: f64| {
        let sample_x = |t: f64| ((ax * t + bx) * t + cx) * t;
        let sample_y = |t: f64| ((ay * t + by) * t + cy) * t;
        let dx = |t: f64| (3.0 * ax * t + 2.0 * bx) * t + cx;
        if x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        let mut t = x;
        for _ in 0..8 {
            let err = sample_x(t) - x;
            if err.abs() < 1e-6 {
                return sample_y(t);
            }
            let d = dx(t);
            if d.abs() < 1e-6 {
                break;
            }
            t -= err / d;
        }
        let mut lo = 0.0;
        let mut hi = 1.0;
        t = x;
        while lo < hi {
            let err = sample_x(t) - x;
            if err.abs() < 1e-6 {
                break;
            }
            if err > 0.0 {
                hi = t;
            } else {
                lo = t;
            }
            t = (lo + hi) / 2.0;
        }
        sample_y(t)
    }
}

/// The 520 ms step morph easing: cubic-bezier(0.45, 0, 0.25, 1).
pub fn step_ease() -> impl Fn(f64) -> f64 {
    bezier(0.45, 0.0, 0.25, 1.0)
}

/// The grid step / dim / scrim easing (styles.css: `cubic-bezier(0.25,
/// 0.1, 0.25, 1)` on `.tile`, `.grid-scrim`, `.nowplaying`).
pub fn carousel_ease() -> impl Fn(f64) -> f64 {
    bezier(0.25, 0.1, 0.25, 1.0)
}

/// CSS `ease-out` keyword: cubic-bezier(0, 0, 0.58, 1) (`.carousel.enter`).
pub fn css_ease_out() -> impl Fn(f64) -> f64 {
    bezier(0.0, 0.0, 0.58, 1.0)
}

/// CSS `ease-in` keyword: cubic-bezier(0.42, 0, 1, 1) (`.carousel.exit`).
pub fn css_ease_in() -> impl Fn(f64) -> f64 {
    bezier(0.42, 0.0, 1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_and_monotonicity() {
        let e = step_ease();
        assert_eq!(e(0.0), 0.0);
        assert_eq!(e(1.0), 1.0);
        let mut prev = -1.0;
        for i in 0..=100 {
            let v = e(i as f64 / 100.0);
            assert!(v >= prev, "easing must be monotonic at {i}");
            prev = v;
        }
    }

    #[test]
    fn matches_reference_values() {
        // Reference values from the TS solver (cards3d.ts STEP_EASE).
        let e = step_ease();
        let cases = [
            (0.25, 0.17240883230155427),
            (0.5, 0.72935453557627),
            (0.75, 0.9527707413092579),
        ];
        for (x, want) in cases {
            let got = e(x);
            assert!(
                (got - want).abs() < 1e-6,
                "ease({x}) = {got}, expected {want}"
            );
        }
    }
}
