// Phase 2 starting point — NOT yet compiled or validated.
//
// Fullscreen-quad vertex shader for the water pass. The reference app
// (apps/web/src/ui/scene3d.ts, VERT constant) writes clip space directly:
//
//   void main() { gl_Position = vec4(position.xy, 0.0, 1.0); }
//
// In macroquad a custom material must declare the standard uniforms in its
// metadata block (Model, Projection, _Time). Two options for Phase 2:
//   a) keep the identity clip-space write (pass an orthographic camera that
//      maps the 480x272 logical viewport onto the quad), or
//   b) use macroquad's Model/Projection matrices with a fullscreen quad in
//      NDC. Option (a) reproduces the reference math most directly.
