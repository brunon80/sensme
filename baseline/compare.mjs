// Phase comparison: pixel-diff screenshots in two capture dirs.
// Usage: node baseline/compare.mjs baseline/shots baseline/phase1/shots
// Reports mean/max absolute RGB error for the region ABOVE the waterline
// (static backdrop: must be near-identical) and BELOW it (animated water:
// differs by wave phase, so only sanity-magnitude is expected).
import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.join(here, "..");
const { chromium } = createRequire(path.join(repo, "apps/web/package.json"))("playwright");

const [dirA, dirB] = process.argv.slice(2);
if (!dirA || !dirB) {
  console.error("usage: node baseline/compare.mjs <dirA> <dirB>");
  process.exit(2);
}
const A = path.resolve(dirA);
const B = path.resolve(dirB);
const WATERLINE = 0.55; // layout.waterlineY

const shared = readdirSync(A).filter((f) => f.endsWith(".png") && readdirSync(B).includes(f));
const browser = await chromium.launch();
const page = await browser.newPage();

async function diff(name) {
  const a = readFileSync(path.join(A, name)).toString("base64");
  const b = readFileSync(path.join(B, name)).toString("base64");
  return page.evaluate(
    async ([a, b, wl]) => {
      const load = (s) =>
        new Promise((res, rej) => {
          const i = new Image();
          i.onload = () => res(i);
          i.onerror = rej;
          i.src = "data:image/png;base64," + s;
        });
      const [ia, ib] = await Promise.all([load(a), load(b)]);
      if (ia.width !== ib.width || ia.height !== ib.height) return { sizeMismatch: `${ia.width}x${ia.height} vs ${ib.width}x${ib.height}` };
      const cv = document.createElement("canvas");
      cv.width = ia.width;
      cv.height = ia.height;
      const ctx = cv.getContext("2d");
      const grab = (img, y0, y1) => {
        ctx.clearRect(0, 0, cv.width, cv.height);
        ctx.drawImage(img, 0, 0);
        return ctx.getImageData(0, y0, cv.width, y1 - y0).data;
      };
      const ySplit = Math.round(cv.height * wl);
      const region = (y0, y1) => {
        const da = grab(ia, y0, y1);
        const db = grab(ib, y0, y1);
        let sum = 0, max = 0, n = 0;
        for (let i = 0; i < da.length; i += 4) {
          for (let k = 0; k < 3; k++) {
            const d = Math.abs(da[i + k] - db[i + k]);
            sum += d;
            if (d > max) max = d;
          }
          n += 3;
        }
        return { mean: +(sum / n).toFixed(3), max };
      };
      return { above: region(0, ySplit), below: region(ySplit, cv.height) };
    },
    [a, b, WATERLINE],
  );
}

console.log("shot                                  above-water (mean/max)   below-water (mean/max)");
for (const f of shared) {
  const r = await diff(f);
  if (r.sizeMismatch) {
    console.log(`${f.padEnd(38)} SIZE MISMATCH ${r.sizeMismatch}`);
    continue;
  }
  console.log(
    `${f.padEnd(38)} ${String(r.above.mean).padStart(7)} / ${String(r.above.max).padStart(3)}      ${String(r.below.mean).padStart(7)} / ${String(r.below.max).padStart(3)}`,
  );
}
await browser.close();
