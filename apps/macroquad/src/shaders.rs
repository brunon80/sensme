//! Shader sources for the PoC, one GLSL (OpenGL / GLSL ES 100) and one MSL
//! (Metal) implementation per material.
//!
//! Backend selection follows macroquad's own pattern (`quad_gl.rs`):
//! `ctx.info().backend` picks `ShaderSource::Glsl` or `ShaderSource::Msl`.
//! GLSL is **not** translated to MSL — both implementations are maintained
//! here and must be kept logically equivalent (same uniforms, same math).
//!
//! ## Water/backdrop pass — algorithm (language independent)
//!
//! One fullscreen quad. Coordinates are device pixels with `sy` measured
//! from the TOP edge: GLSL derives it as `uH - gl_FragCoord.y` (GL's
//! bottom-origin frag coord), MSL uses `in.position.y` directly (Metal's
//! fragment position is already top-origin). Everything else is identical:
//!
//! * Above `uWaterY`: sample the backdrop photo `Texture` at (x/uW, sy/uH).
//!   `Texture` is an uploaded image (row 0 = image top), so v=0 = image top
//!   on both backends.
//! * Below: depth `d = (sy - uWaterY) / (uH - uWaterY)`; wave height
//!   `waveH = Σ amp·sin(k·p − speed·t)` over 6 trains (2 active) with
//!   depth-warped coordinates; displacement is proportional to the surface
//!   SLOPE (central differences), not the height.
//! * Backdrop mirror: source row compressed by `uCompress`, displaced by
//!   the slope, 5-tap blur growing with depth.
//! * Card reflection layer `uCards`: a render target holding the mirrored,
//!   squashed card clones. It is GL-oriented (v=1 = screen top) on BOTH
//!   backends: on Metal the reflection camera's projection is y-flipped at
//!   render time (`camera::CardCamera::flip_y`), so the sample
//!   `v = 1 − (sy + grad·slope·0.6)/uH` is identical in both languages.
//!   Composited as PREMULTIPLIED (`cd.rgb + (1−cd.a)·c`) — the GPU blend
//!   into the transparent target accumulates premultiplied alpha.
//! * Specular glints from the fake wave normal, crest/trough shading,
//!   depth opacity fade; output is premultiplied.
//! * Blend: `(ONE, ONE_MINUS_SRC_ALPHA)` — the reference's premultiplied
//!   composite, set explicitly via `MaterialParams::pipeline_params`.
//!
//! ## Card/shadow/reflection material
//!
//! Textured quad; per-vertex `color0.a` carries the card opacity (baked
//! into the CPU-rebuilt mesh). Output is straight alpha
//! `(rgb, a_tex·a_vertex)` with blend `(SRC_ALPHA, ONE_MINUS_SRC_ALPHA)` —
//! identical to three.js `MeshBasicMaterial` NormalBlending, which is what
//! makes the render-target accumulation premultiplied.
//!
//! ## Clear material
//!
//! Writes transparent black over the whole render target. macroquad does
//! not clear render targets on entry (`PassAction::Nothing`), so the
//! reflection pass starts with an explicit fullscreen clear quad, blended
//! with `(ZERO, ZERO)`. Backend-independent.
//!
//! ## Uniform packing (MSL struct must match macroquad's byte layout)
//!
//! macroquad packs uniforms in `ShaderMeta` order: `Projection` (Mat4, @0),
//! `Model` (Mat4, @64), `_Time` (Float4, @128), then the custom uniforms in
//! `MaterialParams` order, tightly packed. The MSL `Uniforms` structs below
//! declare fields in exactly that order; the water material's 16 Float1
//! scalars occupy @144..208 so the `float4 uWaves[6]` array lands 16-byte
//! aligned at @208.
//!
//! Texture binding indices follow macroquad's fixed image order:
//! `Texture` (the draw-call texture) at index 0, the reserved
//! `_ScreenTexture` at index 1, custom textures from index 2 — so the water
//! material's `uCards` binds at `texture(2)`/`sampler(2)` in MSL.

use macroquad::miniquad::{BlendFactor, BlendValue, ShaderSource};
use macroquad::prelude::{Material, MaterialParams, PipelineParams, UniformDesc, UniformType};

/// Pick the shader source pair for the active backend.
///
/// macroquad does not expose the live `ContextInfo` to user code, and
/// miniquad panics on a mismatched source variant, so selection follows the
/// supported platform configuration: miniquad uses Metal on Apple targets
/// unless `Conf::apple_gfx_api` requests OpenGL (`miniquad::window::
/// apple_gfx_api()` is the public runtime query), and OpenGL everywhere
/// else (Windows/Linux/WASM).
fn source(
    glsl_vertex: &'static str,
    glsl_fragment: &'static str,
    msl: &'static str,
) -> ShaderSource<'static> {
    #[cfg(target_vendor = "apple")]
    let metal = matches!(
        macroquad::miniquad::window::apple_gfx_api(),
        macroquad::miniquad::conf::AppleGfxApi::Metal
    );
    #[cfg(not(target_vendor = "apple"))]
    let metal = false;
    if metal {
        ShaderSource::Msl { program: msl }
    } else {
        ShaderSource::Glsl {
            vertex: glsl_vertex,
            fragment: glsl_fragment,
        }
    }
}

// ---------------------------------------------------------------------------
// Water material
// ---------------------------------------------------------------------------

pub const WATER_VERT_GLSL: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
uniform mat4 Model;
uniform mat4 Projection;
void main() {
  gl_Position = Projection * Model * vec4(position, 1.0);
}
"#;

/// Ported VERBATIM from `scene3d.ts` FRAG (only `uTex` renamed to the
/// macroquad-reserved draw texture name `Texture`).
pub const WATER_FRAG_GLSL: &str = r#"#version 100
precision highp float;
uniform sampler2D Texture;
uniform sampler2D uCards;      // album-card reflection layer (premultiplied)
uniform float uW, uH, uWaterY, uT;
uniform vec4 uWaves[6];        // kx, ky, speed, amp (amps sum to 1)
uniform float uAmpNear, uAmpFar;
uniform float uCompress, uFreqGrow;
uniform float uOpacNear, uOpacFar;
uniform float uNormalNear, uNormalFar;
uniform float uSpecPow, uSpecAmp;
uniform float uBlurNear, uBlurFar;

vec4 cardAt(vec2 uv) { return texture2D(uCards, uv); }

float waveH(vec2 p) {
  float s = 0.0;
  for (int i = 0; i < 6; i++) {
    s += uWaves[i].w * sin(dot(uWaves[i].xy, p) - uWaves[i].z * uT);
  }
  return s;
}

vec2 wcoord(vec2 p, float d) {
  return vec2(p.x * (1.0 + 0.5 * d), p.y * (1.0 + uFreqGrow * d));
}

float waveAt(vec2 p, float d) {
  return waveH(wcoord(p, d));
}

void main() {
  // Production semantics (scene3d.ts): uW/uH are the render-target pixel
  // dimensions, so waves, displacement and the 3–5 px blur are constant
  // in screen px at any window size — exactly like the reference at its
  // canvas size. At rt_scale 1 this is the 480×272 baseline.
  float sy = uH - gl_FragCoord.y;             // px from top edge
  if (sy < uWaterY) {                        // above the waterline: photo
    gl_FragColor = texture2D(Texture, vec2(gl_FragCoord.x / uW, sy / uH));
    return;
  }
  float y = sy - uWaterY;
  float wh = uH - uWaterY;
  float d = y / wh;                          // 0 at waterline, 1 at bottom
  vec2 p = vec2(gl_FragCoord.x, y);
  float e = 1.0;
  vec2 grad = vec2(
    waveAt(p + vec2(e, 0.0), d) - waveAt(p - vec2(e, 0.0), d),
    waveAt(p + vec2(0.0, e), d) - waveAt(p - vec2(0.0, e), d)
  ) / (2.0 * e);
  float slope = mix(uAmpNear, uAmpFar, d);   // px of image offset per unit slope

  float srcY = clamp(uWaterY - (y * uCompress + grad.y * slope * 0.6), 1.0, uWaterY - 1.0);
  float srcX = clamp(gl_FragCoord.x + grad.x * slope, 0.0, uW);
  vec2 base = vec2(srcX / uW, srcY / uH);

  float blx = mix(uBlurNear, uBlurFar, d) / uW;
  float bly = mix(uBlurNear, uBlurFar, d) / uH;
  vec3 c = texture2D(Texture, base).rgb * 0.4;
  c += texture2D(Texture, base + vec2(blx, 0.0)).rgb * 0.15;
  c += texture2D(Texture, base - vec2(blx, 0.0)).rgb * 0.15;
  c += texture2D(Texture, base + vec2(0.0, bly)).rgb * 0.15;
  c += texture2D(Texture, base - vec2(0.0, bly)).rgb * 0.15;

  vec2 q = vec2((gl_FragCoord.x + grad.x * slope) / uW, 1.0 - (sy + grad.y * slope * 0.6) / uH);
  vec4 cd = cardAt(q) * 0.4;
  cd += cardAt(q + vec2(blx, 0.0)) * 0.15;
  cd += cardAt(q - vec2(blx, 0.0)) * 0.15;
  cd += cardAt(q + vec2(0.0, bly)) * 0.15;
  cd += cardAt(q - vec2(0.0, bly)) * 0.15;
  c = cd.rgb + (1.0 - cd.a) * c; // premultiplied source (GPU-accumulated)

  float ns = mix(uNormalNear, uNormalFar, d);
  vec3 n = normalize(vec3(-grad.x * ns, -grad.y * ns, 1.0));
  vec3 hv = normalize(normalize(vec3(0.15, -0.5, 0.85)) + vec3(0.0, 0.0, 1.0));
  float spec = pow(max(dot(n, hv), 0.0), uSpecPow) * uSpecAmp * (1.0 - 0.6 * d);
  c *= 0.90 + 0.16 * n.z;                    // gentle crest/trough shading

  float alpha = mix(uOpacNear, uOpacFar, d);
  c += vec3(0.06) * pow(1.0 - d, 2.5);       // faint sheen near the waterline
  c *= 1.0 - 0.08 * d * d;                   // barely deepen toward the bottom
  c += vec3(spec);
  gl_FragColor = vec4(c * alpha, alpha);     // premultiplied
}
"#;

pub const WATER_MSL: &str = r#"#include <metal_stdlib>
using namespace metal;

struct Uniforms {
  float4x4 Projection;                    // @0   (macroquad packing order)
  float4x4 Model;                         // @64
  float4 _Time;                           // @128
  float uW, uH, uWaterY, uT;              // @144
  float uAmpNear, uAmpFar, uCompress, uFreqGrow;               // @160
  float uOpacNear, uOpacFar, uNormalNear, uNormalFar;          // @176
  float uSpecPow, uSpecAmp, uBlurNear, uBlurFar;               // @192
  float4 uWaves[6];                       // @208 (16-byte aligned)
};

struct Vertex {
  float3 position [[attribute(0)]];
  float2 texcoord [[attribute(1)]];
};

struct RasterizerData {
  float4 position [[position]];
};

vertex RasterizerData vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  RasterizerData out;
  out.position = u.Projection * u.Model * float4(v.position, 1.0);
  return out;
}

float waveH(float2 p, constant Uniforms& u) {
  float s = 0.0;
  for (int i = 0; i < 6; i++) {
    float4 w = u.uWaves[i];
    s += w.w * sin(dot(w.xy, p) - w.z * u.uT);
  }
  return s;
}

float2 wcoord(float2 p, float d, constant Uniforms& u) {
  return float2(p.x * (1.0 + 0.5 * d), p.y * (1.0 + u.uFreqGrow * d));
}

float waveAt(float2 p, float d, constant Uniforms& u) {
  return waveH(wcoord(p, d, u), u);
}

fragment float4 fragmentShader(
    RasterizerData in [[stage_in]],
    constant Uniforms& u [[buffer(0)]],
    texture2d<float> Texture [[texture(0)]],
    texture2d<float> uCards [[texture(2)]],
    sampler texSmplr [[sampler(0)]],
    sampler cardsSmplr [[sampler(2)]])
{
  // Metal's fragment position is top-origin: sy is px from the top edge
  // (GLSL equivalent: uH - gl_FragCoord.y). uW/uH are the render-target
  // pixel dimensions (production scene3d.ts semantics).
  float x = in.position.x;
  float sy = in.position.y;
  if (sy < u.uWaterY) {                      // above the waterline: photo
    return Texture.sample(texSmplr, float2(x / u.uW, sy / u.uH));
  }
  float y = sy - u.uWaterY;
  float wh = u.uH - u.uWaterY;
  float d = y / wh;
  float2 p = float2(x, y);
  float e = 1.0;
  float2 grad = float2(
    waveAt(p + float2(e, 0.0), d, u) - waveAt(p - float2(e, 0.0), d, u),
    waveAt(p + float2(0.0, e), d, u) - waveAt(p - float2(0.0, e), d, u)
  ) / (2.0 * e);
  float slope = mix(u.uAmpNear, u.uAmpFar, d);

  float srcY = clamp(u.uWaterY - (y * u.uCompress + grad.y * slope * 0.6), 1.0, u.uWaterY - 1.0);
  float srcX = clamp(x + grad.x * slope, 0.0, u.uW);
  float2 base = float2(srcX / u.uW, srcY / u.uH);

  float blx = mix(u.uBlurNear, u.uBlurFar, d) / u.uW;
  float bly = mix(u.uBlurNear, u.uBlurFar, d) / u.uH;
  float3 c = Texture.sample(texSmplr, base).rgb * 0.4;
  c += Texture.sample(texSmplr, base + float2(blx, 0.0)).rgb * 0.15;
  c += Texture.sample(texSmplr, base - float2(blx, 0.0)).rgb * 0.15;
  c += Texture.sample(texSmplr, base + float2(0.0, bly)).rgb * 0.15;
  c += Texture.sample(texSmplr, base - float2(0.0, bly)).rgb * 0.15;

  auto cardAt = [&](float2 uv) {
    return uCards.sample(cardsSmplr, uv);
  };
  float2 q = float2((x + grad.x * slope) / u.uW, 1.0 - (sy + grad.y * slope * 0.6) / u.uH);
  float4 cd = cardAt(q) * 0.4;
  cd += cardAt(q + float2(blx, 0.0)) * 0.15;
  cd += cardAt(q - float2(blx, 0.0)) * 0.15;
  cd += cardAt(q + float2(0.0, bly)) * 0.15;
  cd += cardAt(q - float2(0.0, bly)) * 0.15;
  c = cd.rgb + (1.0 - cd.a) * c; // premultiplied source (GPU-accumulated)

  float ns = mix(u.uNormalNear, u.uNormalFar, d);
  float3 n = normalize(float3(-grad.x * ns, -grad.y * ns, 1.0));
  float3 hv = normalize(normalize(float3(0.15, -0.5, 0.85)) + float3(0.0, 0.0, 1.0));
  float spec = pow(max(dot(n, hv), 0.0), u.uSpecPow) * u.uSpecAmp * (1.0 - 0.6 * d);
  c *= 0.90 + 0.16 * n.z;

  float alpha = mix(u.uOpacNear, u.uOpacFar, d);
  c += float3(0.06) * pow(1.0 - d, 2.5);
  c *= 1.0 - 0.08 * d * d;
  c += float3(spec);
  return float4(c * alpha, alpha);           // premultiplied
}
"#;

pub fn water_uniforms() -> Vec<UniformDesc> {
    let scalars = [
        "uW",
        "uH",
        "uWaterY",
        "uT",
        "uAmpNear",
        "uAmpFar",
        "uCompress",
        "uFreqGrow",
        "uOpacNear",
        "uOpacFar",
        "uNormalNear",
        "uNormalFar",
        "uSpecPow",
        "uSpecAmp",
        "uBlurNear",
        "uBlurFar",
    ];
    let mut u: Vec<UniformDesc> = scalars
        .iter()
        .map(|n| UniformDesc::new(n, UniformType::Float1))
        .collect();
    u.push(UniformDesc {
        name: "uWaves".to_string(),
        uniform_type: UniformType::Float4,
        array_count: 6,
    });
    u
}

pub fn water_images() -> Vec<String> {
    vec!["uCards".to_string()]
}

pub fn load_water_material() -> Material {
    macroquad::material::load_material(
        source(WATER_VERT_GLSL, WATER_FRAG_GLSL, WATER_MSL),
        MaterialParams {
            uniforms: water_uniforms(),
            textures: water_images(),
            pipeline_params: PipelineParams {
                // Reference premultiplied composite: gl.ONE, gl.ONE_MINUS_SRC_ALPHA.
                color_blend: Some(macroquad::miniquad::BlendState::new(
                    macroquad::miniquad::Equation::Add,
                    BlendFactor::One,
                    BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                )),
                ..Default::default()
            },
        },
    )
    .expect("water material: shader must compile")
}

// ---------------------------------------------------------------------------
// Crossfade water material (MEMORY_PERF_PLAN item 2)
// ---------------------------------------------------------------------------
//
// The water program plus the GPU crossfade: a second backdrop sampler
// (`uBackB`, the fade target) and `uMix`; every backdrop sample routes
// through `backAt`, which at `uMix = 0` is exactly the baseline sample
// (`mix(a, b, 0) == a` — verified: captures with the target bound to the
// visible texture AND to the white texture are byte-identical).
//
// Why this is a SEPARATE material instead of a modified baseline: the
// extra sampler/mix changes the fragment program's codegen on llvmpipe
// (software GL) — even a semantically neutral edit (wrapping the
// baseline fetch in a `backAt` helper, no second texture at all) flips
// ~0.3% of water pixels by +1 LSB against the frozen baselines
// (measured 2026-12-21: the helper-only and full-mix variants produce
// the identical diff pattern at uMix = 0, so the artifact is program
// structure — instruction scheduling/contraction — not blend math).
// Non-fade frames therefore draw with the untouched baseline material
// (byte-identical on every backend); the crossfade material runs only
// while a fade is in flight, where its f32 mix replaces the old CPU
// blend (R4: ~2.5 GB of per-frame allocation + upload per channel
// switch at fullscreen bucket 4). The `xfade25/50/75` shot states
// quantify the mix difference: the CPU blend rounded to u8 before the
// water shader sampled it; the GPU mix blends in f32 and quantizes
// once, at the render-target write — ±1 LSB on boundary pixels.

pub const WATER_FRAG_GLSL_XFADE: &str = r#"#version 100
precision highp float;
uniform sampler2D Texture;
uniform sampler2D uCards;      // album-card reflection layer (premultiplied)
uniform sampler2D uBackB;      // crossfade-target backdrop (item 2 GPU mix)
uniform float uW, uH, uWaterY, uT;
uniform vec4 uWaves[6];        // kx, ky, speed, amp (amps sum to 1)
uniform float uAmpNear, uAmpFar;
uniform float uCompress, uFreqGrow;
uniform float uOpacNear, uOpacFar;
uniform float uNormalNear, uNormalFar;
uniform float uSpecPow, uSpecAmp;
uniform float uBlurNear, uBlurFar;
uniform float uMix;            // crossfade mix 0..1 (0 = Texture only)

vec4 cardAt(vec2 uv) { return texture2D(uCards, uv); }

// Backdrop sample mixed A→B (MEMORY_PERF_PLAN item 2): uMix = 0
// reproduces the verbatim port exactly (mix(a, b, 0) == a). The mix
// stays f32 — same as the web shell's globalAlpha crossfade
// (ui/scene.ts) — and quantizes once at the render-target write.
// Measured vs the old CPU blend (xfade25/50/75 gate): ±1 LSB on
// boundary pixels (the CPU blend rounded to u8 per texel BEFORE the
// water math sampled it; pre-quantizing in the shader was tried and
// measured WORSE — ±1 on more pixels, max delta 2 — llvmpipe's
// rounding does not compose that way).
vec4 backAt(vec2 uv) {
  return mix(texture2D(Texture, uv), texture2D(uBackB, uv), uMix);
}

float waveH(vec2 p) {
  float s = 0.0;
  for (int i = 0; i < 6; i++) {
    s += uWaves[i].w * sin(dot(uWaves[i].xy, p) - uWaves[i].z * uT);
  }
  return s;
}

vec2 wcoord(vec2 p, float d) {
  return vec2(p.x * (1.0 + 0.5 * d), p.y * (1.0 + uFreqGrow * d));
}

float waveAt(vec2 p, float d) {
  return waveH(wcoord(p, d));
}

void main() {
  // Production semantics (scene3d.ts): uW/uH are the render-target pixel
  // dimensions, so waves, displacement and the 3–5 px blur are constant
  // in screen px at any window size — exactly like the reference at its
  // canvas size. At rt_scale 1 this is the 480×272 baseline.
  float sy = uH - gl_FragCoord.y;             // px from top edge
  if (sy < uWaterY) {                        // above the waterline: photo
    gl_FragColor = backAt(vec2(gl_FragCoord.x / uW, sy / uH));
    return;
  }
  float y = sy - uWaterY;
  float wh = uH - uWaterY;
  float d = y / wh;                          // 0 at waterline, 1 at bottom
  vec2 p = vec2(gl_FragCoord.x, y);
  float e = 1.0;
  vec2 grad = vec2(
    waveAt(p + vec2(e, 0.0), d) - waveAt(p - vec2(e, 0.0), d),
    waveAt(p + vec2(0.0, e), d) - waveAt(p - vec2(0.0, e), d)
  ) / (2.0 * e);
  float slope = mix(uAmpNear, uAmpFar, d);   // px of image offset per unit slope

  float srcY = clamp(uWaterY - (y * uCompress + grad.y * slope * 0.6), 1.0, uWaterY - 1.0);
  float srcX = clamp(gl_FragCoord.x + grad.x * slope, 0.0, uW);
  vec2 base = vec2(srcX / uW, srcY / uH);

  float blx = mix(uBlurNear, uBlurFar, d) / uW;
  float bly = mix(uBlurNear, uBlurFar, d) / uH;
  vec3 c = backAt(base).rgb * 0.4;
  c += backAt(base + vec2(blx, 0.0)).rgb * 0.15;
  c += backAt(base - vec2(blx, 0.0)).rgb * 0.15;
  c += backAt(base + vec2(0.0, bly)).rgb * 0.15;
  c += backAt(base - vec2(0.0, bly)).rgb * 0.15;

  vec2 q = vec2((gl_FragCoord.x + grad.x * slope) / uW, 1.0 - (sy + grad.y * slope * 0.6) / uH);
  vec4 cd = cardAt(q) * 0.4;
  cd += cardAt(q + vec2(blx, 0.0)) * 0.15;
  cd += cardAt(q - vec2(blx, 0.0)) * 0.15;
  cd += cardAt(q + vec2(0.0, bly)) * 0.15;
  cd += cardAt(q - vec2(0.0, bly)) * 0.15;
  c = cd.rgb + (1.0 - cd.a) * c; // premultiplied source (GPU-accumulated)

  float ns = mix(uNormalNear, uNormalFar, d);
  vec3 n = normalize(vec3(-grad.x * ns, -grad.y * ns, 1.0));
  vec3 hv = normalize(normalize(vec3(0.15, -0.5, 0.85)) + vec3(0.0, 0.0, 1.0));
  float spec = pow(max(dot(n, hv), 0.0), uSpecPow) * uSpecAmp * (1.0 - 0.6 * d);
  c *= 0.90 + 0.16 * n.z;                    // gentle crest/trough shading

  float alpha = mix(uOpacNear, uOpacFar, d);
  c += vec3(0.06) * pow(1.0 - d, 2.5);       // faint sheen near the waterline
  c *= 1.0 - 0.08 * d * d;                   // barely deepen toward the bottom
  c += vec3(spec);
  gl_FragColor = vec4(c * alpha, alpha);     // premultiplied
}
"#;

pub const WATER_MSL_XFADE: &str = r#"#include <metal_stdlib>
using namespace metal;

struct Uniforms {
  float4x4 Projection;                    // @0   (macroquad packing order)
  float4x4 Model;                         // @64
  float4 _Time;                           // @128
  float uW, uH, uWaterY, uT;              // @144
  float uAmpNear, uAmpFar, uCompress, uFreqGrow;               // @160
  float uOpacNear, uOpacFar, uNormalNear, uNormalFar;          // @176
  float uSpecPow, uSpecAmp, uBlurNear, uBlurFar;               // @192
  float4 uWaves[6];                       // @208 (16-byte aligned)
  float uMix;                             // @304 (trailing scalar: macroquad
                                          //  packs tightly, so the aligned
                                          //  float4 array must stay ahead)
};

struct Vertex {
  float3 position [[attribute(0)]];
  float2 texcoord [[attribute(1)]];
};

struct RasterizerData {
  float4 position [[position]];
};

vertex RasterizerData vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  RasterizerData out;
  out.position = u.Projection * u.Model * float4(v.position, 1.0);
  return out;
}

float waveH(float2 p, constant Uniforms& u) {
  float s = 0.0;
  for (int i = 0; i < 6; i++) {
    float4 w = u.uWaves[i];
    s += w.w * sin(dot(w.xy, p) - w.z * u.uT);
  }
  return s;
}

float2 wcoord(float2 p, float d, constant Uniforms& u) {
  return float2(p.x * (1.0 + 0.5 * d), p.y * (1.0 + u.uFreqGrow * d));
}

float waveAt(float2 p, float d, constant Uniforms& u) {
  return waveH(wcoord(p, d, u), u);
}

fragment float4 fragmentShader(
    RasterizerData in [[stage_in]],
    constant Uniforms& u [[buffer(0)]],
    texture2d<float> Texture [[texture(0)]],
    texture2d<float> uCards [[texture(2)]],
    texture2d<float> uBackB [[texture(3)]],
    sampler texSmplr [[sampler(0)]],
    sampler cardsSmplr [[sampler(2)]],
    sampler backBSmplr [[sampler(3)]])
{
  // Metal's fragment position is top-origin: sy is px from the top edge
  // (GLSL equivalent: uH - gl_FragCoord.y). uW/uH are the render-target
  // pixel dimensions (production scene3d.ts semantics).
  float x = in.position.x;
  float sy = in.position.y;
  // Backdrop sample mixed A→B (MEMORY_PERF_PLAN item 2): uMix = 0
  // reproduces the verbatim port exactly (mix(a, b, 0) == a). The mix
  // stays f32 (web-shell parity: ui/scene.ts globalAlpha crossfade)
  // and quantizes once at the render-target write.
  auto backAt = [&](float2 uv) {
    return mix(Texture.sample(texSmplr, uv), uBackB.sample(backBSmplr, uv), u.uMix);
  };
  if (sy < u.uWaterY) {                      // above the waterline: photo
    return backAt(float2(x / u.uW, sy / u.uH));
  }
  float y = sy - u.uWaterY;
  float wh = u.uH - u.uWaterY;
  float d = y / wh;
  float2 p = float2(x, y);
  float e = 1.0;
  float2 grad = float2(
    waveAt(p + float2(e, 0.0), d, u) - waveAt(p - float2(e, 0.0), d, u),
    waveAt(p + float2(0.0, e), d, u) - waveAt(p - float2(0.0, e), d, u)
  ) / (2.0 * e);
  float slope = mix(u.uAmpNear, u.uAmpFar, d);

  float srcY = clamp(u.uWaterY - (y * u.uCompress + grad.y * slope * 0.6), 1.0, u.uWaterY - 1.0);
  float srcX = clamp(x + grad.x * slope, 0.0, u.uW);
  float2 base = float2(srcX / u.uW, srcY / u.uH);

  float blx = mix(u.uBlurNear, u.uBlurFar, d) / u.uW;
  float bly = mix(u.uBlurNear, u.uBlurFar, d) / u.uH;
  float3 c = backAt(base).rgb * 0.4;
  c += backAt(base + float2(blx, 0.0)).rgb * 0.15;
  c += backAt(base - float2(blx, 0.0)).rgb * 0.15;
  c += backAt(base + float2(0.0, bly)).rgb * 0.15;
  c += backAt(base - float2(0.0, bly)).rgb * 0.15;

  auto cardAt = [&](float2 uv) {
    return uCards.sample(cardsSmplr, uv);
  };
  float2 q = float2((x + grad.x * slope) / u.uW, 1.0 - (sy + grad.y * slope * 0.6) / u.uH);
  float4 cd = cardAt(q) * 0.4;
  cd += cardAt(q + float2(blx, 0.0)) * 0.15;
  cd += cardAt(q - float2(blx, 0.0)) * 0.15;
  cd += cardAt(q + float2(0.0, bly)) * 0.15;
  cd += cardAt(q - float2(0.0, bly)) * 0.15;
  c = cd.rgb + (1.0 - cd.a) * c; // premultiplied source (GPU-accumulated)

  float ns = mix(u.uNormalNear, u.uNormalFar, d);
  float3 n = normalize(float3(-grad.x * ns, -grad.y * ns, 1.0));
  float3 hv = normalize(normalize(float3(0.15, -0.5, 0.85)) + float3(0.0, 0.0, 1.0));
  float spec = pow(max(dot(n, hv), 0.0), u.uSpecPow) * u.uSpecAmp * (1.0 - 0.6 * d);
  c *= 0.90 + 0.16 * n.z;

  float alpha = mix(u.uOpacNear, u.uOpacFar, d);
  c += float3(0.06) * pow(1.0 - d, 2.5);
  c *= 1.0 - 0.08 * d * d;
  c += float3(spec);
  return float4(c * alpha, alpha);           // premultiplied
}
"#;

pub fn water_uniforms_xfade() -> Vec<UniformDesc> {
    let mut u = water_uniforms();
    // Crossfade mix (item 2). LAST on purpose: macroquad packs uniforms
    // tightly (no alignment padding — see `make_pipeline`), so the
    // 16-byte-aligned float4 wave array must stay ahead of this trailing
    // scalar (MSL @208 / @304).
    u.push(UniformDesc::new("uMix", UniformType::Float1));
    u
}

pub fn water_images_xfade() -> Vec<String> {
    vec!["uCards".to_string(), "uBackB".to_string()]
}

pub fn load_water_material_xfade() -> Material {
    macroquad::material::load_material(
        source(WATER_VERT_GLSL, WATER_FRAG_GLSL_XFADE, WATER_MSL_XFADE),
        MaterialParams {
            uniforms: water_uniforms_xfade(),
            textures: water_images_xfade(),
            pipeline_params: PipelineParams {
                // Reference premultiplied composite: gl.ONE, gl.ONE_MINUS_SRC_ALPHA.
                color_blend: Some(macroquad::miniquad::BlendState::new(
                    macroquad::miniquad::Equation::Add,
                    BlendFactor::One,
                    BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                )),
                ..Default::default()
            },
        },
    )
    .expect("water crossfade material: shader must compile")
}

// ---------------------------------------------------------------------------
// Card material (cards, shadows, reflection clones)
// ---------------------------------------------------------------------------

pub const CARD_VERT_GLSL: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
uniform mat4 Model;
uniform mat4 Projection;
varying vec2 uv;
varying float alpha;
void main() {
  gl_Position = Projection * Model * vec4(position, 1.0);
  uv = texcoord;
  alpha = color0.a / 255.0; // color0 arrives as raw bytes (macroquad convention)
}
"#;

pub const CARD_FRAG_GLSL: &str = r#"#version 100
precision mediump float;
varying vec2 uv;
varying float alpha;
uniform sampler2D Texture;
void main() {
  vec4 t = texture2D(Texture, uv);
  gl_FragColor = vec4(t.rgb, t.a * alpha); // straight alpha
}
"#;

pub const CARD_MSL: &str = r#"#include <metal_stdlib>
using namespace metal;

struct Uniforms {
  float4x4 Projection;   // @0
  float4x4 Model;        // @64
  float4 _Time;          // @128
};

struct Vertex {
  float3 position [[attribute(0)]];
  float2 texcoord [[attribute(1)]];
  float4 color0 [[attribute(2)]];
};

struct RasterizerData {
  float4 position [[position]];
  float2 uv [[user(locn0)]];
  float alpha [[user(locn1)]];
};

vertex RasterizerData vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  RasterizerData out;
  out.position = u.Projection * u.Model * float4(v.position, 1.0);
  out.uv = v.texcoord;
  out.alpha = v.color0.a / 255.0; // raw bytes (macroquad convention)
  return out;
}

fragment float4 fragmentShader(
    RasterizerData in [[stage_in]],
    constant Uniforms& u [[buffer(0)]],
    texture2d<float> Texture [[texture(0)]],
    sampler texSmplr [[sampler(0)]])
{
  float4 t = Texture.sample(texSmplr, in.uv);
  return float4(t.rgb, t.a * in.alpha);     // straight alpha
}
"#;

pub fn load_card_material() -> Material {
    macroquad::material::load_material(
        source(CARD_VERT_GLSL, CARD_FRAG_GLSL, CARD_MSL),
        MaterialParams {
            uniforms: vec![],
            textures: vec![],
            pipeline_params: PipelineParams {
                // three.js MeshBasicMaterial NormalBlending equivalent.
                color_blend: Some(macroquad::miniquad::BlendState::new(
                    macroquad::miniquad::Equation::Add,
                    BlendFactor::Value(BlendValue::SourceAlpha),
                    BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                )),
                ..Default::default()
            },
        },
    )
    .expect("card material: shader must compile")
}

// ---------------------------------------------------------------------------
// Tile material (channel grid cards: photo + rounded corners + border,
// plus the bottom-row floor reflection mode)
// ---------------------------------------------------------------------------

pub const TILE_VERT_GLSL: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
uniform mat4 Model;
uniform mat4 Projection;
varying vec2 uv;
varying float alpha;
void main() {
  gl_Position = Projection * Model * vec4(position, 1.0);
  uv = texcoord;
  alpha = color0.a / 255.0;
}
"#;

/// Rounded-rect SDF (corners `tileRadius`, styles.css `border-radius:
/// inherit`), photo, and the 2px light border (`.tile img`
/// `border: 2px solid rgba(255,255,255,.7)`; selected `tileBorder`
/// #FFFFFF). CSS border/shadow px are fixed in *window* px, so the
/// renderer passes `BORDER_W / rt_scale` (render::fixed_px) and the AA
/// band scales with it (`0.75·W … 1.25·W` — identical to the old fixed
/// ±0.5 px band at the 2 px baseline, bit-for-bit at rt_scale 1) so the
/// line stays crisp at any window size. Reflection mode reproduces
/// `.tile-reflect`: the image is flipped, opacity 0.28, mask 0.5 → 0
/// over 70% of the height.
pub const TILE_FRAG_GLSL: &str = r#"#version 100
precision mediump float;
varying vec2 uv;
varying float alpha;
uniform sampler2D Texture;
uniform vec2 uCardSize;      // quad size in logical px
uniform float uRadius;       // corner radius, px (scaled with the quad)
uniform float uBorderW;      // border width, logical px (CSS fixed px ÷ rt_scale)
uniform float uBorderA;      // border alpha (0.7 unselected, 1.0 selected)
uniform float uReflect;      // 1.0 = floor-reflection mode
uniform float uReflA;        // reflection base opacity
uniform float uReflMaskTop;  // mask alpha at the card edge (0.5)
uniform float uReflMaskEnd;  // mask reaches 0 at this fraction (0.7)
void main() {
  vec2 p = (uv - 0.5) * uCardSize;
  vec2 q = abs(p) - (uCardSize * 0.5 - uRadius);
  float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - uRadius;
  float mask = 1.0 - smoothstep(-0.5, 0.5, d);
  if (mask <= 0.0) { discard; }
  vec2 tuv = uv;
  float a = alpha;
  if (uReflect > 0.5) {
    // uv.y = 0 at the edge adjacent to the card (see refl quad build).
    a *= uReflA * mix(uReflMaskTop, 0.0, smoothstep(0.0, uReflMaskEnd, uv.y));
    tuv.y = 1.0 - uv.y;
  }
  vec3 c = texture2D(Texture, tuv).rgb;
  // AA band = ±25% of the border width: identical to the old fixed
  // ±0.5 px band at the 2 px baseline (rt_scale 1, bit-for-bit), and it
  // keeps the line crisp (≈1 RT px transition) when the renderer narrows
  // the border to a fixed window-pixel width on large windows.
  float border = 1.0 - smoothstep(uBorderW * 0.75, uBorderW * 1.25, -d);
  c = mix(c, vec3(1.0), border * uBorderA);
  gl_FragColor = vec4(c, a * mask);
}
"#;

pub const TILE_MSL: &str = r#"#include <metal_stdlib>
using namespace metal;

struct Uniforms {
  float4x4 Projection;                    // @0   (macroquad packing order)
  float4x4 Model;                         // @64
  float4 _Time;                           // @128
  float2 uCardSize;                       // @144
  float uRadius, uBorderW, uBorderA;      // @152
  float uReflect, uReflA;                 // @164
  float uReflMaskTop, uReflMaskEnd;       // @172
};

struct Vertex {
  float3 position [[attribute(0)]];
  float2 texcoord [[attribute(1)]];
  float4 color0 [[attribute(2)]];
};

struct RasterizerData {
  float4 position [[position]];
  float2 uv [[user(locn0)]];
  float alpha [[user(locn1)]];
};

vertex RasterizerData vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  RasterizerData out;
  out.position = u.Projection * u.Model * float4(v.position, 1.0);
  out.uv = v.texcoord;
  out.alpha = v.color0.a / 255.0;
  return out;
}

fragment float4 fragmentShader(
    RasterizerData in [[stage_in]],
    constant Uniforms& u [[buffer(0)]],
    texture2d<float> Texture [[texture(0)]],
    sampler texSmplr [[sampler(0)]])
{
  float2 p = (in.uv - 0.5) * u.uCardSize;
  float2 q = abs(p) - (u.uCardSize * 0.5 - u.uRadius);
  float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - u.uRadius;
  float mask = 1.0 - smoothstep(-0.5, 0.5, d);
  if (mask <= 0.0) { discard; }
  float2 tuv = in.uv;
  float a = in.alpha;
  if (u.uReflect > 0.5) {
    a *= u.uReflA * mix(u.uReflMaskTop, 0.0, smoothstep(0.0, u.uReflMaskEnd, in.uv.y));
    tuv.y = 1.0 - in.uv.y;
  }
  float3 c = Texture.sample(texSmplr, tuv).rgb;
  // AA band = ±25% of the border width (GLSL parity — see TILE_FRAG_GLSL):
  // identical to the old fixed ±0.5 px band at the 2 px baseline.
  float border = 1.0 - smoothstep(u.uBorderW * 0.75, u.uBorderW * 1.25, -d);
  c = mix(c, float3(1.0), border * u.uBorderA);
  return float4(c, a * mask);
}
"#;

pub fn tile_uniforms() -> Vec<UniformDesc> {
    vec![
        UniformDesc::new("uCardSize", UniformType::Float2),
        UniformDesc::new("uRadius", UniformType::Float1),
        UniformDesc::new("uBorderW", UniformType::Float1),
        UniformDesc::new("uBorderA", UniformType::Float1),
        UniformDesc::new("uReflect", UniformType::Float1),
        UniformDesc::new("uReflA", UniformType::Float1),
        UniformDesc::new("uReflMaskTop", UniformType::Float1),
        UniformDesc::new("uReflMaskEnd", UniformType::Float1),
    ]
}

pub fn load_tile_material() -> Material {
    macroquad::material::load_material(
        source(TILE_VERT_GLSL, TILE_FRAG_GLSL, TILE_MSL),
        MaterialParams {
            uniforms: tile_uniforms(),
            textures: vec![],
            pipeline_params: PipelineParams {
                color_blend: Some(macroquad::miniquad::BlendState::new(
                    macroquad::miniquad::Equation::Add,
                    BlendFactor::Value(BlendValue::SourceAlpha),
                    BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                )),
                ..Default::default()
            },
        },
    )
    .expect("tile material: shader must compile")
}

// ---------------------------------------------------------------------------
// Glow material (tile box-shadow approximation, drawn behind the tile)
// ---------------------------------------------------------------------------

pub const GLOW_VERT_GLSL: &str = TILE_VERT_GLSL;

/// Box-shadow approximation: `0 0 B S rgba(255,255,255,A)` as a falloff
/// from the card's rounded-rect edge — full alpha inside the spread
/// distance, fading to 0 across the blur radius (a smoothstep stand-in
/// for the Gaussian; documented PoC approximation).
pub const GLOW_FRAG_GLSL: &str = r#"#version 100
precision mediump float;
varying vec2 uv;
varying float alpha;
uniform vec2 uCardSize;   // the CARD size in px
uniform vec2 uQuadSize;   // the (larger) glow quad size in px
uniform float uRadius;    // card corner radius, px
uniform float uSpread;    // shadow spread, px
uniform float uBlur;      // shadow blur radius, px
uniform float uColorA;    // shadow color alpha
void main() {
  vec2 p = (uv - 0.5) * uQuadSize;
  vec2 q = abs(p) - (uCardSize * 0.5 - uRadius);
  float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - uRadius;
  // CSS box-shadow = the shape expanded by `spread`, then blurred with
  // radius `blur`: a Gaussian EDGE, so the intensity is the blurred step
  // response centred on the spread offset (sigma = blur/2), not a plateau
  // (measured against Chromium, see glow_alpha).
  float t = (d - uSpread) / (max(uBlur, 0.001) * 0.5);
  float a = uColorA / (1.0 + exp(2.2 * t)) * alpha;
  if (a <= 0.003) { discard; }
  gl_FragColor = vec4(1.0, 1.0, 1.0, a);
}
"#;

pub const GLOW_MSL: &str = r#"#include <metal_stdlib>
using namespace metal;

struct Uniforms {
  float4x4 Projection;                    // @0
  float4x4 Model;                         // @64
  float4 _Time;                           // @128
  float2 uCardSize;                       // @144
  float2 uQuadSize;                       // @152
  float uRadius, uSpread, uBlur;          // @168
  float uColorA;                          // @180
};

struct Vertex {
  float3 position [[attribute(0)]];
  float2 texcoord [[attribute(1)]];
  float4 color0 [[attribute(2)]];
};

struct RasterizerData {
  float4 position [[position]];
  float2 uv [[user(locn0)]];
  float alpha [[user(locn1)]];
};

vertex RasterizerData vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  RasterizerData out;
  out.position = u.Projection * u.Model * float4(v.position, 1.0);
  out.uv = v.texcoord;
  out.alpha = v.color0.a / 255.0;
  return out;
}

fragment float4 fragmentShader(RasterizerData in [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  float2 p = (in.uv - 0.5) * u.uQuadSize;
  float2 q = abs(p) - (u.uCardSize * 0.5 - u.uRadius);
  float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - u.uRadius;
  float t = (d - u.uSpread) / (max(u.uBlur, 0.001) * 0.5);
  float a = u.uColorA / (1.0 + exp(2.2 * t)) * in.alpha;
  if (a <= 0.003) { discard; }
  return float4(1.0, 1.0, 1.0, a);
}
"#;

/// CPU mirror of the glow fragment decay, used by the calibration test.
///
/// CSS `box-shadow: 0 0 <blur>px <spread>px <color>` blurs the shape
/// expanded by `spread`, so the intensity across the edge is a Gaussian
/// step response centred on `spread` with sigma = blur/2 — NOT a plateau
/// out to `spread`. The logistic `1/(1+e^(2.2t))` approximates the
/// 0.5·erfc step response to within ~2% (GLSL ES 1.0 has no erfc).
// Calibration-test-only mirror (the renderer draws the GLSL path): the bin
// target would otherwise flag it as dead code.
#[allow(dead_code)]
pub fn glow_alpha(d: f32, spread: f32, blur: f32, color_a: f32) -> f32 {
    let t = (d - spread) / (blur.max(0.001) * 0.5);
    color_a / (1.0 + (2.2 * t).exp())
}

pub fn glow_uniforms() -> Vec<UniformDesc> {
    vec![
        UniformDesc::new("uCardSize", UniformType::Float2),
        UniformDesc::new("uQuadSize", UniformType::Float2),
        UniformDesc::new("uRadius", UniformType::Float1),
        UniformDesc::new("uSpread", UniformType::Float1),
        UniformDesc::new("uBlur", UniformType::Float1),
        UniformDesc::new("uColorA", UniformType::Float1),
    ]
}

pub fn load_glow_material() -> Material {
    macroquad::material::load_material(
        source(GLOW_VERT_GLSL, GLOW_FRAG_GLSL, GLOW_MSL),
        MaterialParams {
            uniforms: glow_uniforms(),
            textures: vec![],
            pipeline_params: PipelineParams {
                color_blend: Some(macroquad::miniquad::BlendState::new(
                    macroquad::miniquad::Equation::Add,
                    BlendFactor::Value(BlendValue::SourceAlpha),
                    BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                )),
                ..Default::default()
            },
        },
    )
    .expect("glow material: shader must compile")
}

// ---------------------------------------------------------------------------
// Scrim material (dark layer between now-playing and the grid)
// ---------------------------------------------------------------------------

/// Minimal NDC vertex shader with a `uv` varying (scrim and blit passes;
/// the water vertex shader has no varyings and the tile vertex shader
/// carries vertex color).
pub const UV_VERT_GLSL: &str = r#"#version 100
precision highp float;
attribute vec3 position;
attribute vec2 texcoord;
uniform mat4 Model;
uniform mat4 Projection;
varying vec2 uv;
void main() {
  gl_Position = Projection * Model * vec4(position, 1.0);
  uv = texcoord;
}
"#;

pub const SCRIM_FRAG_GLSL: &str = r#"#version 100
precision mediump float;
uniform vec4 uColor;    // rgba: grid scrim (black · carousel.scrim) or
                        // menu scrim/panel (token rgb · fadein alpha)
void main() { gl_FragColor = uColor; }
"#;

pub const SCRIM_MSL: &str = r#"#include <metal_stdlib>
using namespace metal;

struct Uniforms {
  float4x4 Projection;   // @0
  float4x4 Model;        // @64
  float4 _Time;          // @128
  float4 uColor;         // @144
};

struct Vertex {
  float3 position [[attribute(0)]];
  float2 texcoord [[attribute(1)]];
};

struct RasterizerData {
  float4 position [[position]];
};

vertex RasterizerData vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  RasterizerData out;
  out.position = u.Projection * u.Model * float4(v.position, 1.0);
  return out;
}

fragment float4 fragmentShader(RasterizerData in [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  return u.uColor;
}
"#;

pub fn scrim_uniforms() -> Vec<UniformDesc> {
    vec![UniformDesc::new("uColor", UniformType::Float4)]
}

pub fn load_scrim_material() -> Material {
    macroquad::material::load_material(
        source(UV_VERT_GLSL, SCRIM_FRAG_GLSL, SCRIM_MSL),
        MaterialParams {
            uniforms: scrim_uniforms(),
            textures: vec![],
            pipeline_params: PipelineParams {
                color_blend: Some(macroquad::miniquad::BlendState::new(
                    macroquad::miniquad::Equation::Add,
                    BlendFactor::Value(BlendValue::SourceAlpha),
                    BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                )),
                ..Default::default()
            },
        },
    )
    .expect("scrim material: shader must compile")
}

// ---------------------------------------------------------------------------
// Splash material (startup splash backdrop, UI_SPEC §10)
// ---------------------------------------------------------------------------
//
// The R-8 PPSSPP and product-owner captures show a hue-cycling, diagonal
// color field, layered light-trail ribbons, a travelling crest flare and
// diffuse specks. Everything here is procedural and clean-room. Premultiplied
// composite, same as the water material.

pub const SPLASH_FRAG_GLSL: &str = r#"#version 100
precision highp float;
varying vec2 uv;
uniform float uTime;    // seconds since splash start
uniform float uHue;     // 0..1 hue-wheel phase
uniform float uFade;    // 0..1 global alpha (fade-in / fade-out)
uniform float uWaveY;   // ribbon band centre, fraction from top
uniform float uWaveAmp; // ribbon amplitude, fraction of height
uniform float uWaveSpeed; // ribbon phase speed (rad/s base)
uniform float uCrest;   // crest flare x position, 0..1
uniform float uFlip;    // Metal v-origin compensation (1 on Metal, 0 on GL)

vec3 hue2rgb(float h) {
  // Standard hue wheel: 0=red, 1/3=green, 2/3=blue (calibrated against
  // the R-8 frames: hue 0.41..0.51 must read green→teal).
  float r = abs(h * 6.0 - 3.0) - 1.0;
  float g = 2.0 - abs(h * 6.0 - 2.0);
  float b = 2.0 - abs(h * 6.0 - 4.0);
  return clamp(vec3(r, g, b), 0.0, 1.0);
}
float hash21(vec2 p) {
  p = fract(p * vec2(234.34, 435.345));
  p += dot(p, p + 34.23);
  return fract(p.x * p.y);
}
void main() {
  float v = mix(uv.y, 1.0 - uv.y, uFlip);
  float y = 1.0 - v;    // fraction from top, backend-independent
  float x = uv.x;

  // The color field runs diagonally: dark at the upper-left, bright toward
  // the lower-right, with the hue changing across both axes.
  float hue = fract(uHue + x * 0.055 - y * 0.025);
  vec3 tint = hue2rgb(hue);
  float diagonal = clamp(0.65 * x + 0.35 * y, 0.0, 1.0);
  float glow = exp(-pow((x - 0.82) / 0.62, 2.0)
                 - pow((y - 0.55) / 0.72, 2.0));
  float lum = 0.06 + 0.35 * diagonal + 0.36 * glow;
  vec3 col = tint * lum;
  col = mix(col, vec3(0.76, 0.86, 1.0) * lum, glow * 0.14);

  // Wave ribbons: envelope and hump anchored at the crest (R-8: the
  // strands concentrate mid-screen and the hump rises under the flare,
  // edges near-flat), thin sharp light trails.
  float wy = 1.0 - uWaveY;
  float env = 0.22 + 0.78 * exp(-pow((x - uCrest) / 0.40, 2.0));
  float hump = 0.05 * exp(-pow((x - uCrest) / 0.12, 2.0));
  float rib = 0.0;
  for (int k = 0; k < 5; k++) {
    float fk = float(k);
    float ph = uTime * uWaveSpeed * (0.8 + 0.28 * fk) + fk * 1.35;
    float yc = wy + hump + (fk - 2.0) * 0.012
           + uWaveAmp * env * (0.7 * sin(x * 6.3 + ph)
                             + 0.25 * sin(x * 11.0 - ph * 1.37));
    float d = y - yc;
    float sig = 0.003 + 0.001 * fk;
    float core = exp(-d * d / (2.0 * sig * sig));
    float halo = exp(-d * d / 0.0025);
    rib += core * (0.34 - 0.035 * fk) + halo * (0.08 - 0.01 * fk);
  }
  col += vec3(0.82, 0.92, 1.0) * rib * 0.92;

  // Crest flare: compact bright core + narrow streak, riding ribbon 1
  // (same phase) so it sits on the hump apex like the reference.
  float ph1 = uTime * uWaveSpeed * 1.5 + 2.1;
  float cy = wy + 0.05
           + uWaveAmp * (0.6 * sin(uCrest * 6.3 + ph1)
                       + 0.4 * sin(uCrest * 11.0 - ph1 * 1.37));
  vec2 dv = vec2(x - uCrest, y - cy);
  col += vec3(1.0, 0.98, 0.90) * exp(-dot(dv, dv) / 0.0025);
  col += vec3(1.0, 0.97, 0.88)
       * exp(-pow((y - cy) / 0.006, 2.0))
       * exp(-pow((x - uCrest) / 0.18, 2.0)) * 0.34;

  // Diffuse, softly twinkling light specks across the color field.
  vec2 cell = vec2(x, y) * vec2(20.0, 12.0);
  vec2 id = floor(cell);
  vec2 c = fract(cell) - 0.5;
  float h = hash21(id);
  float speck = exp(-dot(c, c) / 0.018) * step(0.91, h);
  col += vec3(0.82, 0.91, 1.0) * speck
       * (0.035 + 0.025 * sin(uTime * 1.7 + h * 40.0));

  col *= uFade;
  gl_FragColor = vec4(col, uFade);
}
"#;

pub const SPLASH_MSL: &str = r#"#include <metal_stdlib>
using namespace metal;

struct Uniforms {
  float4x4 Projection; // @0
  float4x4 Model;      // @64
  float4 _Time;        // @128
  float uTime;         // @144
  float uHue;          // @148
  float uFade;         // @152
  float uWaveY;        // @156
  float uWaveAmp;      // @160
  float uWaveSpeed;    // @164
  float uCrest;        // @168
  float uFlip;         // @172
};

struct Vertex {
  float3 position [[attribute(0)]];
  float2 texcoord [[attribute(1)]];
};

struct RasterizerData {
  float4 position [[position]];
  float2 uv [[user(locn0)]];
};

vertex RasterizerData vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  RasterizerData out;
  out.position = u.Projection * u.Model * float4(v.position, 1.0);
  out.uv = v.texcoord;
  return out;
}

static float3 hue2rgb(float h) {
  // Standard hue wheel (mirrors the GLSL version; calibrated against
  // the R-8 frames: hue 0.41..0.51 must read green→teal).
  float r = abs(h * 6.0 - 3.0) - 1.0;
  float g = 2.0 - abs(h * 6.0 - 2.0);
  float b = 2.0 - abs(h * 6.0 - 4.0);
  return clamp(float3(r, g, b), 0.0, 1.0);
}

static float hash21(float2 p) {
  p = fract(p * float2(234.34, 435.345));
  p += dot(p, p + 34.23);
  return fract(p.x * p.y);
}

fragment float4 fragmentShader(RasterizerData in [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  float v = mix(in.uv.y, 1.0 - in.uv.y, u.uFlip);
  float y = 1.0 - v;
  float x = in.uv.x;

  float hue = fract(u.uHue + x * 0.055 - y * 0.025);
  float3 tint = hue2rgb(hue);
  float diagonal = clamp(0.65 * x + 0.35 * y, 0.0, 1.0);
  float glow = exp(-pow((x - 0.82) / 0.62, 2.0)
                 - pow((y - 0.55) / 0.72, 2.0));
  float lum = 0.06 + 0.35 * diagonal + 0.36 * glow;
  float3 col = tint * lum;
  col = mix(col, float3(0.76, 0.86, 1.0) * lum, glow * 0.14);

  float wy = 1.0 - u.uWaveY;
  float env = 0.22 + 0.78 * exp(-pow((x - u.uCrest) / 0.40, 2.0));
  float hump = 0.05 * exp(-pow((x - u.uCrest) / 0.12, 2.0));
  float rib = 0.0;
  for (int k = 0; k < 5; k++) {
    float fk = float(k);
    float ph = u.uTime * u.uWaveSpeed * (0.8 + 0.28 * fk) + fk * 1.35;
    float yc = wy + hump + (fk - 2.0) * 0.012
           + u.uWaveAmp * env * (0.7 * sin(x * 6.3 + ph)
                               + 0.25 * sin(x * 11.0 - ph * 1.37));
    float d = y - yc;
    float sig = 0.003 + 0.001 * fk;
    float core = exp(-d * d / (2.0 * sig * sig));
    float halo = exp(-d * d / 0.0025);
    rib += core * (0.34 - 0.035 * fk) + halo * (0.08 - 0.01 * fk);
  }
  col += float3(0.82, 0.92, 1.0) * rib * 0.92;

  float ph1 = u.uTime * u.uWaveSpeed * 1.5 + 2.1;
  float cy = wy + 0.05
           + u.uWaveAmp * (0.6 * sin(u.uCrest * 6.3 + ph1)
                         + 0.4 * sin(u.uCrest * 11.0 - ph1 * 1.37));
  float2 dv = float2(x - u.uCrest, y - cy);
  col += float3(1.0, 0.98, 0.90) * exp(-dot(dv, dv) / 0.0025);
  col += float3(1.0, 0.97, 0.88)
       * exp(-pow((y - cy) / 0.006, 2.0))
       * exp(-pow((x - u.uCrest) / 0.18, 2.0)) * 0.34;

  float2 cell = float2(x, y) * float2(20.0, 12.0);
  float2 id = floor(cell);
  float2 c = fract(cell) - 0.5;
  float h = hash21(id);
  float speck = exp(-dot(c, c) / 0.018) * step(0.91, h);
  col += float3(0.82, 0.91, 1.0) * speck
       * (0.035 + 0.025 * sin(u.uTime * 1.7 + h * 40.0));

  col *= u.uFade;
  return float4(col, u.uFade);
}
"#;

pub fn splash_uniforms() -> Vec<UniformDesc> {
    [
        "uTime",
        "uHue",
        "uFade",
        "uWaveY",
        "uWaveAmp",
        "uWaveSpeed",
        "uCrest",
        "uFlip",
    ]
    .iter()
    .map(|n| UniformDesc::new(n, UniformType::Float1))
    .collect()
}

pub fn load_splash_material() -> Material {
    macroquad::material::load_material(
        source(UV_VERT_GLSL, SPLASH_FRAG_GLSL, SPLASH_MSL),
        MaterialParams {
            uniforms: splash_uniforms(),
            textures: vec![],
            pipeline_params: PipelineParams {
                // Premultiplied composite, same as the water material.
                color_blend: Some(macroquad::miniquad::BlendState::new(
                    macroquad::miniquad::Equation::Add,
                    BlendFactor::One,
                    BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                )),
                ..Default::default()
            },
        },
    )
    .expect("splash material: shader must compile")
}

// ---------------------------------------------------------------------------
// Blit material (scene render target → window, letterboxed)
// ---------------------------------------------------------------------------

pub const BLIT_VERT_GLSL: &str = UV_VERT_GLSL;

/// Samples the 480×272 scene render target across the viewport rect.
/// `uFlipY` compensates the framebuffer orientation difference: GL stores
/// render-target row 0 at the bottom (v=0 = bottom), Metal at the top
/// (v=0 = top), so the flip flag is 0.0 on GL, 1.0 on Metal. The scene
/// cameras themselves are NOT flipped (unlike the reflection RT, whose
/// consumer shader samples with a fixed GL-oriented convention).
pub const BLIT_FRAG_GLSL: &str = r#"#version 100
precision highp float;
varying vec2 uv;
uniform sampler2D Texture;
uniform float uFlipY;
void main() {
  float v = mix(uv.y, 1.0 - uv.y, uFlipY);
  gl_FragColor = texture2D(Texture, vec2(uv.x, v));
}
"#;

pub const BLIT_MSL: &str = r#"#include <metal_stdlib>
using namespace metal;

struct Uniforms {
  float4x4 Projection;   // @0
  float4x4 Model;        // @64
  float4 _Time;          // @128
  float uFlipY;          // @144
};

struct Vertex {
  float3 position [[attribute(0)]];
  float2 texcoord [[attribute(1)]];
};

struct RasterizerData {
  float4 position [[position]];
  float2 uv [[user(locn0)]];
};

vertex RasterizerData vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  RasterizerData out;
  out.position = u.Projection * u.Model * float4(v.position, 1.0);
  out.uv = v.texcoord;
  return out;
}

fragment float4 fragmentShader(
    RasterizerData in [[stage_in]],
    constant Uniforms& u [[buffer(0)]],
    texture2d<float> Texture [[texture(0)]],
    sampler texSmplr [[sampler(0)]])
{
  float v = mix(in.uv.y, 1.0 - in.uv.y, u.uFlipY);
  return Texture.sample(texSmplr, float2(in.uv.x, v));
}
"#;

pub fn blit_uniforms() -> Vec<UniformDesc> {
    vec![UniformDesc::new("uFlipY", UniformType::Float1)]
}

pub fn load_blit_material() -> Material {
    macroquad::material::load_material(
        source(BLIT_VERT_GLSL, BLIT_FRAG_GLSL, BLIT_MSL),
        MaterialParams {
            uniforms: blit_uniforms(),
            textures: vec![],
            pipeline_params: PipelineParams {
                // Opaque copy over the (black-cleared) window.
                color_blend: Some(macroquad::miniquad::BlendState::new(
                    macroquad::miniquad::Equation::Add,
                    BlendFactor::One,
                    BlendFactor::Zero,
                )),
                ..Default::default()
            },
        },
    )
    .expect("blit material: shader must compile")
}

// ---------------------------------------------------------------------------
// Text material with clip rect (now-playing marquee lines)
// ---------------------------------------------------------------------------

/// The now-playing text block (`.marquee` lines, `styles.css` L274-291):
/// glyphs sample the font atlas like macroquad's default pipeline
/// (`color * texture`, SRC_ALPHA blending — the fragment math is the
/// default's, so in-box pixels are unchanged), but fragments outside
/// `uClip` are discarded: the marquee scroll moves the text left and
/// the container box must clip it (`.marquee { overflow: hidden }`),
/// which macroquad 0.4 exposes no public scissor API for.
///
/// `uClip` is the clip rect in render-target pixels, top-left origin
/// (x, y, w, h); `uH` is the RT height. Backend pixel-coordinate
/// conventions (same pattern as the water material): GL `gl_FragCoord`
/// is bottom-origin → `sy = uH − gl_FragCoord.y`; Metal's fragment
/// `[[position]]` is window-relative pixels, top-origin (MSL spec
/// table 5.5) → used directly.
///
/// The clip is horizontal-only in practice (the scroll is horizontal);
/// the vertical extent passed by the caller spans the full RT, so the
/// CSS line-box vertical clip (a sub-pixel no-op for these fonts) is
/// not reproduced — documented approximation.
pub const TEXTCLIP_VERT_GLSL: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
uniform mat4 Model;
uniform mat4 Projection;
// lowp varyings, byte-for-byte the default pipeline's vertex shader
// (macroquad quad_gl.rs `shader::VERTEX`): llvmpipe quantizes lowp, and
// the frozen baselines were captured through that path — matching it
// keeps in-box text pixels identical.
varying lowp vec2 uv;
varying lowp vec4 color;
void main() {
  gl_Position = Projection * Model * vec4(position, 1.0);
  color = color0 / 255.0; // raw bytes (macroquad convention)
  uv = texcoord;
}
"#;

pub const TEXTCLIP_FRAG_GLSL: &str = r#"#version 100
varying lowp vec2 uv;
varying lowp vec4 color;
uniform sampler2D Texture;
uniform highp vec4 uClip; // clip rect, RT px, top-left origin (x, y, w, h)
uniform highp float uH;   // RT height px (gl_FragCoord is bottom-origin)
void main() {
  // Clip test in highp (pixel coordinates); the glyph computation below
  // is byte-identical to macroquad's default pipeline fragment (same
  // lowp varyings, no default precision statement).
  highp float sy = uH - gl_FragCoord.y; // px from top edge
  if (gl_FragCoord.x < uClip.x || gl_FragCoord.x >= uClip.x + uClip.z ||
      sy < uClip.y || sy >= uClip.y + uClip.w) {
    discard;
  }
  gl_FragColor = color * texture2D(Texture, uv);
}
"#;

pub const TEXTCLIP_MSL: &str = r#"#include <metal_stdlib>
using namespace metal;

struct Uniforms {
  float4x4 Projection;   // @0   (macroquad packing order)
  float4x4 Model;        // @64
  float4 _Time;          // @128
  float4 uClip;          // @144 clip rect, RT px, top-left origin
  float uH;              // @160 RT height px
};

struct Vertex {
  float3 position [[attribute(0)]];
  float2 texcoord [[attribute(1)]];
  float4 color0 [[attribute(2)]];
};

struct RasterizerData {
  float4 position [[position]];
  float2 uv [[user(locn0)]];
  float4 color [[user(locn1)]];
};

vertex RasterizerData vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  RasterizerData out;
  out.position = u.Projection * u.Model * float4(v.position, 1.0);
  out.uv = v.texcoord;
  out.color = v.color0 / 255.0; // raw bytes (macroquad convention)
  return out;
}

fragment float4 fragmentShader(
    RasterizerData in [[stage_in]],
    constant Uniforms& u [[buffer(0)]],
    texture2d<float> Texture [[texture(0)]],
    sampler texSmplr [[sampler(0)]])
{
  // Metal's fragment [[position]] is window-relative pixels, top-origin
  // (MSL spec table 5.5) — the same convention as WATER_MSL.
  float sy = in.position.y;
  if (in.position.x < u.uClip.x || in.position.x >= u.uClip.x + u.uClip.z ||
      sy < u.uClip.y || sy >= u.uClip.y + u.uClip.w) {
    discard_fragment();
  }
  return in.color * Texture.sample(texSmplr, in.uv);
}
"#;

pub fn textclip_uniforms() -> Vec<UniformDesc> {
    vec![
        UniformDesc::new("uClip", UniformType::Float4),
        UniformDesc::new("uH", UniformType::Float1),
    ]
}

pub fn load_textclip_material() -> Material {
    macroquad::material::load_material(
        source(TEXTCLIP_VERT_GLSL, TEXTCLIP_FRAG_GLSL, TEXTCLIP_MSL),
        MaterialParams {
            uniforms: textclip_uniforms(),
            textures: vec![],
            pipeline_params: PipelineParams {
                // macroquad's default pipeline blend (verified identical
                // in quad_gl.rs): (SRC_ALPHA, ONE_MINUS_SRC_ALPHA).
                color_blend: Some(macroquad::miniquad::BlendState::new(
                    macroquad::miniquad::Equation::Add,
                    BlendFactor::Value(BlendValue::SourceAlpha),
                    BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                )),
                ..Default::default()
            },
        },
    )
    .expect("text-clip material: shader must compile")
}

// ---------------------------------------------------------------------------
// Clear material (render-target clear quad)
// ---------------------------------------------------------------------------

pub const CLEAR_VERT_GLSL: &str = WATER_VERT_GLSL;

pub const CLEAR_FRAG_GLSL: &str = r#"#version 100
precision mediump float;
void main() { gl_FragColor = vec4(0.0); }
"#;

pub const CLEAR_MSL: &str = r#"#include <metal_stdlib>
using namespace metal;

struct Uniforms {
  float4x4 Projection;
  float4x4 Model;
  float4 _Time;
};

struct Vertex {
  float3 position [[attribute(0)]];
  float2 texcoord [[attribute(1)]];
};

struct RasterizerData {
  float4 position [[position]];
};

vertex RasterizerData vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  RasterizerData out;
  out.position = u.Projection * u.Model * float4(v.position, 1.0);
  return out;
}

fragment float4 fragmentShader(RasterizerData in [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
  return float4(0.0);
}
"#;

pub fn load_clear_material() -> Material {
    macroquad::material::load_material(
        source(CLEAR_VERT_GLSL, CLEAR_FRAG_GLSL, CLEAR_MSL),
        MaterialParams {
            uniforms: vec![],
            textures: vec![],
            pipeline_params: PipelineParams {
                // Overwrite everything with the (transparent black) output.
                color_blend: Some(macroquad::miniquad::BlendState::new(
                    macroquad::miniquad::Equation::Add,
                    BlendFactor::Zero,
                    BlendFactor::Zero,
                )),
                ..Default::default()
            },
        },
    )
    .expect("clear material: shader must compile")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Glow decay calibrated against a headless Chromium render of the real
    /// `.tile-sel img` box-shadow (black background, luma/255 = alpha): the
    /// selected tile's two shadows (10px/2px @.85 + 34px/8px @.55), sampled
    /// at pixel distances 4..15 outside the tile edge. Guards against the
    /// old plateau+cubic model, which bloom-burned the grid (alpha 1.0 at
    /// the edge where CSS measures .65).
    #[test]
    fn glow_decay_matches_chromium_box_shadow() {
        let measured: [(f32, f32); 7] = [
            (4.0, 0.55),
            (6.0, 0.45),
            (8.0, 0.37),
            (10.0, 0.30),
            (12.0, 0.25),
            (14.0, 0.21),
            (15.0, 0.19),
        ];
        for (d, want) in measured {
            let got = glow_alpha(d, 2.0, 10.0, 0.85) + glow_alpha(d, 8.0, 34.0, 0.55);
            assert!(
                (got - want).abs() < 0.06,
                "d={d}: model {got:.3} vs CSS {want}"
            );
        }
        // Inside the spread offset the shadow is essentially solid (the tile
        // itself covers it); what matters is the edge, measured above.
        let mut prev = f32::MAX;
        for d in 0..40 {
            let a = glow_alpha(d as f32, 8.0, 34.0, 0.55);
            assert!(a < prev, "monotonic falloff at d={d}");
            prev = a;
        }
    }

    /// Parse `uniform [precision] <type> <name>[count];` declarations
    /// from GLSL ES source (handles comma-separated declarators and
    /// precision qualifiers like `uniform highp vec4 x;`). Returns
    /// (name, glsl_type, array_count) in declaration order, excluding
    /// samplers (those are images, not uniforms).
    fn parse_glsl_uniforms(src: &str) -> Vec<(String, String, usize)> {
        let mut out = Vec::new();
        for stmt in src.lines() {
            let stmt = match stmt.find("//") {
                Some(i) => &stmt[..i],
                None => stmt,
            };
            let stmt = stmt.trim().trim_end_matches(';').trim();
            let rest = match stmt.strip_prefix("uniform ") {
                Some(r) => r.trim().trim_end_matches(';'),
                None => continue,
            };
            let mut toks = rest.split_whitespace();
            // Precision qualifiers (`lowp`/`mediump`/`highp`) precede the type.
            let ty0 = match toks.next() {
                Some(t) => t,
                None => continue,
            };
            let ty = if matches!(ty0, "lowp" | "mediump" | "highp") {
                match toks.next() {
                    Some(t) => t,
                    None => continue,
                }
            } else {
                ty0
            };
            if ty.starts_with("sampler") {
                continue;
            }
            let decls = toks.collect::<Vec<_>>().join(" ");
            for decl in decls.split(',') {
                let decl = decl.trim();
                let (name, count) = match decl.find('[') {
                    Some(i) => (
                        decl[..i].trim().to_string(),
                        decl[i + 1..]
                            .trim()
                            .trim_end_matches(']')
                            .trim()
                            .parse()
                            .unwrap(),
                    ),
                    None => (decl.to_string(), 1),
                };
                out.push((name, ty.to_string(), count));
            }
        }
        out
    }

    /// Parse the field order of the first `struct Uniforms { ... }` in MSL
    /// source as (name, count) pairs, expanding `float4 uWaves[6]` to a
    /// Float4 array of 6.
    fn parse_msl_uniforms(src: &str) -> Vec<(String, String, usize)> {
        let start = src.find("struct Uniforms").expect("Uniforms struct");
        let body = &src[start..];
        let body = &body[body.find('{').unwrap() + 1..body.find('}').unwrap()];
        let mut out = Vec::new();
        for line in body.lines() {
            let line = match line.find("//") {
                Some(i) => &line[..i],
                None => line,
            };
            let line = line.trim().trim_end_matches(';').trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            let mut it = line.split_whitespace();
            let ty = match it.next() {
                Some(t) => t.to_string(),
                None => continue,
            };
            // Comma-separated declarators: `float uW, uH, uWaterY, uT;`.
            let decls = line[ty.len()..].trim();
            for decl in decls.split(',') {
                let decl = decl.trim();
                if decl.is_empty() {
                    continue;
                }
                let (name, count) = match decl.find('[') {
                    Some(i) => (
                        decl[..i].trim().to_string(),
                        decl[i + 1..]
                            .trim()
                            .trim_end_matches(']')
                            .trim()
                            .parse()
                            .unwrap(),
                    ),
                    None => (decl.to_string(), 1),
                };
                out.push((name, ty.clone(), count));
            }
        }
        out
    }

    /// Source-level contract (Phase 3 §4): every uniform declared in the
    /// water GLSL must be declared in `MaterialParams` (macroquad silently
    /// reads undeclared uniforms as zero) with a matching type. GLSL binds
    /// by name so its declaration order is irrelevant; the MSL `Uniforms`
    /// struct, however, defines the byte layout (miniquad's Metal backend
    /// ignores ShaderMeta for uniforms), so its field order must equal
    /// macroquad's packing order: fixed Projection/Model/_Time prefix,
    /// then the customs in `MaterialParams` order. Both water variants
    /// (baseline + item-2 crossfade) must satisfy the contract.
    #[test]
    fn water_uniform_contracts_match_across_languages() {
        let variants = [
            ("baseline", WATER_FRAG_GLSL, WATER_MSL, water_uniforms()),
            (
                "xfade",
                WATER_FRAG_GLSL_XFADE,
                WATER_MSL_XFADE,
                water_uniforms_xfade(),
            ),
        ];
        for (label, frag_src, msl_src, descs) in variants {
            let glsl = parse_glsl_uniforms(frag_src);
            assert_eq!(glsl.len(), descs.len(), "{label}: uniform count mismatch");
            // GLSL ↔ MaterialParams: same set of names, types, array counts.
            let ty_of = |ty: &str| match ty {
                "float" => "Float1",
                "vec4" => "Float4",
                "mat4" => "Mat4",
                other => panic!("unhandled glsl type {other}"),
            };
            let mut glsl_set: Vec<(String, &'static str, usize)> = glsl
                .iter()
                .map(|(n, t, c)| (n.clone(), ty_of(t), *c))
                .collect();
            let mut desc_set: Vec<(String, String, usize)> = descs
                .iter()
                .map(|d| {
                    (
                        d.name.clone(),
                        format!("{:?}", d.uniform_type),
                        d.array_count,
                    )
                })
                .collect();
            glsl_set.sort();
            desc_set.sort();
            assert_eq!(
                glsl_set
                    .iter()
                    .map(|(n, t, c)| (n.clone(), t.to_string(), *c))
                    .collect::<Vec<_>>(),
                desc_set,
                "{label}: GLSL ↔ MaterialParams mismatch"
            );
            // MSL struct: macroquad's fixed prefix, then the customs in
            // MaterialParams order (byte layout is struct order).
            let msl = parse_msl_uniforms(msl_src);
            let prefix = [
                ("Projection", "float4x4"),
                ("Model", "float4x4"),
                ("_Time", "float4"),
            ];
            for (i, (name, ty)) in prefix.iter().enumerate() {
                assert_eq!(msl[i].0, *name, "{label}: MSL prefix order");
                assert_eq!(msl[i].1, *ty, "{label}: MSL prefix type");
            }
            for (i, d) in descs.iter().enumerate() {
                assert_eq!(msl[3 + i].0, d.name, "{label}: MSL custom order");
                assert_eq!(
                    msl[3 + i].2,
                    d.array_count,
                    "{label}: MSL array count {}",
                    d.name
                );
            }
        }
    }

    /// The card and clear materials declare no custom uniforms; their MSL
    /// structs must contain exactly macroquad's fixed prefix.
    #[test]
    fn card_and_clear_msl_have_only_the_fixed_prefix() {
        for msl in [CARD_MSL, CLEAR_MSL] {
            let fields = parse_msl_uniforms(msl);
            let names: Vec<&str> = fields.iter().map(|(n, _, _)| n.as_str()).collect();
            assert_eq!(names, ["Projection", "Model", "_Time"]);
        }
    }

    /// Same contract for the Phase 6 grid materials (tile, glow, scrim,
    /// blit) and the marquee text-clip material: GLSL ↔ MaterialParams
    /// names/types/counts, and the MSL struct order = fixed prefix +
    /// customs in MaterialParams order.
    #[test]
    fn grid_material_uniform_contracts_match_across_languages() {
        let cases = [
            ("tile", TILE_FRAG_GLSL, TILE_MSL, tile_uniforms()),
            ("glow", GLOW_FRAG_GLSL, GLOW_MSL, glow_uniforms()),
            ("scrim", SCRIM_FRAG_GLSL, SCRIM_MSL, scrim_uniforms()),
            ("blit", BLIT_FRAG_GLSL, BLIT_MSL, blit_uniforms()),
            (
                "textclip",
                TEXTCLIP_FRAG_GLSL,
                TEXTCLIP_MSL,
                textclip_uniforms(),
            ),
        ];
        for (label, frag, msl, descs) in cases {
            let glsl = parse_glsl_uniforms(frag);
            assert_eq!(glsl.len(), descs.len(), "{label}: uniform count mismatch");
            let ty_of = |ty: &str| match ty {
                "float" => "Float1",
                "vec2" => "Float2",
                "vec3" => "Float3",
                "vec4" => "Float4",
                "mat4" => "Mat4",
                other => panic!("unhandled glsl type {other}"),
            };
            let mut glsl_set: Vec<(String, String, usize)> = glsl
                .iter()
                .map(|(n, t, c)| (n.clone(), ty_of(t).to_string(), *c))
                .collect();
            let mut desc_set: Vec<(String, String, usize)> = descs
                .iter()
                .map(|d| {
                    (
                        d.name.clone(),
                        format!("{:?}", d.uniform_type),
                        d.array_count,
                    )
                })
                .collect();
            glsl_set.sort();
            desc_set.sort();
            assert_eq!(
                glsl_set, desc_set,
                "{label}: GLSL ↔ MaterialParams mismatch"
            );
            let msl_fields = parse_msl_uniforms(msl);
            let prefix = [
                ("Projection", "float4x4"),
                ("Model", "float4x4"),
                ("_Time", "float4"),
            ];
            for (i, (name, ty)) in prefix.iter().enumerate() {
                assert_eq!(msl_fields[i].0, *name, "{label}: MSL prefix order");
                assert_eq!(msl_fields[i].1, *ty, "{label}: MSL prefix type");
            }
            for (i, d) in descs.iter().enumerate() {
                assert_eq!(msl_fields[3 + i].0, d.name, "{label}: MSL custom order");
                assert_eq!(
                    msl_fields[3 + i].2,
                    d.array_count,
                    "{label}: MSL array count {}",
                    d.name
                );
            }
        }
    }
}
