// Locate the largest per-pixel diffs between two screenshots: report the
// bounding box of pixels above a threshold and a coarse 8x8 heat grid.
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "apps/web/package.json"))("playwright");

const [fa, fb] = process.argv.slice(2);
const browser = await chromium.launch();
const page = await browser.newPage();
const load = async (f) =>
  page.evaluate(async (b64) => {
    const img = await new Promise((res, rej) => {
      const i = new Image();
      i.onload = () => res(i);
      i.onerror = rej;
      i.src = "data:image/png;base64," + b64;
    });
    const cv = document.createElement("canvas");
    cv.width = img.width;
    cv.height = img.height;
    const ctx = cv.getContext("2d");
    ctx.drawImage(img, 0, 0);
    return ctx.getImageData(0, 0, cv.width, cv.height).data;
  }, readFileSync(f).toString("base64"));

const a = await load(fa);
const b = await load(fb);
const W = Math.sqrt(a.length / 4);
const H = a.length / 4 / W;
let minX = 1e9, minY = 1e9, maxX = -1, maxY = -1, count = 0;
const grid = Array.from({ length: 8 }, () => new Array(8).fill(0));
for (let y = 0; y < H; y++) {
  for (let x = 0; x < W; x++) {
    const i = (y * W + x) * 4;
    const d = Math.max(Math.abs(a[i] - b[i]), Math.abs(a[i + 1] - b[i + 1]), Math.abs(a[i + 2] - b[i + 2]));
    if (d > 60) {
      count++;
      if (x < minX) minX = x;
      if (y < minY) minY = y;
      if (x > maxX) maxX = x;
      if (y > maxY) maxY = y;
      grid[(y * 8 / H) | 0][(x * 8 / W) | 0]++;
    }
  }
}
console.log(`pixels>60: ${count}  bbox: (${minX},${minY})-(${maxX},${maxY})`);
for (const row of grid) console.log(row.map((n) => String(n).padStart(6)).join(" "));
await browser.close();
