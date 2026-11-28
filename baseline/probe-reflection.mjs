// Sample reflection-region pixels across baseline / phase2 / phase3 shots.
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "apps/web/package.json"))("playwright");

const here = path.dirname(fileURLToPath(import.meta.url));
const browser = await chromium.launch();
const page = await browser.newPage();
async function sample(f, pts) {
  return page.evaluate(
    async ([b64, pts]) => {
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
      return pts.map(([x, y]) => [...ctx.getImageData(x, y, 1, 1).data].slice(0, 3));
    },
    [readFileSync(f).toString("base64"), pts],
  );
}
// Reflection band under the big card (base ~594, reflection 594→720) and
// under receding cards (bases ~455/430/415).
const pts = [
  [290, 620, ""], [290, 660, ""], [290, 700, ""],
  [560, 480, ""], [560, 520, ""], [750, 450, ""],
  [1000, 450, ""], // backdrop-only mirror (no card reflection)
];
for (const d of ["shots", "phase3/shots", "phase3-dom/shots"]) {
  const s = await sample(path.join(here, d, "02-normal-selected.png"), pts);
  console.log(d.padEnd(14), s.map((p) => p.join(",")).join(" | "));
}
await browser.close();
