// Determine the exact texture mapping: sample the big card's edge midpoints
// in the Phase 2 screenshot and the artwork bitmap's edge midpoints.
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "apps/web/package.json"))("playwright");

const here = path.dirname(fileURLToPath(import.meta.url));
const browser = await chromium.launch();
const page = await browser.newPage();

async function sampleFile(f, pts) {
  const b64 = readFileSync(f).toString("base64");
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
      return pts.map(([x, y, l]) => {
        const d = ctx.getImageData(Math.round(x), Math.round(y), 1, 1).data;
        return `${l}=${d[0]},${d[1]},${d[2]}`;
      });
    },
    [b64, pts],
  );
}

// card rect (78,141,427,453): edge midpoints, 12px inside the bbox
const shotPts = [
  [90, 367, "L"],
  [493, 367, "R"],
  [291, 153, "T"],
  [291, 582, "B"],
];
// bitmap 489x500: edge midpoints, 12px inside
const bmpPts = [
  [12, 250, "L"],
  [477, 250, "R"],
  [244, 12, "T"],
  [244, 488, "B"],
];
console.log("shot :", (await sampleFile(path.join(here, "phase2/shots/02-normal-selected.png"), shotPts)).join("  "));
console.log("cover:", (await sampleFile("/tmp/cover.jpg", bmpPts)).join("  "));
await browser.close();
