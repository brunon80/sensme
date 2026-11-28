// Phase 4 StrictMode probe: the DEV build runs React StrictMode's
// double-effect (Scene3D create → dispose → create on mount). Verify the
// remount cycle leaves a valid scene: no GL/console errors, diagnostics
// alive, cards rendering, reflection pixels non-blank.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "apps/web/package.json"))("playwright");
const URL = process.env.STRICT_URL ?? "http://127.0.0.1:5173/";
const here = path.dirname(fileURLToPath(import.meta.url));

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
const errs = [];
page.on("console", (m) => m.type() === "error" && errs.push(m.text()));
page.on("pageerror", (e) => errs.push(String(e)));
await page.goto(URL, { waitUntil: "load" });
await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.algorithmVersion, null, { timeout: 30000 });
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
await page.clock.install({ time: new Date("2026-06-01T07:30:00") });
await page.reload({ waitUntil: "load" });
await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 30000 });
await page.waitForTimeout(1500);

const scene = await page.evaluate(() => window.__moodwave.scene?.());
const cards = await page.evaluate(() => window.__moodwave.cards3d?.());
const buf = await page.screenshot({ path: path.join(here, "strictmode.png") });
const refl = await page.evaluate(
  async (b64) => {
    const img = await new Promise((res, rej) => { const i = new Image(); i.onload = () => res(i); i.onerror = rej; i.src = "data:image/png;base64," + b64; });
    const cv = document.createElement("canvas");
    cv.width = img.width;
    cv.height = img.height;
    const ctx = cv.getContext("2d");
    ctx.drawImage(img, 0, 0);
    return [[640, 300], [290, 620]].map(([x, y]) => [...ctx.getImageData(x, y, 1, 1).data].slice(0, 3));
  },
  buf.toString("base64"),
);
const result = { scene, liveCards: cards?.cards?.length, refl, errors: errs };
fs.writeFileSync(path.join(here, "strictmode.json"), JSON.stringify(result, null, 1));
console.log(JSON.stringify(result));
await browser.close();
