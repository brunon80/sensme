// Reference-value generator for the Rust slot-model port.
// The functions below are copied VERBATIM from
// apps/web/src/ui/NowPlaying.tsx (slotChain/slotFor/slotForFrac/cardGeom),
// with `tokens.layout.np` / `tokens.layout.waterlineY` inlined from
// contracts/design-tokens/tokens.json. Provenance: sensme @ 2531aea.
import { readFileSync } from "node:fs";
const tokens = JSON.parse(readFileSync("/home/bruno/projects/sensme/contracts/design-tokens/tokens.json", "utf8"));

function slotChain(aspect) {
  const np = tokens.layout.np;
  const rightEdge = aspect;
  const ratio = np.slots[np.slots.length - 1].scale / np.slots[np.slots.length - 2].scale;
  const scaleOf = (k) =>
    k < np.slots.length
      ? Math.max(np.minScale, np.slots[k].scale)
      : Math.max(np.minScale, np.slots[np.slots.length - 1].scale * Math.pow(ratio, k - np.slots.length + 1));
  const out = [{ centerX: np.anchorX * aspect, scale: scaleOf(0), opacity: np.slots[0].opacity }];
  for (let k = 1; ; k++) {
    const scale = scaleOf(k);
    const w = np.size * scale;
    const prevW = np.size * scaleOf(k - 1);
    const centerX = out[k - 1].centerX + (prevW + w) / 2 - np.overlap * w;
    out.push({ centerX, scale, opacity: k < np.slots.length ? np.slots[k].opacity : 1 });
    if (centerX - w / 2 >= rightEdge) break;
  }
  return out;
}

function slotFor(k, pending, slots, aspect) {
  const np = tokens.layout.np;
  if (k === 0 && pending)
    return { centerX: slots[0].centerX, scale: np.pendingScale, opacity: 1 };
  if (k >= 0 && k < slots.length) return slots[k];
  if (k === -1) return { ...np.prev, centerX: np.prev.centerX * aspect };
  return null;
}

function slotForFrac(k, pending, slots, aspect) {
  const lo = slotFor(Math.floor(k), pending, slots, aspect);
  if (Number.isInteger(k)) return lo;
  const hi = slotFor(Math.ceil(k), pending, slots, aspect);
  if (!lo || !hi) return lo ?? hi;
  const t = k - Math.floor(k);
  return {
    centerX: lo.centerX + (hi.centerX - lo.centerX) * t,
    scale: lo.scale + (hi.scale - lo.scale) * t,
    opacity: lo.opacity + (hi.opacity - lo.opacity) * t,
  };
}

function cardGeom(slot, fk, staged) {
  const np = tokens.layout.np;
  const s = slot.scale;
  const bottomNear = np.centerY + np.size / 2;
  const bottom = tokens.layout.waterlineY + (bottomNear - tokens.layout.waterlineY) * Math.pow(s, np.floorExp);
  const tilt = staged
    ? -np.tiltDeg / np.tiltRamp
    : fk <= 0
      ? np.tiltDeg * np.tiltFront
      : -np.tiltDeg * Math.min(1, fk / np.tiltRamp);
  return { centerY: bottom - (np.size * s) / 2, tilt };
}

const out = {};
for (const [name, aspect] of [["a480x272", 480 / 272], ["a16x9", 16 / 9]]) {
  const slots = slotChain(aspect);
  const chain = slots.map((s, k) => ({ k, ...s, geom: cardGeom(s, k, false) }));
  const pendingChain = slots.map((s, k) => {
    const sl = slotFor(k, true, slots, aspect);
    return { k, ...sl, geom: cardGeom(sl, k, k === 0) };
  });
  const frac = [0.25, 0.5, 0.75, 1.5, -0.5].map((f) => {
    const sl = slotForFrac(f, false, slots, aspect);
    return { f, ...sl, geom: sl ? cardGeom(sl, f, false) : null };
  });
  const prev = slotFor(-1, false, slots, aspect);
  out[name] = { aspect, nSlots: slots.length, chain, pendingChain, frac, prev };
}
console.log(JSON.stringify(out, null, 1));
