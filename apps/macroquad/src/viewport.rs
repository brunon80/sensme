//! Logical-viewport mapping (Phase 6): the PSP screen is always
//! 480×272 logical pixels, uniformly scaled and centered in the window
//! with letterboxing/pillarboxing. All layout, hit-testing and
//! interaction math runs in logical coordinates; the window size only
//! affects this mapping and the final blit.
//!
//! Pure functions — no rendering, fully unit-tested.

use crate::tokens::{CANVAS_H, CANVAS_W};

/// How the 480×272 logical screen maps onto the window client area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    /// Uniform scale factor (logical px → window px).
    pub scale: f32,
    /// Top-left of the logical viewport, in window px.
    pub x: f32,
    pub y: f32,
    /// Viewport size in window px (always `480*scale × 272*scale`).
    pub w: f32,
    pub h: f32,
}

/// Fit the logical screen uniformly into a `win_w × win_h` client area:
/// scale = min(w/480, h/272), centered. Never crops, never distorts:
/// any window aspect ratio is served with letterbox/pillarbox bars.
/// Very small windows scale down below 1:1 (documented minimum-usable
/// behavior: the whole PSP screen stays visible and interactive, just
/// small — no clipping of UI elements).
pub fn fit(win_w: f32, win_h: f32) -> Fit {
    let win_w = win_w.max(1.0);
    let win_h = win_h.max(1.0);
    let scale = (win_w / CANVAS_W).min(win_h / CANVAS_H);
    let w = CANVAS_W * scale;
    let h = CANVAS_H * scale;
    Fit {
        scale,
        x: (win_w - w) / 2.0,
        y: (win_h - h) / 2.0,
        w,
        h,
    }
}

/// Window pixel (macroquad `mouse_position` space: origin top-left,
/// y down) → logical 480×272 px. Points outside the viewport map to
/// coordinates outside [0, 480]×[0, 272]; callers treat those as
/// misses (hit-testing is bounds-checked downstream).
pub fn window_to_logical(f: Fit, px: f32, py: f32) -> (f32, f32) {
    ((px - f.x) / f.scale, (py - f.y) / f.scale)
}

/// True when a window point lies inside the logical viewport.
pub fn in_viewport(f: Fit, px: f32, py: f32) -> bool {
    px >= f.x && px < f.x + f.w && py >= f.y && py < f.y + f.h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_multiple_scales_without_bars() {
        let f = fit(960.0, 544.0);
        assert_eq!(
            f,
            Fit {
                scale: 2.0,
                x: 0.0,
                y: 0.0,
                w: 960.0,
                h: 544.0
            }
        );
        let f = fit(480.0, 272.0);
        assert_eq!(f.scale, 1.0);
        assert_eq!((f.x, f.y), (0.0, 0.0));
    }

    #[test]
    fn wider_window_pillarboxes_horizontally() {
        // 2:1 window, 480:272 screen → height-limited, bars left/right.
        let f = fit(1600.0, 800.0);
        let s = 800.0 / 272.0;
        assert!((f.scale - s).abs() < 1e-6);
        assert!((f.h - 800.0).abs() < 1e-4);
        assert!(f.w < 1600.0);
        assert!((f.x - (1600.0 - f.w) / 2.0).abs() < 1e-4);
        assert!((f.y).abs() < 1e-6);
    }

    #[test]
    fn taller_window_letterboxes_vertically() {
        // 4:3 window → width-limited, bars top/bottom.
        let f = fit(640.0, 480.0);
        let s = 640.0 / 480.0;
        assert!((f.scale - s).abs() < 1e-6);
        assert!((f.w - 640.0).abs() < 1e-4);
        assert!(f.h < 480.0);
        assert!((f.y - (480.0 - f.h) / 2.0).abs() < 1e-4);
        assert!((f.x).abs() < 1e-6);
    }

    #[test]
    fn portrait_window_pillarboxes() {
        let f = fit(400.0, 900.0);
        let s = 400.0 / 480.0;
        assert!((f.scale - s).abs() < 1e-6);
        assert!((f.w - 400.0).abs() < 1e-4);
        assert!(f.h < 900.0);
    }

    #[test]
    fn tiny_window_scales_down_never_crops() {
        let f = fit(120.0, 68.0);
        assert!((f.scale - 0.25).abs() < 1e-6);
        assert!((f.w - 120.0).abs() < 1e-4);
        assert!((f.h - 68.0).abs() < 1e-4);
        // Degenerate sizes are clamped, never divide by zero.
        let f = fit(0.0, 0.0);
        assert!(f.scale > 0.0 && f.scale.is_finite());
    }

    #[test]
    fn round_trip_center_and_corners() {
        let f = fit(1280.0, 720.0);
        // Window center maps to logical center.
        let (lx, ly) = window_to_logical(f, 640.0, 360.0);
        assert!((lx - 240.0).abs() < 1e-4 && (ly - 136.0).abs() < 1e-4);
        // Viewport corners map to logical corners.
        let (lx, ly) = window_to_logical(f, f.x, f.y);
        assert!(lx.abs() < 1e-4 && ly.abs() < 1e-4);
        let (lx, ly) = window_to_logical(f, f.x + f.w, f.y + f.h);
        assert!((lx - 480.0).abs() < 1e-3 && (ly - 272.0).abs() < 1e-3);
    }

    #[test]
    fn viewport_membership_bounds() {
        let f = fit(640.0, 480.0);
        assert!(in_viewport(f, 320.0, 240.0));
        assert!(!in_viewport(f, 5.0, 5.0)); // inside window, inside letterbox bar
        assert!(!in_viewport(f, 639.0, 5.0));
    }

    #[test]
    fn aspect_ratio_is_always_preserved() {
        for (w, h) in [
            (480.0, 272.0),
            (960.0, 544.0),
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (1280.0, 1024.0),
            (400.0, 900.0),
            (120.0, 68.0),
        ] {
            let f = fit(w, h);
            let ar = f.w / f.h;
            let want = CANVAS_W / CANVAS_H;
            assert!(
                (ar - want).abs() / want < 1e-5,
                "{w}x{h}: viewport aspect {ar} != {want}"
            );
            assert!(
                f.w <= w + 1e-4 && f.h <= h + 1e-4,
                "{w}x{h}: viewport exceeds window"
            );
        }
    }
}
