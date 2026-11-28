// Localize pixel diffs into a grid to identify what region changed.
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "apps/web/package.json"))("playwright");
const here = path.dirname(fileURLToPath(import.meta.url));

const [fa, fb] = process.argv.slice(2);
const browser = await chromium.launch();
const page = await browser.newPage();
const out = await page.evaluate(
  async ([a, b]) => {
    const load = async (b64) => {
      const img = await new Promise((res, rej) => { const i = new Image(); i.onload = () => res(i); i.onerror = rej; i.src = "data:image/png;base64," + b64; });
      const cv = document.createElement("canvas");
      cv.width = img.width;
      cv.height = img.height;
      cv.getContext("2d").drawImage(img, 0, 0);
      return cv.getContext("2d").getImageData(0, 0, img.width, img.height);
    };
    const A = await load(a);
    const B = await load(b);
    const W = A.width;
    const H = A.height;
    const GX = 8;
    const GY = 6;
    const cells = [];
    for (let gy = 0; gy < GY; gy++) {
      const row = [];
      for (let gx = 0; gx < GX; gx++) {
        let sum = 0;
        let n = 0;
        for (let y = Math.floor((gy * H) / GY); y < Math.floor(((gy + 1) * H) / GY); y += 2) {
          for (let x = Math.floor((gx * W) / GX); x < Math.floor(((gx + 1) * W) / GX); x += 2) {
            const i = (y * W + x) * 4;
            sum += (Math.abs(A.data[i] - B.data[i]) + Math.abs(A.data[i + 1] - B.data[i + 1]) + Math.abs(A.data[i + 2] - B.data[i + 2])) / 3;
            n++;
          }
        }
        row.push(Math.round(sum / n));
      }
      cells.push(row);
    }
    return cells;
  },
  [readFileSync(fa).toString("base64"), readFileSync(fb).toString("base64")],
);
for (const row of out) console.log(row.map((v) => String(v).padStart(4)).join(""));
await browser.close();
