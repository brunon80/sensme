// Phase 2 starting point — NOT yet compiled or validated.
//
// Ported from the reference app's water pass (apps/web/src/ui/scene3d.ts,
// FRAG constant, read-only reference). The wave/reflection math is copied
// verbatim; only the I/O convention changes to macroquad's material model:
//   - the backdrop arrives as a render-target texture (`uTex`),
//   - the card reflection layer arrives as a second render-target texture
//     (`uCards`, premultiplied, GL-oriented),
//   - uniforms are declared in macroquad's metadata block.
//
// Validation tasks for Phase 2:
//   1. macroquad metadata block: declare Model/Projection/_Time + custom
//      uniforms exactly as `load_material` expects (see macroquad material.rs
//      docs); confirm uniform packing.
//   2. Texture orientation: macroquad render targets are GL-oriented; the
//      reference shader already flips the card layer V (see `q` below).
//   3. Premultiplied blend (ONE, ONE_MINUS_SRC_ALPHA) via PipelineParams.

// Custom uniforms (mirrors tokens.water in reference/tokens.json):
//   uW, uH            viewport size in px
//   uWaterY           waterline y in px from top
//   uWaves[6]         kx, ky, speed, amp (amps sum to 1)
//   uAmpNear/Far      px of image offset per unit slope
//   uCompress         mirror-source perspective compression
//   uFreqGrow         wave frequency growth with depth
//   uOpacNear/Far     water opacity fade with depth
//   uNormalNear/Far   fake-normal specular scale
//   uSpecPow/uSpecAmp specular glint
//   uBlurNear/Far     5-tap blur radius in px

// Fragment shader body (GLSL ES 100, as in the reference):
//
//   precision highp float;
//   uniform sampler2D uTex;
//   uniform sampler2D uCards;
//   uniform float uW, uH, uWaterY, uT;
//   uniform vec4 uWaves[6];
//   uniform float uAmpNear, uAmpFar;
//   uniform float uCompress, uFreqGrow;
//   uniform float uOpacNear, uOpacFar;
//   uniform float uNormalNear, uNormalFar;
//   uniform float uSpecPow, uSpecAmp;
//   uniform float uBlurNear, uBlurFar;
//
//   ... (full math lives in the reference app; copy scene3d.ts FRAG here
//       during Phase 2 and adapt the uniform block)
