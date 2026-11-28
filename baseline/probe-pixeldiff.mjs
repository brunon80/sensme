// Sample specific pixels in two screenshots to characterize the card diff.
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "apps/web/package.json"))("playwright");

const [fa, fb] = process.argv.slice(2);
const browser = await chromium.launch();
const page = await browser.newPage();
const pts = [
  [200, 300, "big card dark stone"],
  [300, 200, "big card mid"],
  [150, 500, "big card lower"],
  [520, 300, "slot1 card"],
  [700, 300, "backdrop sky"],
  [1000, 200, "backdrop tree"],
];
async function sample(f) {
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
      return pts.map(([x, y, label]) => {
        const d = ctx.getImageData(x, y, 1, 1).data;
        return { label, rgb: [d[0], d[1], d[2]] };
      });
    },
    [b64, pts],
  );
}
const a = await sample(fa);
const b = await sample(fb);
for (let i = 0; i < a.length; i++) {
  console.log(`${a[i].label.padEnd(22)} A=${a[i].rgb.join(",")}  B=${b[i].rgb.join(",")}`);
}
await browser.close();
