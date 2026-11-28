// Phase 4: DPR-2 measurement at 1280×720 CSS (2560×1440 device px):
// RT/backdrop memory scales with device pixels; frame time under
// SwiftShader scales with raster load. Static + transition, refl on/off.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";
const here = path.dirname(fileURLToPath(import.meta.url));

async function run(refl) {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 }, deviceScaleFactor: 2 });
  const errs = [];
  page.on("pageerror", (e) => errs.push(String(e)));
  await page.goto(URL + (refl ? "" : "?noreflect=1"), { waitUntil: "load" });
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
  await page.clock.install({ time: new Date("2026-06-01T07:30:00") });
  await page.reload({ waitUntil: "load" });
  await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 20000 });
  await page.waitForTimeout(1500);
  const frames = (n = 120) =>
    page.evaluate(
      (n) =>
        new Promise((res) => {
          const d = [];
          let prev = performance.now();
          let i = 0;
          const tick = () => {
            const t = performance.now();
            if (i > 2) d.push(t - prev);
            prev = t;
            if (++i < n) requestAnimationFrame(tick);
            else {
              d.sort((a, b) => a - b);
              res({ mean: +(d.reduce((s, x) => s + x, 0) / d.length).toFixed(2), p50: d[d.length >> 1] });
            }
          };
          requestAnimationFrame(tick);
        }),
      n,
    );
  const stat = await frames();
  const trans = frames();
  const press = (async () => {
    for (let i = 0; i < 10; i++) {
      await page.keyboard.press("ArrowRight");
      await page.waitForTimeout(600);
    }
  })();
  const transRes = await trans;
  await press;
  const cpu = await page.evaluate(() => window.__moodwave.perf?.() ?? null);
  const scene = await page.evaluate(() => window.__moodwave.scene?.());
  console.log(`dpr2 refl=${refl}`, JSON.stringify({ stat: stat.mean, trans: transRes.mean, cpu: cpu?.mean, scene }));
  fs.appendFileSync(path.join(here, "dpr2.json"), JSON.stringify({ refl, stat, trans: transRes, cpu, scene, errors: errs }) + "\n");
  await browser.close();
}
await run(true);
await run(false);
