//! Custom cameras implementing macroquad's public `Camera` trait.
//!
//! `CardCamera` reproduces the Three.js calibration of `cards3d.ts`
//! exactly (verified against three 0.187's projection matrix):
//! - CSS `perspective: 1200dvh` -> eye at z = PERSP_VH, fov = 2·atan(0.5/12);
//!   world unit = 1 viewport height, so a card of np::SIZE spans exactly
//!   np::SIZE of the viewport height at z = 0.
//! - CSS `perspective-origin: 50% 45%` -> three's `setViewOffset(w, h, 0,
//!   0.05·h, w, h)`, which shifts the whole frustum down by 0.05·height:
//!   top = top0 − 0.05·height, bottom = −top0 − 0.05·height. The camera
//!   axis (world origin) then projects to screen fraction (0.5, 0.45).
//!
//! `flip_y` (set on Apple platforms when rendering into a render target)
//! compensates the framebuffer orientation difference between OpenGL
//! (texture t=0 at the bottom) and Metal (texture row 0 / uv.y=0 at the
//! top), so the reflection render target has identical GL-oriented content
//! on both backends and the water shader can sample it identically.

use macroquad::camera::Camera;
use macroquad::prelude::{mat4, vec3, vec4, Mat4, RenderPass, RenderTarget, Vec3};

use crate::tokens::camera::{ORIGIN_Y, PERSP_VH};

/// Identity camera: draw-call positions are already in NDC (fullscreen
/// quads for the water, scrim, clear and blit passes). `render_target`
/// selects the scene RT (Phase 6 letterbox) or the window.
#[derive(Default)]
pub struct NdcCamera {
    pub render_target: Option<RenderTarget>,
}

impl Camera for NdcCamera {
    fn matrix(&self) -> Mat4 {
        Mat4::IDENTITY
    }
    fn depth_enabled(&self) -> bool {
        false
    }
    fn render_pass(&self) -> Option<RenderPass> {
        self.render_target.as_ref().map(|rt| rt.render_pass.clone())
    }
    fn viewport(&self) -> Option<(i32, i32, i32, i32)> {
        None
    }
}

/// The calibrated perspective camera for the card/reflection passes.
pub struct CardCamera {
    pub aspect: f32,
    /// Viewport height in px — the reference expresses px-space effects
    /// (shadow blur margins) relative to it.
    pub view_h: f32,
    /// Set when rendering the reflection layer into a render target.
    pub render_target: Option<RenderTarget>,
    /// Metal render-target orientation fix (see module docs).
    pub flip_y: bool,
}
impl CardCamera {
    pub fn new(aspect: f32) -> Self {
        Self {
            aspect,
            view_h: crate::tokens::CANVAS_H,
            render_target: None,
            flip_y: false,
        }
    }

    /// World position of a card center from slot-model coordinates
    /// (centerX/centerY in vh fractions): identical to the reference
    /// mapping `x = centerX − 0.5·aspect, y = ORIGIN_Y − centerY`.
    pub fn world_pos(center_x: f32, center_y: f32, aspect: f32) -> Vec3 {
        vec3(center_x - 0.5 * aspect, ORIGIN_Y - center_y, 0.0)
    }

    /// World point on the z=0 plane that projects to the screen fraction
    /// `(fx, fy)` (fractions from the top-left, like CSS). Used for the
    /// now-playing dim scale, which CSS applies to the `.nowplaying`
    /// element about its center (0.5, 0.5) — NOT the perspective origin.
    /// Since every np card sits at z = 0, scaling world x/y about this
    /// point is exactly the CSS screen-space scale.
    pub fn world_at_screen(&self, fx: f32, fy: f32) -> Vec3 {
        let near = 0.1f32;
        let top0 = near * 0.5 / PERSP_VH;
        let height = 2.0 * top0;
        let width = self.aspect * height;
        let (l, r) = (-0.5 * width, 0.5 * width);
        let (t, b) = (top0 - 0.05 * height, -top0 - 0.05 * height);
        // NDC of the screen fraction.
        let ndc_x = 2.0 * fx - 1.0;
        let ndc_y = 1.0 - 2.0 * fy;
        // Inverting the projection at the z=0 world plane (view-space
        // z_v = −PERSP_VH, clip w = PERSP_VH):
        //   x_ndc = 2·near·x_v/((r−l)·PERSP_VH) − (r+l)/(r−l)
        //   y_ndc = 2·near·y_v/((t−b)·PERSP_VH) − (t+b)/(t−b)
        let x = (ndc_x + (r + l) / (r - l)) * (r - l) * PERSP_VH / (2.0 * near);
        let y = (ndc_y + (t + b) / (t - b)) * (t - b) * PERSP_VH / (2.0 * near);
        vec3(x, y, 0.0)
    }

    fn projection(&self) -> Mat4 {
        let near = 0.1f32;
        let far = 100.0f32;
        // top0 = near * tan(fov/2); tan(fov/2) = 0.5 / PERSP_VH exactly.
        let top0 = near * 0.5 / PERSP_VH;
        let height = 2.0 * top0;
        let width = self.aspect * height;
        let l = -0.5 * width;
        let r = 0.5 * width;
        // setViewOffset(w, h, 0, 0.05h, w, h): frustum shifted down 0.05·height.
        let t = top0 - 0.05 * height;
        let b = -top0 - 0.05 * height;
        let mut p = mat4(
            vec4(2.0 * near / (r - l), 0.0, 0.0, 0.0),
            vec4(0.0, 2.0 * near / (t - b), 0.0, 0.0),
            vec4(
                (r + l) / (r - l),
                (t + b) / (t - b),
                -(far + near) / (far - near),
                -1.0,
            ),
            vec4(0.0, 0.0, -2.0 * far * near / (far - near), 0.0),
        );
        if self.flip_y {
            p = mat4(
                vec4(1.0, 0.0, 0.0, 0.0),
                vec4(0.0, -1.0, 0.0, 0.0),
                vec4(0.0, 0.0, 1.0, 0.0),
                vec4(0.0, 0.0, 0.0, 1.0),
            ) * p;
        }
        p
    }
}

impl Camera for CardCamera {
    fn matrix(&self) -> Mat4 {
        self.projection()
            * Mat4::look_at_rh(vec3(0.0, 0.0, PERSP_VH), Vec3::ZERO, vec3(0.0, 1.0, 0.0))
    }
    fn depth_enabled(&self) -> bool {
        false // painter's order everywhere, like the reference
    }
    fn render_pass(&self) -> Option<RenderPass> {
        self.render_target.as_ref().map(|rt| rt.render_pass.clone())
    }
    fn viewport(&self) -> Option<(i32, i32, i32, i32)> {
        None
    }
}

/// The calibrated perspective camera for the channel-grid pass,
/// reproducing the CSS globe of `Carousel.tsx`:
/// `perspective: globe.perspVh·100dvh` (eye at 1.4 world units, world
/// unit = 1 viewport height), `perspective-origin` default 50% 50%
/// (symmetric frustum, no view offset). Tiles sit at z = 0 … 0.08.
pub struct GridCamera {
    pub aspect: f32,
    /// Set when rendering into the scene render target.
    pub render_target: Option<RenderTarget>,
}

impl GridCamera {
    pub fn new(aspect: f32) -> Self {
        Self {
            aspect,
            render_target: None,
        }
    }
}

impl Camera for GridCamera {
    fn matrix(&self) -> Mat4 {
        let near = 0.01f32;
        let far = 10.0f32;
        let pv = crate::tokens::carousel::globe::PERSP_VH;
        let top0 = near * 0.5 / pv;
        let height = 2.0 * top0;
        let width = self.aspect * height;
        let (l, r) = (-0.5 * width, 0.5 * width);
        let (t, b) = (top0, -top0);
        let p = mat4(
            vec4(2.0 * near / (r - l), 0.0, 0.0, 0.0),
            vec4(0.0, 2.0 * near / (t - b), 0.0, 0.0),
            vec4(
                (r + l) / (r - l),
                (t + b) / (t - b),
                -(far + near) / (far - near),
                -1.0,
            ),
            vec4(0.0, 0.0, -2.0 * far * near / (far - near), 0.0),
        );
        p * Mat4::look_at_rh(vec3(0.0, 0.0, pv), Vec3::ZERO, vec3(0.0, 1.0, 0.0))
    }
    fn depth_enabled(&self) -> bool {
        false
    }
    fn render_pass(&self) -> Option<RenderPass> {
        self.render_target.as_ref().map(|rt| rt.render_pass.clone())
    }
    fn viewport(&self) -> Option<(i32, i32, i32, i32)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference: three 0.187 PerspectiveCamera(fov=2·atan(0.5/12), aspect
    /// 480/272, 0.1, 100), position (0,0,12), setViewOffset(480,272,0,13.6,480,272).
    /// Projection matrix (column-major) extracted from three:
    /// [13.6,0,0,0, 0,24,0,0, 0,-0.1,-1.002002002002002,-1, 0,0,-0.20020020020020018,0]
    #[test]
    fn projection_matches_three_js() {
        let cam = CardCamera::new(480.0 / 272.0);
        let p = cam.projection();
        let want = [
            [13.6, 0.0, 0.0, 0.0],
            [0.0, 24.0, 0.0, 0.0],
            [0.0, -0.1, -1.002002002002002, -1.0],
            [0.0, 0.0, -0.20020020020020018, 0.0],
        ];
        // Compare column by column.
        let cols = [&p.x_axis, &p.y_axis, &p.z_axis, &p.w_axis];
        for (c, col) in cols.iter().enumerate() {
            for (r, v) in col.to_array().iter().enumerate() {
                assert!(
                    (*v as f64 - want[c][r]).abs() < 1e-6 * want[c][r].abs().max(1.0),
                    "P[{c}][{r}] = {v}, expected {}",
                    want[c][r]
                );
            }
        }
    }

    /// The front card center (slot 0 at rest) must project to exactly the
    /// token fractions (0.23, 0.51) of the viewport — the reference app's
    /// `cards3d().snapshot()` rect confirms this.
    #[test]
    fn front_card_projects_to_token_position() {
        let aspect = 480.0 / 272.0;
        let cam = CardCamera::new(aspect);
        let m = cam.matrix();
        let center_x = 0.23 * aspect;
        let world = CardCamera::world_pos(center_x, 0.51, aspect);
        let clip = m * vec4(world.x, world.y, world.z, 1.0);
        let ndc_x = clip.x / clip.w;
        let ndc_y = clip.y / clip.w;
        let frac_x = ndc_x * 0.5 + 0.5;
        let frac_y = 1.0 - (ndc_y * 0.5 + 0.5);
        assert!((frac_x - 0.23).abs() < 1e-5, "x frac {frac_x}");
        assert!((frac_y - 0.51).abs() < 1e-5, "y frac {frac_y}");
    }

    #[test]
    fn world_origin_projects_to_perspective_origin() {
        let cam = CardCamera::new(480.0 / 272.0);
        let m = cam.matrix();
        let clip = m * vec4(0.0, 0.0, 0.0, 1.0);
        let frac_y = 1.0 - (clip.y / clip.w * 0.5 + 0.5);
        assert!((frac_y - ORIGIN_Y).abs() < 1e-5, "origin frac_y {frac_y}");
    }

    /// The dim-scale anchor: the world point projecting to the viewport
    /// center must round-trip through the projection (used to reproduce
    /// the CSS `.nowplaying` scale about (0.5, 0.5)).
    #[test]
    fn world_at_screen_round_trips() {
        let cam = CardCamera::new(480.0 / 272.0);
        let m = cam.matrix();
        for (fx, fy) in [(0.5, 0.5), (0.2, 0.8), (0.45, 0.45)] {
            let w = cam.world_at_screen(fx, fy);
            let clip = m * vec4(w.x, w.y, w.z, 1.0);
            let gx = clip.x / clip.w * 0.5 + 0.5;
            let gy = 1.0 - (clip.y / clip.w * 0.5 + 0.5);
            assert!((gx - fx).abs() < 1e-5, "x {gx} != {fx}");
            assert!((gy - fy).abs() < 1e-5, "y {gy} != {fy}");
        }
    }

    #[test]
    fn grid_camera_center_is_symmetric() {
        let cam = GridCamera::new(480.0 / 272.0);
        let m = cam.matrix();
        // The world origin projects to the viewport center (CSS default
        // perspective-origin 50% 50%).
        let clip = m * vec4(0.0, 0.0, 0.0, 1.0);
        assert!((clip.x / clip.w).abs() < 1e-6);
        assert!((clip.y / clip.w).abs() < 1e-6);
        // A tile 1 vh tall at z=0 spans exactly the viewport height.
        let top = m * vec4(0.0, 0.5, 0.0, 1.0);
        let bot = m * vec4(0.0, -0.5, 0.0, 1.0);
        let span = (top.y / top.w - bot.y / bot.w) * 0.5;
        assert!((span - 1.0).abs() < 1e-6, "z=0 unit span {span}");
    }
}
