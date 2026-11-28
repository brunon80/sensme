// Isolate the artwork decode path: compare createImageBitmap vs <img>
// decode of the same APIC bytes, and report bitmap dims + sampled pixels.
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
await page.goto(URL, { waitUntil: "load" });
await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.algorithmVersion, null, { timeout: 20000 });
import { readFileSync } from "node:fs";
const mp3 = readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "fixtures/formats/03 Ghost Of Days Gone By.mp3"));
const js = mp3.indexOf(Buffer.from([0xff, 0xd8, 0xff]));
const je = mp3.indexOf(Buffer.from([0xff, 0xd9]), js);
const b64 = mp3.subarray(js, je + 2).toString("base64");
const out = await page.evaluate(async (b64) => {
  const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)).buffer;
  const bm = await createImageBitmap(new Blob([bytes], { type: "image/*" }));
  const url = URL.createObjectURL(new Blob([bytes], { type: "image/*" }));
  const img = await new Promise((res, rej) => {
    const i = new Image();
    i.onload = () => res(i);
    i.onerror = rej;
    i.src = url;
  });
  const grab = (src) => {
    const c = document.createElement("canvas");
    c.width = 64;
    c.height = 64;
    const x = c.getContext("2d");
    x.drawImage(src, 0, 0, 64, 64);
    const px = (x2, y2) => [...x.getImageData(x2, y2, 1, 1).data].slice(0, 3);
    return { tl: px(4, 4), tr: px(59, 4), bl: px(4, 59), br: px(59, 59) };
  };
  return {
    bitmap: { w: bm.width, h: bm.height, corners: grab(bm) },
    imgEl: { w: img.naturalWidth, h: img.naturalHeight, corners: grab(img) },
  };
}, b64);
console.log(JSON.stringify(out, null, 2));
await browser.close();
