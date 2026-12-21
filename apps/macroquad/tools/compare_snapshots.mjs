// Compare PoC snapshots vs reference snapshots (Phase 2 gate).
// Reference viewport is 960x544 (2x); PoC is 480x272. Rects halved.
import { readFileSync } from "node:fs";

const OUT = "/home/bruno/projects/sensme/apps/macroquad/shots";
const states = ["idle", "nav25", "nav50", "nav100", "pending", "final"];
let worst = { name: null, field: null, delta: 0 };

for (const s of states) {
  const poc = JSON.parse(readFileSync(`${OUT}/poc_${s}.json`, "utf8"));
  const ref = JSON.parse(readFileSync(`${OUT}/ref_${s}.json`, "utf8")).snap;
  console.log(`\n== ${s}: poc ${poc.cards.length} cards / ref ${ref.cards.length} cards; selected poc=${poc.selected} ref=${ref.selected}`);
  for (const rc of ref.cards) {
    const pc = poc.cards.find((c) => c.k === rc.k);
    if (!pc) {
      console.log(`  k=${rc.k}: MISSING in poc`);
      continue;
    }
    const checks = [
      ["pos.x", pc.position.x, rc.position.x],
      ["pos.y", pc.position.y, rc.position.y],
      ["rotY", pc.rotationY, rc.rotationY],
      ["scale", pc.scale, rc.scale],
      ["opacity", pc.opacity, rc.opacity],
      ["rect.x", pc.rect.x, rc.rect.x / 2],
      ["rect.y", pc.rect.y, rc.rect.y / 2],
      ["rect.w", pc.rect.w, rc.rect.w / 2],
      ["rect.h", pc.rect.h, rc.rect.h / 2],
    ];
    const bad = checks.filter(([, a, b]) => Math.abs(a - b) > 0.01).map(([n, a, b]) => `${n}: ${a.toFixed(4)} vs ${b.toFixed(4)} (Δ${(a - b).toFixed(4)})`);
    for (const line of bad) {
      const d = Math.abs(parseFloat(line.split(" ")[1]) - parseFloat(line.split(" vs ")[1].split(" ")[0]));
      if (d > worst.delta) worst = { name: s, field: `k=${rc.k} ${line.split(":")[0]}`, delta: d };
    }
    console.log(`  k=${rc.k} (poc id ${pc.queueIdx} / ref ${rc.queueIdx}): ${bad.length ? bad.join("; ") : "OK"}`);
  }
}
console.log(`\nworst delta: ${worst.name} ${worst.field} = ${worst.delta.toFixed(4)}`);
