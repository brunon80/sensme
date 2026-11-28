// Phase 4 context lifecycle probe:
//  1) simulate context loss via WEBGL_lose_context (no manual restore:
//     exercises the app's 3 s watchdog calling restoreContext),
//  2) verify no crash/console errors while lost,
//  3) verify recovery: contextLost flag clears, scene re-renders (canvas
//     non-blank), reflections come back (sampled pixel brightness),
//     cards3d snapshot still valid.
// No fake clock here: the watchdog relies on real setTimeout.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";
const here = path.dirname(fileURLToPath(import.meta.url));

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
const errs = [];
page.on("console", (m) => m.type() === "error" && errs.push(m.text()));
page.on("pageerror", (e) => errs.push(String(e)));
await page.goto(URL, { waitUntil: "load" });
await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.algorithmVersion, null, { timeout: 20000 });
await page.evaluate(async () => {
  const db = await new Promise((res, rej) => { const q = indexedDB.open("moodwave", 1); q.onsuccess = () => res(q.result); q.onerror = () => rej(q.error); });
  for (const s of ["tracks", "audio"]) await new Promise((res, rej) => { const t = db.transaction(s, "readwrite"); t.objectStore(s).clear(); t.oncomplete = res; t.onerror = () => rej(t.error); });
});
await page.evaluate(async () => {
  const blob = await (await fetch("/tone.mp3")).blob();
  const items = [];
  for (let i = 0; i < 4; i++) items.push({ file: new File([blob], `tone${i}.mp3`, { type: "audio/mpeg" }), path: `tone${i}.mp3` });
  await window.__moodwave.importFiles(items, () => {});
});
await page.reload({ waitUntil: "load" });
await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 20000 });
await page.waitForTimeout(1500);

// Sample composited pixels via a Playwright screenshot (the WebGL canvas
// has preserveDrawingBuffer off; toDataURL would be unreliable).
async function sample(tag) {
  const buf = await page.screenshot({ path: path.join(here, `ctx-${tag}.png`) });
  return page.evaluate(
    async (b64) => {
      const img = await new Promise((res, rej) => { const i = new Image(); i.onload = () => res(i); i.onerror = rej; i.src = "data:image/png;base64," + b64; });
      const cv = document.createElement("canvas");
      cv.width = img.width;
      cv.height = img.height;
      const ctx = cv.getContext("2d");
      ctx.drawImage(img, 0, 0);
      const pts = [[640, 300], [290, 620], [1000, 450]]; // card, reflection band, backdrop mirror
      return pts.map(([x, y]) => [...ctx.getImageData(x, y, 1, 1).data].slice(0, 3));
    },
    buf.toString("base64"),
  );
}

const before = await sample("before");
const sceneBefore = await page.evaluate(() => window.__moodwave.scene?.());

// Lose the context; do NOT restore manually — the app watchdog must.
await page.evaluate(() => {
  const c = document.querySelector("canvas.scene");
  const gl = c.getContext("webgl2") ?? c.getContext("webgl");
  window.__ext = gl.getExtension("WEBGL_lose_context");
  window.__ext.loseContext();
});
await page.waitForTimeout(1000);
const duringLost = await page.evaluate(() => window.__moodwave.scene?.());
const during = await sample("lost");

// Watchdog fires at 3 s; give restore + re-upload time.
await page.waitForTimeout(4000);
const afterFlag = await page.evaluate(() => window.__moodwave.scene?.());
const after = await sample("restored");
const cards = await page.evaluate(() => window.__moodwave.cards3d?.());

const result = {
  before: { pixels: before, scene: sceneBefore },
  duringLost: { pixels: during, sceneFlag: duringLost?.contextLost },
  afterRestore: { pixels: after, sceneFlag: afterFlag?.contextLost, rt: afterFlag?.rt, cards: cards?.cards?.length },
  errors: errs,
};
fs.writeFileSync(path.join(here, "context.json"), JSON.stringify(result, null, 1));
console.log(JSON.stringify(result, null, 1));
await browser.close();
