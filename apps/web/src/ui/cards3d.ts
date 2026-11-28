// Three.js album-card renderer (Phase 2 of the carousel migration): the
// now-playing cards become real 3D planes inside the ONE scene canvas /
// ONE WebGL context (rendered by scene3d.ts after the backdrop+water pass).
//
// Geometry source of truth stays in NowPlaying's slot model: React computes
// each card's target slot (slotChain/slotFor/slotForFrac + the waterline
// floor + the yaw rules) and calls setTargets(); this module only projects
// those targets into world space and animates between them with JS tweens
// that reproduce the CSS transition (npStepMs, cubic-bezier(0.45,0,0.25,1)).
//
// Camera calibration (world unit = 1 viewport height):
// - CSS `perspective: 1200dvh`  -> eye at z = 12, fov = 2·atan(0.5/12).
//   A card of np.size at z=0 then spans exactly np.size of the viewport
//   height, and yaw foreshortening/perspective growth match CSS per-vertex.
// - CSS `perspective-origin: 50% 45%` -> the projection center sits 0.05H
//   above the canvas center: reproduced with camera.setViewOffset (a plain
//   camera through the canvas center cannot reproduce an off-center CSS
//   origin — the constant term of the projection would be off by 0.05H).
// - World mapping: x = centerX − 0.5·aspect, y = 0.45 − centerY (CSS px
//   divided by H), z toward viewer positive — identical to CSS 3D axes
//   (rotateY(θ) has the same x/z matrix in both systems).
//
// Depth: all card centers sit at z=0 (like CSS) and painter's order comes
// from renderOrder = the CSS zIndex (10−|k|), depthTest off — exactly the
// CSS stacking semantics, no z-fighting surprises from rotated edges.
//
// Reflections (Phase 3): each card has a mirrored clone in a second scene
// (reflScene) sharing its geometry + material. The clone's world matrix is
// the card's matrix mirrored + squashed about the card's OWN bottom edge
// (water.cardReflect), the exact semantics of the old renderCardLayer
// scrape — but from the real 3D transforms, so reflections track cards
// through every tween and drag frame with true perspective. Scene3D
// renders reflScene into a render target and feeds it to the water shader
// as uCards. Invisible DOM proxies remain, but only as automation anchors
// (geometry JSONs) — they no longer feed the reflection.
import * as THREE from "three";
import { tokens } from "../../../../contracts/design-tokens/tokens";
import type { LibraryRecord } from "../engine/types";
import { entryHues, type CarouselEntry } from "./channels";

/** CSS `.nowplaying { perspective: 1200dvh }` in viewport-height units. */
const PERSP_VH = 12;
/** CSS `perspective-origin: 50% 45%`: projection center above canvas center. */
const ORIGIN_Y = 0.45;

export interface CardTarget {
  id: number;
  queueIdx: number;
  /** Integer slot offset from the current position (−1 = gliding out). */
  k: number;
  /** Slot center X in vh-fraction units (slotChain's unit). */
  x: number;
  /** Card center Y in vh-fraction units from the top (waterline floor). */
  y: number;
  scale: number;
  opacity: number;
  /** CSS yaw in degrees (rotateY sign convention). */
  tiltDeg: number;
  record: LibraryRecord;
  entry: CarouselEntry;
}

/** cubic-bezier(x1,y1,x2,y2) timing solver (Newton + bisection fallback). */
function bezier(x1: number, y1: number, x2: number, y2: number): (t: number) => number {
  const cx = 3 * x1;
  const bx = 3 * (x2 - x1) - cx;
  const ax = 1 - cx - bx;
  const cy = 3 * y1;
  const by = 3 * (y2 - y1) - cy;
  const ay = 1 - cy - by;
  const sampleX = (t: number) => ((ax * t + bx) * t + cx) * t;
  const sampleY = (t: number) => ((ay * t + by) * t + cy) * t;
  const dX = (t: number) => (3 * ax * t + 2 * bx) * t + cx;
  return (x: number) => {
    if (x <= 0) return 0;
    if (x >= 1) return 1;
    let t = x;
    for (let i = 0; i < 8; i++) {
      const err = sampleX(t) - x;
      if (Math.abs(err) < 1e-6) return sampleY(t);
      const d = dX(t);
      if (Math.abs(d) < 1e-6) break;
      t -= err / d;
    }
    let lo = 0;
    let hi = 1;
    t = x;
    while (lo < hi) {
      const err = sampleX(t) - x;
      if (Math.abs(err) < 1e-6) break;
      if (err > 0) hi = t;
      else lo = t;
      t = (lo + hi) / 2;
    }
    return sampleY(t);
  };
}

/** The two easings the DOM path uses (styles.css): the 520 ms step morph
 * and the 380 ms screen transition (cubic-bezier(0.25,0.1,0.25,1)). */
const STEP_EASE = bezier(0.45, 0, 0.25, 1);
const SCREEN_EASE = bezier(0.25, 0.1, 0.25, 1);
/** CSS `ease-out` for the fadeUp enter animation. */
const EASE_OUT = bezier(0, 0, 0.58, 1);

interface Tween {
  x: number;
  y: number;
  scale: number;
  tilt: number; // degrees
  opacity: number;
}

interface CardState {
  target: CardTarget;
  from: Tween;
  to: Tween;
  cur: Tween;
  t0: number;
  mesh: THREE.Mesh;
  mat: THREE.MeshBasicMaterial;
  shadow: THREE.Mesh;
  shadowMat: THREE.MeshBasicMaterial;
  /** Reflection clone (reflScene): shares geo with `mesh`; its material
   * samples the raw-sRGB texture variant (see rawVariant). Transform is
   * the card's mirrored + squashed about the card's base. */
  refl: THREE.Mesh;
  reflMat: THREE.MeshBasicMaterial;
  /** True while a drag is in progress: targets track instantly (CSS
   * `.dragging .np-track { transition: none }` equivalent). */
  snap: boolean;
  proxy: HTMLElement | null;
}

/** One-time WebGL capability probe: decides whether the 3D card path is
 * selected at boot (the DOM renderer stays as the fallback, §10). */
function probeWebGL(): boolean {
  try {
    const c = document.createElement("canvas");
    return !!(c.getContext("webgl2") ?? c.getContext("webgl"));
  } catch {
    return false;
  }
}

/** Renderer selection flag (§10): 3D cards by default when WebGL is
 * available; `?domcards=1` forces the legacy DOM renderer (rollback). */
export const cards3DEnabled =
  probeWebGL() && !new URLSearchParams(window.location.search).has("domcards");

/** Placeholder artwork texture for tracks without embedded art (UI_SPEC
 * §2): mirrors the DOM .art-placeholder (radial channel gradient + glyph). */
function placeholderTexture(entry: CarouselEntry): HTMLCanvasElement {
  const S = 512;
  const c = document.createElement("canvas");
  c.width = S;
  c.height = S;
  const ctx = c.getContext("2d")!;
  const hues = entryHues(entry);
  const g = ctx.createRadialGradient(0.3 * S, 0.25 * S, 0, 0.3 * S, 0.25 * S, 1.03 * S);
  g.addColorStop(0, hues[0] ?? "#6FC7E8");
  g.addColorStop(0.55, hues[1] ?? hues[0] ?? "#5FC2B8");
  g.addColorStop(1, "#10131c");
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, S, S);
  const glyph = entry === "favourites" ? "♥" : entry === "shuffle" ? "⇄" : entry === "newly" ? "＋" : "♪";
  ctx.font = `${0.36 * S}px sans-serif`;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.shadowColor = "rgba(0,0,0,0.5)";
  ctx.shadowBlur = 0.024 * S;
  ctx.fillStyle = "rgba(255,255,255,0.85)";
  ctx.fillText(glyph, S / 2, S / 2);
  return c;
}

/** A raw-sampling variant of a texture: shares the same GPU source but
 * skips color management (NoColorSpace). Used by the reflection clones:
 * three renders non-XR render targets in the working (linear) space, so
 * an sRGB-managed material would store linear bytes in the reflection
 * target and the water shader (which samples raw) would read them too
 * dark. With NoColorSpace the artwork's sRGB bytes pass straight through
 * — identical to the old Canvas-2D scrape pixels. */
function rawVariant(t: THREE.Texture): THREE.Texture {
  const r = new THREE.Texture();
  r.source = t.source; // same GPU upload (three caches per Source)
  r.colorSpace = THREE.NoColorSpace;
  r.flipY = t.flipY;
  r.wrapS = t.wrapS;
  r.wrapT = t.wrapT;
  r.minFilter = t.minFilter;
  r.magFilter = t.magFilter;
  r.generateMipmaps = t.generateMipmaps;
  r.repeat.copy(t.repeat);
  r.offset.copy(t.offset);
  return r;
}

/**
 * The Three.js card layer. A module singleton: React (NowPlaying) feeds it
 * targets, Scene.tsx feeds it frames and attaches it to the Scene3D
 * renderer. GPU resources live here; the renderer pass lives in scene3d.ts.
 */
export class Cards3D {
  readonly scene = new THREE.Scene();
  /** Reflection clones (Phase 3): rendered by Scene3D into the uCards
   * render target with the SAME camera, before the water pass. */
  readonly reflScene = new THREE.Scene();
  readonly camera: THREE.PerspectiveCamera;
  private group = new THREE.Group();
  private geo = new THREE.PlaneGeometry(1, 1);
  // Scratch objects for the reflection matrix (no per-frame allocation).
  private _rv = new THREE.Vector3();
  private _rm = new THREE.Matrix4();
  private cards = new Map<number, CardState>();
  /** Artwork texture cache, LRU by record id (Map insertion order = least
   * recently used first). Bounded so a large library cannot grow GPU
   * memory without limit; entries still referenced by a live card are
   * never evicted (see evictTextures). */
  private textures = new Map<number, { main: THREE.Texture; refl: THREE.Texture }>();
  private static readonly TEX_CACHE_MAX = 48;
  private placeholderTex = new Map<CarouselEntry, { main: THREE.Texture; refl: THREE.Texture }>();
  private disposed = false;

  // Screen-transition state (mirrors .nowplaying.dim / .enter on the DOM
  // container): group-level scale/opacity/y-offset tweens.
  private phaseFrom = { s: 1, o: 1, y: 0 };
  private phaseTo = { s: 1, o: 1, y: 0 };
  private phaseCur = { s: 1, o: 1, y: 0 };
  private phaseT0 = 0;
  private phaseEase = SCREEN_EASE;
  private phaseDur = tokens.motion.enterNowPlayingMs;

  private listeners = new Set<() => void>();
  /** False once the scene renderer reports WebGL failure: NowPlaying then
   * re-renders real (visible, clickable) DOM cards instead of proxies. */
  private available = cards3DEnabled;

  constructor() {
    const fov = (2 * Math.atan(0.5 / PERSP_VH) * 180) / Math.PI;
    this.camera = new THREE.PerspectiveCamera(fov, 16 / 9, 0.1, 100);
    this.camera.position.set(0, 0, PERSP_VH); // x re-centered on resize
    this.scene.add(this.group);
    this.buildShadowTex();
  }

  /** Reactive availability (useSyncExternalStore in NowPlaying). */
  subscribe = (cb: () => void): (() => void) => {
    this.listeners.add(cb);
    return () => this.listeners.delete(cb);
  };
  getSnapshot = (): boolean => this.available;
  /** Called by Scene.tsx when WebGL init fails: atomic switch back to DOM. */
  setUnavailable(): void {
    if (!this.available) return;
    this.available = false;
    this.clear();
    for (const l of this.listeners) l();
  }

  /** Keep the camera frustum in sync with the viewport (CSS px). */
  setSize(w: number, h: number): void {
    // The shadow texture's blur margins depend on viewport height only:
    // rebuild it on height changes, not on every width/dpr tweak.
    if (h !== this.viewH) this.buildShadowTex();
    this.viewH = h;
    const aspect = w / h;
    this.camera.aspect = aspect;
    // Reproduce CSS perspective-origin 50% 45%: shift the view window so
    // the projection center lands 0.05H above the canvas center.
    this.camera.setViewOffset(w, h, 0, 0.05 * h, w, h);
    // Camera axis stays on the world origin: card world X is already
    // origin-relative (centerX − 0.5·aspect), so the projection center
    // (canvas center, shifted up by the view offset) matches CSS.
    this.camera.updateProjectionMatrix();
  }

  /** Replace the visible card set + targets (called by NowPlaying on every
   * state change). New cards appear at their target (like a CSS-mounted
   * element); changed targets tween over npStepMs; during drag everything
   * tracks instantly (CSS `transition: none` equivalent). */
  setTargets(targets: CardTarget[], dragging: boolean, now: number): void {
    const seen = new Set<number>();
    for (const t of targets) {
      seen.add(t.id);
      const to: Tween = { x: t.x, y: t.y, scale: t.scale, tilt: t.tiltDeg, opacity: t.opacity };
      let st = this.cards.get(t.id);
      if (!st) {
        const tex = this.textureFor(t.record, t.entry);
        const mat = new THREE.MeshBasicMaterial({
          transparent: true,
          depthTest: false,
          depthWrite: false,
          // The reflection clone's mirror (negative y scale) flips face
          // winding; the main pass is unaffected (cards always face the
          // camera and use painter's order, not culling).
          side: THREE.DoubleSide,
          map: tex.main,
        });
        const mesh = new THREE.Mesh(this.geo, mat);
        mesh.frustumCulled = false;
        mesh.userData.queueIdx = t.queueIdx;
        // Reflection clone: same geometry, raw-sRGB material (see
        // rawVariant); transform recomputed every frame in apply().
        const reflMat = new THREE.MeshBasicMaterial({
          transparent: true,
          depthTest: false,
          depthWrite: false,
          side: THREE.DoubleSide,
          map: tex.refl,
        });
        const refl = new THREE.Mesh(this.geo, reflMat);
        refl.frustumCulled = false;
        refl.matrixAutoUpdate = false;
        this.reflScene.add(refl);
        // Drop shadow reproducing the DOM `.np-track img` box-shadow
        // (0 8px 40px rgba(0,0,0,0.6)): a blurred-rect plane sharing the
        // card's transform, stacked just under the card (DOM paints an
        // element's shadow with the element, at its z-index).
        const shadowMat = new THREE.MeshBasicMaterial({
          transparent: true,
          depthTest: false,
          depthWrite: false,
          map: this.shadowTex,
        });
        const shadow = new THREE.Mesh(this.geo, shadowMat);
        shadow.frustumCulled = false;
        this.group.add(shadow);
        this.group.add(mesh);
        st = { target: t, from: to, to, cur: { ...to }, t0: now, mesh, mat, shadow, shadowMat, refl, reflMat, snap: dragging, proxy: this.proxyById.get(t.id) ?? null };
        this.cards.set(t.id, st);
        this.apply(st, now);
        continue;
      }
      st.target = t;
      st.snap = dragging;
      st.mesh.userData.queueIdx = t.queueIdx;
      const tex = this.textureFor(t.record, t.entry);
      st.mat.map = tex.main;
      st.reflMat.map = tex.refl;
      const moved =
        st.to.x !== to.x || st.to.y !== to.y || st.to.scale !== to.scale || st.to.tilt !== to.tilt || st.to.opacity !== to.opacity;
      if (moved) {
        st.from = { ...st.cur };
        st.to = to;
        st.t0 = now;
      }
    }
    for (const [id, st] of this.cards) {
      if (!seen.has(id)) {
        this.group.remove(st.mesh);
        this.group.remove(st.shadow);
        this.reflScene.remove(st.refl);
        st.mat.dispose();
        st.shadowMat.dispose();
        st.reflMat.dispose();
        this.cards.delete(id);
      }
    }
  }

  /** Screen-transition phase of the now-playing container (UI_SPEC §1):
   * "dim" scales/fades like .nowplaying.dim, "enter" replays fadeUp. */
  setPhase(phase: "enter" | "dim" | undefined, now: number): void {
    this.phaseFrom = { ...this.phaseCur };
    this.phaseT0 = now;
    if (phase === "dim") {
      this.phaseTo = { s: tokens.layout.np.dim.scale, o: tokens.layout.np.dim.opacity, y: 0 };
      this.phaseEase = SCREEN_EASE;
      this.phaseDur = tokens.motion.enterNowPlayingMs;
    } else if (phase === "enter") {
      // fadeUp: from opacity 0 + translateY(1.2dvh) to normal.
      this.phaseCur = { s: 1, o: 0, y: 0.012 };
      this.phaseFrom = { ...this.phaseCur };
      this.phaseTo = { s: 1, o: 1, y: 0 };
      this.phaseEase = EASE_OUT;
      this.phaseDur = tokens.motion.enterNowPlayingMs;
    } else {
      this.phaseTo = { s: 1, o: 1, y: 0 };
      this.phaseEase = SCREEN_EASE;
      this.phaseDur = tokens.motion.enterNowPlayingMs;
    }
  }

  /** Proxy registration: invisible DOM cards whose inline --np-* custom
   * properties and opacity this loop drives, keeping renderCardLayer()
   * (the water reflection bridge) aligned with the 3D meshes. Proxies may
   * register before or after their target exists. */
  setProxyFor(id: number, el: HTMLElement | null): void {
    const st = this.cards.get(id);
    if (st) st.proxy = el;
    if (el) this.proxyById.set(id, el);
    else this.proxyById.delete(id);
  }
  private proxyById = new Map<number, HTMLElement>();
  /** Canvas height (CSS px): the DOM box-shadow is fixed px, so its
   * world-space margins depend on the viewport height. */
  private viewH = 720;
  private shadowTex: THREE.CanvasTexture | null = null;

  /** Blurred-rect texture reproducing the DOM `.np-track img` box-shadow
   * (0 8px 40px rgba(0,0,0,0.6)). Rebuilt on resize: the blur radius is
   * fixed CSS px (scaled only by the card's own transform scale), so its
   * fraction of the card plane changes with viewport height. The inner
   * rect is the card footprint; the y-offset lives in the mesh position. */
  private buildShadowTex(): void {
    const np = tokens.layout.np;
    const p = 40 / this.viewH / np.size; // blur margin in card-local units
    const S = 256;
    const c = document.createElement("canvas");
    c.width = S;
    c.height = S;
    const ctx = c.getContext("2d")!;
    const enlarge = 1 + 2 * p;
    const cardPx = S / enlarge;
    // CSS blur radius 40px ≈ Gaussian σ 20px (same scale path as p).
    const sigmaPx = ((20 / this.viewH / np.size) * S) / enlarge;
    ctx.filter = `blur(${sigmaPx.toFixed(2)}px)`;
    ctx.fillStyle = "rgba(0,0,0,0.6)";
    const m0 = (S - cardPx) / 2;
    ctx.fillRect(m0, m0, cardPx, cardPx);
    this.shadowTex?.dispose();
    this.shadowTex = new THREE.CanvasTexture(c);
    for (const st of this.cards.values()) st.shadowMat.map = this.shadowTex;
  }

  /** Advance tweens and write meshes + proxies. Called from the scene rAF
   * loop BEFORE renderCardLayer, so reflections use the same values. */
  update(now: number): void {
    // Phase (group-level) tween.
    const pp = Math.min(1, (now - this.phaseT0) / this.phaseDur);
    const pe = this.phaseEase(pp);
    this.phaseCur = {
      s: this.phaseFrom.s + (this.phaseTo.s - this.phaseFrom.s) * pe,
      o: this.phaseFrom.o + (this.phaseTo.o - this.phaseFrom.o) * pe,
      y: this.phaseFrom.y + (this.phaseTo.y - this.phaseFrom.y) * pe,
    };
    // CSS container transform scales around the viewport center: world
    // pivot (0, 0.45 − 0.5) = (0, −0.05).
    const gs = this.phaseCur.s;
    this.group.scale.set(gs, gs, gs);
    this.group.position.set(0, -0.05 * (1 - gs) - this.phaseCur.y, 0);

    const dur = tokens.motion.npStepMs;
    for (const st of this.cards.values()) this.apply(st, now, dur);
  }

  private apply(st: CardState, now: number, dur = tokens.motion.npStepMs): void {
    const p = Math.min(1, (now - st.t0) / dur);
    const e = st.snap ? 1 : STEP_EASE(p); // drag: track instantly (CSS transition:none)
    const c = st.cur;
    const f = st.from;
    const t = st.to;
    c.x = f.x + (t.x - f.x) * e;
    c.y = f.y + (t.y - f.y) * e;
    c.scale = f.scale + (t.scale - f.scale) * e;
    c.tilt = f.tilt + (t.tilt - f.tilt) * e;
    c.opacity = f.opacity + (t.opacity - f.opacity) * e;

    const np = tokens.layout.np;
    // tiltFix derived from the INSTANTANEOUS tilt (same rule as the CSS
    // transform: scaleX is computed from --np-tilt every frame), so the
    // projected width never leads the height mid-morph.
    const rad = (c.tilt * Math.PI) / 180;
    const fix = Math.min(np.tiltFixMax, 1 + (1 / Math.cos(rad) - 1) * np.tiltFix);
    const m = st.mesh;
    m.position.set(c.x - 0.5 * this.camera.aspect, ORIGIN_Y - c.y, 0);
    m.rotation.y = rad;
    // Unit plane (PlaneGeometry(1,1)) scaled to the card's world size:
    // np.size viewport-heights at scale 1, times the slot scale and the
    // yaw foreshortening compensation (identical factorization to CSS:
    // scale(s) rotateY(t) scaleX(fix)).
    m.scale.set(np.size * c.scale * fix, np.size * c.scale, 1);
    const order = 10 - Math.abs(st.target.k);
    m.renderOrder = order;
    st.mat.opacity = c.opacity * this.phaseCur.o;
    st.reflMat.opacity = st.mat.opacity;

    // Reflection clone transform (Phase 3): the card's world matrix
    // mirrored + squashed about the card's OWN bottom edge — identical
    // semantics to the old renderCardLayer scrape (base-anchored mirror,
    // water.cardReflect squash, far-first occlusion via renderOrder), but
    // derived from the real 3D transform so it follows every tween/drag
    // frame with true perspective and yaw.
    m.updateWorldMatrix(true, false); // includes the group phase transform
    this._rv.set(0, -0.5, 0).applyMatrix4(m.matrixWorld); // base y (world)
    const yb = this._rv.y;
    const cr = tokens.water.cardReflect;
    // y′ = (1+cr)·yb − cr·y  (mirror about yb, squash by cr):
    this._rm.makeScale(1, -cr, 1);
    this._rm.setPosition(0, (1 + cr) * yb, 0);
    st.refl.matrix.multiplyMatrices(this._rm, m.matrixWorld);
    st.refl.matrixWorldNeedsUpdate = true;
    st.refl.renderOrder = order;

    // Shadow plane: same transform, enlarged by the blur margin and
    // offset down by the shadow's y-offset. DOM box-shadow is 0 8px 40px
    // rgba(0,0,0,.6): CSS renders the shadow in the element's local box
    // and the element's transform scale(s) scales it, so at card scale s
    // the world offset is 8·s/H and the blur margin 40·s/H — both in
    // card-LOCAL units (40/H/np.size), independent of s. Drawn just
    // before its card (fractional renderOrder keeps the pair at the same
    // stack level, matching DOM shadow-behind-element order).
    const sh = st.shadow;
    const pad = 40 / this.viewH / np.size;
    sh.position.set(m.position.x, m.position.y - (8 / this.viewH) * c.scale, 0);
    sh.rotation.y = rad;
    sh.scale.set(m.scale.x * (1 + 2 * pad), m.scale.y * (1 + 2 * pad), 1);
    sh.renderOrder = order - 0.01;
    st.shadowMat.opacity = c.opacity * this.phaseCur.o;

    // Drive the DOM proxy with the same values (automation anchor:
    // geometry JSONs + DOM-rect fallback; no longer the reflection feed).
    const el = st.proxy;
    if (el) {
      el.style.setProperty("--np-x", `${c.x * 100}dvh`);
      el.style.setProperty("--np-y", `${c.y * 100}dvh`);
      el.style.setProperty("--np-scale", `${c.scale}`);
      el.style.setProperty("--np-tilt", `${c.tilt}deg`);
      el.style.opacity = `${c.opacity}`;
    }
  }

  /** Artwork texture cache keyed by record id: one GPU texture per album
   * (plus a raw-sampling reflection variant sharing it), reused across
   * navigation; async decode, safe across unmount. */
  private textureFor(rec: LibraryRecord, entry: CarouselEntry): { main: THREE.Texture; refl: THREE.Texture } {
    if (!rec.artwork || rec.artwork.length === 0) {
      let pair = this.placeholderTex.get(entry);
      if (!pair) {
        const main = new THREE.CanvasTexture(placeholderTexture(entry));
        main.colorSpace = THREE.SRGBColorSpace;
        pair = { main, refl: rawVariant(main) };
        this.placeholderTex.set(entry, pair);
      }
      return pair;
    }
    const cached = this.textures.get(rec.id);
    if (cached) {
      // LRU touch: re-insert so this entry becomes the most recent.
      this.textures.delete(rec.id);
      this.textures.set(rec.id, cached);
      return cached;
    }
    const tex = new THREE.Texture();
    tex.colorSpace = THREE.SRGBColorSpace;
    // three r187 skips UNPACK_FLIP_Y_WEBGL for ImageBitmap sources, so the
    // bitmap's top row would land at v=0 (the plane's bottom edge) and the
    // artwork would read upside down. Flip through the UV transform instead
    // (v' = 1 − v): correct for the ImageBitmap path, and flipY=false keeps
    // the <img> fallback path from double-flipping.
    tex.flipY = false;
    tex.wrapS = THREE.ClampToEdgeWrapping;
    tex.wrapT = THREE.ClampToEdgeWrapping;
    tex.repeat.y = -1;
    tex.offset.y = 1;
    const refl = rawVariant(tex);
    this.textures.set(rec.id, { main: tex, refl });
    this.evictTextures();
    const bytes = rec.artwork.slice().buffer;
    const finish = (img: TexImageSource): void => {
      if (this.disposed) return;
      tex.image = img;
      // object-fit: cover onto the square card (DOM `.np-track img`):
      // crop the overflowing axis so the artwork fills the card exactly.
      // Combined with the flip (repeat.y = −1): v′ = offset + repeat·v.
      const iw = (img as ImageBitmap).width;
      const ih = (img as ImageBitmap).height;
      if (iw > 0 && ih > 0 && iw !== ih) {
        if (ih > iw) {
          const f = iw / ih;
          tex.repeat.y = -f;
          tex.offset.y = (1 + f) / 2;
        } else {
          const f = ih / iw;
          tex.repeat.x = f;
          tex.offset.x = (1 - f) / 2;
        }
      }
      // The reflection variant shares the Source (one GPU upload) but
      // carries its own UV transform — keep them in lockstep.
      refl.repeat.copy(tex.repeat);
      refl.offset.copy(tex.offset);
      tex.needsUpdate = true;
      refl.needsUpdate = true;
    };
    if (typeof createImageBitmap === "function") {
      void createImageBitmap(new Blob([bytes], { type: "image/*" }))
        .then(finish)
        .catch(() => this.loadViaImage(bytes, finish));
    } else {
      this.loadViaImage(bytes, finish);
    }
    return { main: tex, refl };
  }

  /** LRU eviction for the artwork cache: drop (and dispose) the least
   * recently used texture pairs once the cap is exceeded. Pairs still
   * mapped by a live card are skipped — eviction only ever frees artwork
   * that is off-screen, so a visible card can never lose its texture. */
  private evictTextures(): void {
    if (this.textures.size <= Cards3D.TEX_CACHE_MAX) return;
    const used = new Set<THREE.Texture>();
    for (const st of this.cards.values()) if (st.mat.map) used.add(st.mat.map);
    for (const [id, pair] of this.textures) {
      if (this.textures.size <= Cards3D.TEX_CACHE_MAX) break;
      if (used.has(pair.main)) continue;
      pair.main.dispose();
      pair.refl.dispose();
      this.textures.delete(id);
    }
  }

  /** Fallback decode path (no createImageBitmap): object URL + <img>. */
  private loadViaImage(bytes: ArrayBuffer, finish: (img: HTMLImageElement) => void): void {
    const url = URL.createObjectURL(new Blob([bytes], { type: "image/*" }));
    const img = new Image();
    img.onload = () => {
      finish(img);
      URL.revokeObjectURL(url);
    };
    img.onerror = () => URL.revokeObjectURL(url);
    img.src = url;
  }

  /** Raycast a client-space point onto the card planes (§8): returns the
   * queue index of the front-most hit card, or null. */
  hitTest(clientX: number, clientY: number): number | null {
    const w = window.innerWidth;
    const h = window.innerHeight;
    const ndc = new THREE.Vector2((clientX / w) * 2 - 1, -((clientY / h) * 2 - 1));
    const rc = new THREE.Raycaster();
    rc.setFromCamera(ndc, this.camera);
    const hits = rc.intersectObjects(this.group.children, false);
    for (const hit of hits) {
      const idx = hit.object.userData.queueIdx as number | undefined;
      const st = [...this.cards.values()].find((c) => c.mesh === hit.object);
      if (idx !== undefined && st && st.cur.opacity > 0.05) return idx;
    }
    return null;
  }

  /** Automation snapshot (window.__moodwave.cards3d): world + projected
   * screen-space state of every visible card, for the Playwright gates. */
  snapshot(): {
    mode: "three";
    selected: number | null;
    cacheSize: number;
    cards: {
      queueIdx: number;
      k: number;
      position: { x: number; y: number; z: number };
      rotationY: number;
      scale: number;
      opacity: number;
      rect: { x: number; y: number; w: number; h: number };
    }[];
  } {
    const w = window.innerWidth;
    const h = window.innerHeight;
    const cards = [...this.cards.values()].map((st) => {
      const m = st.mesh;
      let minX = Infinity;
      let minY = Infinity;
      let maxX = -Infinity;
      let maxY = -Infinity;
      for (const [cx, cy] of [
        [-0.5, -0.5],
        [0.5, -0.5],
        [0.5, 0.5],
        [-0.5, 0.5],
      ]) {
        const v = new THREE.Vector3(cx, cy, 0);
        m.localToWorld(v);
        v.project(this.camera);
        const px = (v.x * 0.5 + 0.5) * w;
        const py = (1 - (v.y * 0.5 + 0.5)) * h;
        minX = Math.min(minX, px);
        maxX = Math.max(maxX, px);
        minY = Math.min(minY, py);
        maxY = Math.max(maxY, py);
      }
      return {
        queueIdx: st.target.queueIdx,
        k: st.target.k,
        position: { x: m.position.x, y: m.position.y, z: m.position.z },
        rotationY: m.rotation.y,
        scale: st.cur.scale,
        opacity: st.cur.opacity,
        rect: { x: minX, y: minY, w: maxX - minX, h: maxY - minY },
      };
    });
    const sel = [...this.cards.values()].find((c) => c.target.k === 0);
    return { mode: "three", selected: sel ? sel.target.queueIdx : null, cards, cacheSize: this.textures.size };
  }

  /** Render the card pass (called by Scene3D after the water pass with
   * autoClear off, same context). */
  render(renderer: THREE.WebGLRenderer): void {
    if (this.cards.size === 0) return;
    renderer.render(this.scene, this.camera);
  }

  /** Render the reflection layer (Phase 3) into `rt` (called by Scene3D
   * BEFORE the water pass, same context/renderer; autoClear must be on so
   * the target starts transparent). The camera's view offset is in
   * ratios, so the CSS-px-sized frustum projects identically into the
   * device-px target. */
  renderReflection(renderer: THREE.WebGLRenderer, rt: THREE.WebGLRenderTarget): void {
    renderer.setRenderTarget(rt);
    renderer.render(this.reflScene, this.camera); // clears (autoClear) to transparent
    renderer.setRenderTarget(null);
  }

  clear(): void {
    for (const st of this.cards.values()) {
      this.group.remove(st.mesh);
      this.group.remove(st.shadow);
      this.reflScene.remove(st.refl);
      st.mat.dispose();
      st.shadowMat.dispose();
      st.reflMat.dispose();
    }
    this.cards.clear();
  }

  dispose(): void {
    this.disposed = true;
    this.clear();
    for (const t of this.textures.values()) {
      t.main.dispose();
      t.refl.dispose();
    }
    for (const t of this.placeholderTex.values()) {
      t.main.dispose();
      t.refl.dispose();
    }
    this.shadowTex?.dispose();
    this.shadowTex = null;
    this.textures.clear();
    this.placeholderTex.clear();
    this.geo.dispose();
  }
}

/** The singleton shared by NowPlaying (targets), Scene.tsx (frames) and
 * scene3d.ts (render pass). */
export const npCards = new Cards3D();
