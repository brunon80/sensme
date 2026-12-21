// Easing/interpolation consistency gate for mid-transition states.
// For each mid-transition reference snapshot, solve the eased progress e
// from the k=0 card's scale (0.55 -> 0.72 linear in e), then verify every
// card's every field equals from + (to-from)*e, with from/to taken from
// the reference's own idle and pending snapshots (linear-in-e is the
// reference's own interpolation law; the easing curve only maps time->e).
import { readFileSync } from "node:fs";

const OUT = "/home/bruno/projects/sensme/apps/macroquad/shots";
const read = (n) => JSON.parse(readFileSync(`${OUT}/ref_${n}.json`, "utf8")).snap;
const idle = read("idle");
const pend = read("pending");

function endpoints(snap, k) {
  const c = snap.cards.find((x) => x.k === k);
  return c;
}

for (const state of ["nav25", "nav50"]) {
  const mid = read(state);
  const k0 = mid.cards.find((c) => c.k === 0);
  const e = (k0.scale - 0.55) / (0.72 - 0.55);
  console.log(`\n== ${state}: eased progress e = ${e.toFixed(4)} (frame-quantized)`);
  let worst = 0;
  for (const mc of mid.cards) {
    const a = endpoints(idle, mc.k === -1 ? 0 : mc.k + 1); // pre-transition slot of this card
    // identity by queueIdx, not k: find the same card in idle/pending
    const from = idle.cards.find((c) => c.queueIdx === mc.queueIdx);
    const to = pend.cards.find((c) => c.queueIdx === mc.queueIdx);
    if (!from || !to) {
      console.log(`  q=${mc.queueIdx}: endpoint missing (new card) — skipped`);
      continue;
    }
    const lerp = (x, y) => x + (y - x) * e;
    const checks = [
      ["pos.x", mc.position.x, lerp(from.position.x, to.position.x)],
      ["pos.y", mc.position.y, lerp(from.position.y, to.position.y)],
      ["rotY", mc.rotationY, lerp(from.rotationY, to.rotationY)],
      ["scale", mc.scale, lerp(from.scale, to.scale)],
      ["opacity", mc.opacity, lerp(from.opacity, to.opacity)],
    ];
    const bad = checks.filter(([, x, y]) => Math.abs(x - y) > 0.01);
    const dmax = Math.max(...checks.map(([, x, y]) => Math.abs(x - y)));
    worst = Math.max(worst, dmax);
    console.log(`  q=${mc.queueIdx} k=${mc.k}: maxΔ=${dmax.toFixed(5)} ${bad.length ? bad.map(([n, x, y]) => `${n} ${x.toFixed(4)}≠${y.toFixed(4)}`).join("; ") : "OK"}`);
  }
  console.log(`  worst field delta at solved e: ${worst.toFixed(5)}`);
}
