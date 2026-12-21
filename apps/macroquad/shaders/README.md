# shaders/

Phase 1 porting notes. The **canonical shader sources now live in
`src/shaders.rs`** (implemented and runtime-validated on OpenGL in
Phase 2); the `.glsl` files here are the Phase 1 skeletons kept for
reference.

Reference source (read-only): `sensme/apps/web/src/ui/scene3d.ts` — the
water/backdrop fullscreen-quad shader, ported bit-for-bit from the app's
earlier hand-written WebGL renderer. Its parameters come from
`contracts/design-tokens/tokens.json` (`water` section, copied read-only to
`reference/tokens.json`).

Conventions corrected after implementing against macroquad 0.4.16 /
miniquad 0.4.11 sources (the Phase 1 notes above had errors):

- Vertex attributes are bound **by name** (`glGetAttribLocation`): declare
  exactly `position` (vec3), `texcoord` (vec2), `color0` (vec4); `normal`
  is optional and skipped when absent. (`tex_coords`/`color` do NOT bind.)
- `color0` arrives as **raw bytes** (0..255), not normalized — macroquad's
  own default shader divides by 255. Custom shaders must too, or vertex
  alpha clamps to 1.0 (this caused hard-edged opaque shadows in Phase 2
  before the fix).
- Custom uniforms are declared via `MaterialParams.uniforms` (no metadata
  block); macroquad always prepends `Projection` (@0), `Model` (@64),
  `_Time` (@128) — MSL `Uniforms` structs must match that byte layout.
- Texture binding order is fixed: draw-call `Texture` @0, reserved
  `_ScreenTexture` @1, custom textures from @2 — MSL `uCards` binds at
  `texture(2)`/`sampler(2)`.
- Blending is set once at pipeline creation via
  `MaterialParams.pipeline_params.color_blend = Some(BlendState::new(...))`;
  the reference premultiplied blend `(ONE, ONE_MINUS_SRC_ALPHA)` and the
  three.js NormalBlending equivalent `(SRC_ALPHA, ONE_MINUS_SRC_ALPHA)`
  are both expressible (`BlendFactor::OneMinusValue(BlendValue::SourceAlpha)`).
- Metal/Apple uses a separate MSL source (`ShaderSource::Msl`), entries
  `vertexShader`/`fragmentShader`, uniforms in `constant Uniforms&
  [[buffer(0)]]`. Both implementations are maintained in `src/shaders.rs`
  and must stay logically equivalent; backend selection follows
  `miniquad::window::apple_gfx_api()` on Apple targets (GLSL elsewhere).
  MSL is source-verified only — no macOS runtime here (see the Phase 2
  report).
