// Three.js scene renderer (Phase 1 of the carousel migration): replaces the
// hand-written WebGL fullscreen-quad renderer (former ui/water.ts) with the
// same pipeline on top of Three.js — one canvas, one context.
//
// The whole scene is one fullscreen quad: above the waterline the shader
// samples the backdrop directly; below it, per-pixel displacement from
// directional wave trains (2D distortion, not per-row strips), perspective
// compression of the mirrored source, depth-scaled amplitude, fake-normal
// specular glints, and a depth opacity fade. Time is continuous (no modulo)
// so the motion never seams. The fragment shader is ported VERBATIM from
// water.ts (only the vertex attribute changes to Three.js's built-in
// `position`), so the water math is bit-for-bit the original.
import * as THREE from "three";
import { tokens } from "../../../../contracts/design-tokens/tokens";
import type { Cards3D } from "./cards3d";

const VERT = `
void main() { gl_Position = vec4(position.xy, 0.0, 1.0); }
`;

const FRAG = `
precision highp float;
uniform sampler2D uTex;
uniform sampler2D uCards;      // album-card reflection layer (premultiplied):
                               // 3D render target in card-3D mode, Canvas-2D
                               // scrape canvas in DOM-card mode
uniform float uW, uH, uWaterY, uT;
uniform vec4 uWaves[6];        // kx, ky, speed, amp (amps sum to 1)
uniform float uAmpNear, uAmpFar;
uniform float uCompress, uFreqGrow;
uniform float uOpacNear, uOpacFar;
uniform float uNormalNear, uNormalFar;
uniform float uSpecPow, uSpecAmp;
uniform float uBlurNear, uBlurFar;

// Card reflection layer: each card's copy is pre-flipped about its OWN
// bottom edge (where it touches the water) and squashed by
// water.cardReflect — the PSP mirrors cards about their base, not about
// the global waterline (product-owner note 2026-11-27: "the reflection
// is reflecting the top of the album, not the bottom" and "refraction
// stretch the image so it is very short/distorted"). Phase 3 builds this
// layer from the 3D card scene itself (mirrored clones rendered into a
// render target): the target texture is GL-oriented (t=0 at the bottom),
// so the sample V is flipped here; and the GPU blend accumulates
// PREMULTIPLIED alpha, so the composite below reads cd.rgb directly.
vec4 cardAt(vec2 uv) { return texture2D(uCards, uv); }

float waveH(vec2 p) {
  float s = 0.0;
  for (int i = 0; i < 6; i++) {
    s += uWaves[i].w * sin(dot(uWaves[i].xy, p) - uWaves[i].z * uT);
  }
  return s;
}

// Wave coordinates warp with depth: ripples get denser toward the viewer
// (bottom of the water region), like the reference photo.
vec2 wcoord(vec2 p, float d) {
  return vec2(p.x * (1.0 + 0.5 * d), p.y * (1.0 + uFreqGrow * d));
}

float waveAt(vec2 p, float d) {
  // No domain warp: its gradient showed up as dash artifacts under the
  // crest shading. Wavefront curvature comes from the kx terms instead.
  return waveH(wcoord(p, d));
}

void main() {
  float sy = uH - gl_FragCoord.y;             // px from top edge
  if (sy < uWaterY) {                        // above the waterline: photo
    gl_FragColor = texture2D(uTex, vec2(gl_FragCoord.x / uW, sy / uH));
    return;
  }
  float y = sy - uWaterY;
  float wh = uH - uWaterY;
  float d = y / wh;                          // 0 at waterline, 1 at bottom
  vec2 p = vec2(gl_FragCoord.x, y);
  // Refraction/reflection displacement is proportional to surface SLOPE
  // (a facet tilted by theta deflects the ray by 2*theta, so the apparent
  // offset is ~2*theta*distance), NOT wave height. Height-based shifts
  // just slide the image; slope-based breaks it at crests/troughs like
  // the PSP original (IMG_7532.MOV, product-owner note 2026-11-27).
  float e = 1.0;
  vec2 grad = vec2(
    waveAt(p + vec2(e, 0.0), d) - waveAt(p - vec2(e, 0.0), d),
    waveAt(p + vec2(0.0, e), d) - waveAt(p - vec2(0.0, e), d)
  ) / (2.0 * e);
  float slope = mix(uAmpNear, uAmpFar, d);   // px of image offset per unit slope

  // Distorted mirror: displaced in x AND y by the surface gradient,
  // source row compressed by perspective.
  float srcY = clamp(uWaterY - (y * uCompress + grad.y * slope * 0.6), 1.0, uWaterY - 1.0);
  float srcX = clamp(gl_FragCoord.x + grad.x * slope, 0.0, uW);
  vec2 base = vec2(srcX / uW, srcY / uH);

  // Reflection blur: 5-tap kernel, widening with depth (distant water is
  // blurrier); also hides source-pixel aliasing under the displacement.
  float blx = mix(uBlurNear, uBlurFar, d) / uW;
  float bly = mix(uBlurNear, uBlurFar, d) / uH;
  vec3 c = texture2D(uTex, base).rgb * 0.4;
  c += texture2D(uTex, base + vec2(blx, 0.0)).rgb * 0.15;
  c += texture2D(uTex, base - vec2(blx, 0.0)).rgb * 0.15;
  c += texture2D(uTex, base + vec2(0.0, bly)).rgb * 0.15;
  c += texture2D(uTex, base - vec2(0.0, bly)).rgb * 0.15;

  // Card reflections: sampled at the water pixel itself (the layer is
  // pre-flipped about each card's base), sharing the same wave
  // displacement and blur, composited over the backdrop mirror.
  // V is flipped: the layer texture is GL-oriented (t=0 = screen bottom).
  vec2 q = vec2((gl_FragCoord.x + grad.x * slope) / uW, 1.0 - (sy + grad.y * slope * 0.6) / uH);
  vec4 cd = cardAt(q) * 0.4;
  cd += cardAt(q + vec2(blx, 0.0)) * 0.15;
  cd += cardAt(q - vec2(blx, 0.0)) * 0.15;
  cd += cardAt(q + vec2(0.0, bly)) * 0.15;
  cd += cardAt(q - vec2(0.0, bly)) * 0.15;
  c = cd.rgb + (1.0 - cd.a) * c; // premultiplied source (GPU-accumulated)

  // Specular glints from the wave normal (light from above/behind viewer).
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
`;

/** 1×1 transparent seed so both textures are complete before first upload. */
function blankCanvas(): HTMLCanvasElement {
  const c = document.createElement("canvas");
  c.width = 1;
  c.height = 1;
  return c;
}

/**
 * Renders the scene (backdrop + water) via Three.js on the caller's canvas.
 * Returns null when WebGL is unavailable — callers should fall back to the
 * Canvas-2D renderer (scene.ts drawScene), same contract as the old
 * WaterRenderer.
 */
export class Scene3D {
  private renderer: THREE.WebGLRenderer;
  private scene: THREE.Scene;
  private camera: THREE.OrthographicCamera;
  private geo: THREE.PlaneGeometry;
  private mat: THREE.ShaderMaterial;
  private tex: THREE.CanvasTexture;
  private texCards: THREE.CanvasTexture;
  private lastSource: HTMLCanvasElement | null = null;
  private cards: Cards3D | null = null;
  // Reflection render target (Phase 3): the 3D card clones rendered into
  // it become the uCards water layer. Reused across frames; reallocated
  // on size change.
  private rt: THREE.WebGLRenderTarget | null = null;
  // Context-loss state (Phase 4). three.js already preventDefaults the
  // loss (enabling auto-restore) and rebuilds ALL GL bookkeeping on
  // restore (initGLContext recreates properties/textures/geometries/
  // programs), so resources re-upload lazily. Our additions: skip GL
  // work while lost, re-prime the canvas textures + render target on
  // restore, and a watchdog that asks for restoration via
  // WEBGL_lose_context if the browser stays lost (manual losses have no
  // automatic restore).
  private contextLost = false;
  private lostTimer = 0;
  // WEBGL_lose_context must be fetched while the context is alive:
  // getExtension returns null once it is lost, so the watchdog caches it.
  private loseExt: WEBGL_lose_context | null = null;
  private onLost = (e: Event): void => {
    e.preventDefault(); // three.js does this too; idempotent, keeps auto-restore alive
    this.contextLost = true;
    this.lostTimer = window.setTimeout(() => {
      if (this.contextLost) this.loseExt?.restoreContext();
    }, 3000);
  };
  private onRestored = (): void => {
    this.contextLost = false;
    window.clearTimeout(this.lostTimer);
    // three's GL bookkeeping is fresh: force re-upload of the canvas
    // sources and let draw() recreate the render target from scratch.
    this.tex.needsUpdate = true;
    this.texCards.needsUpdate = true;
    this.texSize.w = 1;
    this.cardsSize.w = 1;
    this.rt = null; // old GL objects died with the context; draw() reallocates
  };
  // Uploaded texture dimensions: a source canvas of DIFFERENT size must
  // force a full texImage2D reallocation (swapping `image` alone can take
  // Three.js's partial-update path and overflow the old allocation —
  // GL_INVALID_VALUE on glTexSubImage2D after a viewport resize).
  private texSize = { w: 1, h: 1 };
  private cardsSize = { w: 1, h: 1 };

  private constructor(renderer: THREE.WebGLRenderer, scene: THREE.Scene, camera: THREE.OrthographicCamera, geo: THREE.PlaneGeometry, mat: THREE.ShaderMaterial, tex: THREE.CanvasTexture, texCards: THREE.CanvasTexture) {
    this.renderer = renderer;
    this.scene = scene;
    this.camera = camera;
    this.geo = geo;
    this.mat = mat;
    this.tex = tex;
    this.texCards = texCards;
  }

  static create(canvas: HTMLCanvasElement): Scene3D | null {
    let renderer: THREE.WebGLRenderer;
    try {
      // Same context attributes the hand-written renderer used.
      renderer = new THREE.WebGLRenderer({
        canvas,
        alpha: true,
        antialias: false,
        depth: false,
        stencil: false,
        premultipliedAlpha: true,
      });
    } catch {
      return null; // no WebGL: caller falls back to Canvas-2D
    }
    // The quad writes gl_Position directly; the camera only satisfies the
    // render call (nothing is culled: frustumCulled = false).
    const camera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);
    const geo = new THREE.PlaneGeometry(2, 2);

    const tex = new THREE.CanvasTexture(blankCanvas());
    const texCards = new THREE.CanvasTexture(blankCanvas());
    // Raw texImage2D semantics (canvas top row at t=0): the shader samples
    // with explicit pixel coordinates, so Three.js's default flip must be
    // off to match the original renderer exactly.
    for (const t of [tex, texCards]) {
      t.flipY = false;
      t.minFilter = THREE.LinearFilter;
      t.magFilter = THREE.LinearFilter;
      t.wrapS = THREE.ClampToEdgeWrapping;
      t.wrapT = THREE.ClampToEdgeWrapping;
      t.generateMipmaps = false;
    }
    // The shader composites uCards as PREMULTIPLIED (the 3D render-target
    // path accumulates premultiplied on the GPU); the DOM-mode scrape
    // canvas must upload the same way. And the card sample V is flipped
    // (GL orientation, t=0 at screen bottom — matching the render
    // target), so the scrape canvas uploads flipped too.
    texCards.premultiplyAlpha = true;
    texCards.flipY = true;

    const W = tokens.water;
    const mat = new THREE.ShaderMaterial({
      vertexShader: VERT,
      fragmentShader: FRAG,
      uniforms: {
        uTex: { value: tex },
        uCards: { value: texCards },
        uW: { value: 1 },
        uH: { value: 1 },
        uWaterY: { value: 0 },
        uT: { value: 0 },
        uWaves: { value: new Float32Array(W.waves.flatMap((wv) => [wv.kx, wv.ky, wv.speed, wv.amp])) },
        uAmpNear: { value: W.ampNear },
        uAmpFar: { value: W.ampFar },
        uCompress: { value: W.compress },
        uFreqGrow: { value: W.freqGrow },
        uOpacNear: { value: W.opacityNear },
        uOpacFar: { value: W.opacityFar },
        uNormalNear: { value: W.normalNear },
        uNormalFar: { value: W.normalFar },
        uSpecPow: { value: W.specPow },
        uSpecAmp: { value: W.specAmp },
        uBlurNear: { value: W.blurNear },
        uBlurFar: { value: W.blurFar },
      },
      transparent: true,
      depthTest: false,
      depthWrite: false,
      // Same premultiplied blend the original set by hand:
      // gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA).
      blending: THREE.CustomBlending,
      blendEquation: THREE.AddEquation,
      blendSrc: THREE.OneFactor,
      blendDst: THREE.OneMinusSrcAlphaFactor,
    });

    const mesh = new THREE.Mesh(geo, mat);
    mesh.frustumCulled = false;
    const scene = new THREE.Scene();
    scene.add(mesh);

    renderer.setClearColor(0x000000, 0); // transparent clear (page bg shows through)
    renderer.setPixelRatio(1); // canvas backing size is managed by the caller (DPR clamp lives in Scene.tsx)

    const s = new Scene3D(renderer, scene, camera, geo, mat, tex, texCards);
    s.loseExt = renderer.getContext().getExtension("WEBGL_lose_context");
    canvas.addEventListener("webglcontextlost", s.onLost, false);
    canvas.addEventListener("webglcontextrestored", s.onRestored, false);
    return s;
  }

  /** Resize the drawing buffer to the canvas pixel size (no CSS style
   * writes — the canvas fills the viewport via CSS already). */
  setSize(w: number, h: number): void {
    this.renderer.setSize(w, h, false);
  }

  /** Attach the Three.js album-card layer (Phase 2): rendered after the
   * backdrop+water pass, on the same context, without clearing. */
  setCards(cards: Cards3D | null): void {
    this.cards = cards;
  }

  /** Diagnostic switch (Phase 4 perf A/B): `?noreflect=1` skips the
   * reflection render-target pass (uCards stays blank). Not a product
   * feature — measurement only. */
  setReflectionEnabled(on: boolean): void {
    this.reflectionEnabled = on;
  }
  private reflectionEnabled = true;

  /** Draw one frame. `dirty` re-uploads the backdrop texture (only needed
   * when it changed — e.g. during a crossfade — to keep uploads cheap);
   * `cards` + `cardsDirty` carry the Canvas-2D card reflection layer in
   * DOM-card mode (ignored when the 3D card layer is attached: the
   * reflection then comes from the render-target pass, Phase 3). */
  draw(backdrop: HTMLCanvasElement, cards: HTMLCanvasElement | null, w: number, h: number, t: number, dirty: boolean, cardsDirty: boolean): void {
    // While the context is lost, skip all GL work: three.js would
    // early-return from render() anyway, and the needsUpdate flags set
    // below stay pending so onRestored re-primes everything.
    if (this.contextLost) return;
    if (dirty || backdrop !== this.lastSource || backdrop.width !== w || backdrop.height !== h) {
      if (backdrop.width !== this.texSize.w || backdrop.height !== this.texSize.h) {
        this.tex.dispose(); // drop the old allocation: force a full re-upload
        this.texSize.w = backdrop.width;
        this.texSize.h = backdrop.height;
      }
      this.tex.image = backdrop;
      this.tex.needsUpdate = true;
      this.lastSource = backdrop;
    }
    if (this.cards && this.reflectionEnabled) {
      // Phase 3: the card reflection layer comes from the 3D scene itself.
      // Render the mirrored clones into the target (autoClear on: starts
      // transparent), then hand its texture to the water shader.
      if (!this.rt) {
        this.rt = new THREE.WebGLRenderTarget(w, h, {
          minFilter: THREE.LinearFilter,
          magFilter: THREE.LinearFilter,
          depthBuffer: false, // painter's order everywhere: no depth
        });
        // Keep the default NoColorSpace: three stores non-XR render
        // targets in the working (linear) space, so an SRGB8 internal
        // format must NOT be requested — the reflection materials sample
        // their textures raw (NoColorSpace) and write sRGB-encoded bytes
        // straight through, exactly like the old Canvas-2D scrape.
      } else if (this.rt.width !== w || this.rt.height !== h) {
        this.rt.setSize(w, h);
      }
      this.cards.renderReflection(this.renderer, this.rt);
      this.mat.uniforms.uCards!.value = this.rt.texture;
    } else if (cards && cardsDirty) {
      // DOM-card mode: the Canvas-2D scrape keeps feeding uCards.
      if (cards.width !== this.cardsSize.w || cards.height !== this.cardsSize.h) {
        this.texCards.dispose();
        this.cardsSize.w = cards.width;
        this.cardsSize.h = cards.height;
      }
      this.texCards.image = cards;
      this.texCards.needsUpdate = true;
      this.mat.uniforms.uCards!.value = this.texCards;
    } else {
      this.mat.uniforms.uCards!.value = this.texCards;
    }
    const u = this.mat.uniforms;
    // Uniforms we declared at construction: presence is guaranteed.
    u.uW!.value = w;
    u.uH!.value = h;
    u.uWaterY!.value = h * tokens.layout.waterlineY;
    u.uT!.value = t;
    this.renderer.render(this.scene, this.camera);
    // Album-card pass (Phase 2): same canvas/context, drawn over the
    // water without clearing it; cards use painter's order (renderOrder =
    // CSS zIndex), so no depth interaction with the fullscreen quad.
    if (this.cards) {
      this.renderer.autoClear = false;
      this.cards.render(this.renderer);
      this.renderer.autoClear = true;
    }
  }

  /** Diagnostics for the Phase 4 probes: three.js GPU bookkeeping +
   * context state. `calls` reflects the most recent render() (info
   * autoResets per call). */
  debugInfo(): {
    textures: number;
    geometries: number;
    programs: number;
    calls: number;
    contextLost: boolean;
    rt: { w: number; h: number } | null;
  } {
    const info = this.renderer.info;
    return {
      textures: info.memory.textures,
      geometries: info.memory.geometries,
      programs: info.programs?.length ?? 0,
      calls: info.render.calls,
      contextLost: this.contextLost,
      rt: this.rt ? { w: this.rt.width, h: this.rt.height } : null,
    };
  }

  /** Release every GPU resource (React unmount / StrictMode remount). */
  dispose(): void {
    window.clearTimeout(this.lostTimer);
    const canvas = this.renderer.domElement;
    canvas.removeEventListener("webglcontextlost", this.onLost, false);
    canvas.removeEventListener("webglcontextrestored", this.onRestored, false);
    this.tex.dispose();
    this.texCards.dispose();
    this.rt?.dispose();
    this.rt = null;
    this.mat.dispose();
    this.geo.dispose();
    this.renderer.dispose();
  }
}
