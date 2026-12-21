//! Deterministic scene snapshot: a JSON dump compatible in purpose with the
//! production `window.__moodwave.cards3d()` automation seam
//! (cards3d.ts `snapshot()`): same field names for card identity, slot,
//! world position, rotationY, scale, opacity and projected screen rect,
//! plus PoC extras for transition progress and pending state.

use macroquad::prelude::*;

use crate::camera::CardCamera;
use crate::render::card_frame;
use crate::scene::Scene;

/// Projected screen rect (canvas px) of a card's four corners.
fn projected_rect(
    cam: &CardCamera,
    st: &crate::scene::CardState,
    w: f32,
    h: f32,
) -> (f32, f32, f32, f32) {
    let m = cam.matrix();
    let f = card_frame(cam, st);
    let (s, c) = (f.yaw.sin(), f.yaw.cos());
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for (lx, ly) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
        let local = vec3(lx * 2.0 * f.hx, ly * 2.0 * f.hy, 0.0);
        let world = f.center + vec3(local.x * c, local.y, -local.x * s);
        let clip = m * vec4(world.x, world.y, world.z, 1.0);
        let ndc_x = clip.x / clip.w;
        let ndc_y = clip.y / clip.w;
        let px = (ndc_x * 0.5 + 0.5) * w;
        let py = (1.0 - (ndc_y * 0.5 + 0.5)) * h;
        min_x = min_x.min(px);
        max_x = max_x.max(px);
        min_y = min_y.min(py);
        max_y = max_y.max(py);
    }
    (min_x, min_y, max_x - min_x, max_y - min_y)
}

fn f(v: f32) -> String {
    format!("{:.5}", v as f64)
}

/// Build the JSON snapshot (same shape as the reference `cards3d()` plus
/// `pending`, `pos` and `transitionProgress` extras). `sw`/`sh` are the
/// live canvas size (rects are in canvas px).
pub fn snapshot_json(scene: &Scene, cam: &CardCamera, now: f64, sw: f32, sh: f32) -> String {
    let mut cards = Vec::new();
    for st in scene.draw_order() {
        let frame = card_frame(cam, st);
        let (x, y, w, h) = projected_rect(cam, st, sw, sh);
        cards.push(format!(
            "    {{\n      \"queueIdx\": {},\n      \"k\": {},\n      \"position\": {{ \"x\": {}, \"y\": {}, \"z\": 0.0 }},\n      \"rotationY\": {},\n      \"scale\": {},\n      \"opacity\": {},\n      \"tilt\": {},\n      \"reflection\": {{ \"squash\": {}, \"baseY\": {} }},\n      \"rect\": {{ \"x\": {}, \"y\": {}, \"w\": {}, \"h\": {} }}\n    }}",
            st.id,
            st.k,
            f(frame.center.x),
            f(frame.center.y),
            f(frame.yaw),
            f(st.cur.scale),
            f(st.cur.opacity),
            f(st.cur.tilt),
            crate::tokens::water::CARD_REFLECT,
            f(frame.center.y - frame.hy),
            f(x),
            f(y),
            f(w),
            f(h),
        ));
    }
    format!(
        "{{\n  \"mode\": \"macroquad\",\n  \"canvas\": {{ \"w\": {}, \"h\": {} }},\n  \"selected\": {},\n  \"pos\": {},\n  \"pending\": {},\n  \"transitionProgress\": {},\n  \"simTimeMs\": {},\n  \"cards\": [\n{}\n  ]\n}}\n",
        sw as u32,
        sh as u32,
        // Reference semantics: the queue index of the card at k=0.
        scene
            .draw_order()
            .iter()
            .find(|c| c.k == 0)
            .map(|c| c.id.to_string())
            .unwrap_or_else(|| "null".to_string()),
        scene.pos,
        scene.pending.map(|p| p.to_string()).unwrap_or_else(|| "null".to_string()),
        f(scene.transition_progress(now) as f32),
        f(now as f32),
        cards.join(",\n"),
    )
}

/// Projected screen rect (canvas px) of a tile's four corners.
fn tile_rect(
    cam: &crate::camera::GridCamera,
    g: &crate::channels::TileGeom,
    w: f32,
    h: f32,
) -> (f32, f32, f32, f32) {
    let m = cam.matrix();
    let frame = crate::render::tile_frame(g);
    let (s, c) = (frame.yaw.sin(), frame.yaw.cos());
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for (lx, ly) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
        let local = vec3(lx * 2.0 * frame.hx, ly * 2.0 * frame.hy, 0.0);
        let world = frame.center + vec3(local.x * c, local.y, -local.x * s);
        let clip = m * vec4(world.x, world.y, world.z, 1.0);
        let px = (clip.x / clip.w * 0.5 + 0.5) * w;
        let py = (1.0 - (clip.y / clip.w * 0.5 + 0.5)) * h;
        min_x = min_x.min(px);
        max_x = max_x.max(px);
        min_y = min_y.min(py);
        max_y = max_y.max(py);
    }
    (min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Channel-grid snapshot for the `ch_*` shot states: selection, phase,
/// globe progress and per-tile geometry (same projection seam as the
/// card snapshot, grid camera).
pub fn channels_snapshot_json(
    ch: &crate::channels::ChannelState,
    cam: &crate::camera::GridCamera,
    now: f64,
    sw: f32,
    sh: f32,
) -> String {
    let tiles: Vec<String> = ch
        .tiles(now, sw / sh)
        .iter()
        .map(|g| {
            let (x, y, w, h) = tile_rect(cam, g, sw, sh);
            format!(
                "    {{\n      \"entry\": \"{}\",\n      \"name\": \"{}\",\n      \"col\": {},\n      \"row\": {},\n      \"colOff\": {},\n      \"center\": {{ \"x\": {}, \"y\": {}, \"z\": {} }},\n      \"rotationY\": {},\n      \"opacity\": {},\n      \"selected\": {},\n      \"rect\": {{ \"x\": {}, \"y\": {}, \"w\": {}, \"h\": {} }}\n    }}",
                g.entry.bg_key(),
                g.entry.name(),
                g.entry as usize,
                g.row,
                f(g.col_off),
                f(g.center[0]),
                f(g.center[1]),
                f(g.center[2]),
                f(g.yaw),
                f(g.opacity),
                g.selected,
                f(x),
                f(y),
                f(w),
                f(h),
            )
        })
        .collect();
    format!(
        "{{\n  \"mode\": \"macroquad\",\n  \"canvas\": {{ \"w\": {}, \"h\": {} }},\n  \"screen\": \"channels\",\n  \"selected\": {},\n  \"selectedEntry\": \"{}\",\n  \"phase\": \"{}\",\n  \"selCol\": {},\n  \"gridScale\": {},\n  \"gridVis\": {},\n  \"nameAlpha\": {},\n  \"simTimeMs\": {},\n  \"tiles\": [\n{}\n  ]\n}}\n",
        sw as u32,
        sh as u32,
        ch.sel,
        ch.selected_entry().name(),
        match ch.phase {
            crate::channels::Phase::On => "on",
            crate::channels::Phase::Entering => "entering",
            crate::channels::Phase::Exiting => "exiting",
        },
        f(ch.sel_col(now)),
        f(ch.grid_scale(now)),
        f(ch.grid_vis(now)),
        f(ch.name_alpha(now)),
        f(now as f32),
        tiles.join(",\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_is_valid_json_shape() {
        let scene = Scene::new(6, 480.0 / 272.0);
        let cam = CardCamera::new(480.0 / 272.0);
        let json = snapshot_json(&scene, &cam, 0.0, 480.0, 272.0);
        assert!(json.starts_with('{') && json.trim_end().ends_with('}'));
        assert!(json.contains("\"mode\": \"macroquad\""));
        assert!(json.contains("\"queueIdx\": 0"));
        assert!(json.contains("\"pending\": null"));
        // Balanced braces/brackets.
        let open = json.matches('{').count();
        let close = json.matches('}').count();
        assert_eq!(open, close);
        assert_eq!(json.matches('[').count(), json.matches(']').count());
    }

    #[test]
    fn channels_snapshot_is_valid_json_shape() {
        let ch = crate::channels::ChannelState::new(false, 12);
        let cam = crate::camera::GridCamera::new(480.0 / 272.0);
        let json = channels_snapshot_json(&ch, &cam, 0.0, 480.0, 272.0);
        assert!(json.starts_with('{') && json.trim_end().ends_with('}'));
        assert!(json.contains("\"screen\": \"channels\""));
        assert!(json.contains("\"phase\": \"on\""));
        assert!(json.contains("\"selectedEntry\""));
        let open = json.matches('{').count();
        let close = json.matches('}').count();
        assert_eq!(open, close);
        assert_eq!(json.matches('[').count(), json.matches(']').count());
    }
}
