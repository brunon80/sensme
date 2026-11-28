// Phase 3 perf/DPR probe: measures rAF frame intervals with the 3D card
// reflection pass active (deviceScaleFactor 1 and 2), and confirms no GL
// errors after viewport changes.
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";

async function run(dsf) {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 }, deviceScaleFactor: dsf });
  const errs = [];
  page.on("console", (m) => {
    if (m.type() === "error") errs.push(m.text());
  });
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
  await page.clock.install({ time: new Date("2026-06-01T07:30:00") });
  await page.reload({ waitUntil: "load" });
  await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 20000 });
  await page.waitForTimeout(1200);
  // Frame-time sample: real rAF deltas over ~3 s (clock detached: real time).
  const stats = await page.evaluate(
    () =>
      new Promise((res) => {
        const d = [];
        let prev = performance.now();
        let n = 0;
        const tick = () => {
          const t = performance.now();
          d.push(t - prev);
          prev = t;
          if (++n < 180) requestAnimationFrame(tick);
          else {
            d.sort((a, b) => a - b);
            res({ n: d.length, mean: +(d.reduce((s, x) => s + x, 0) / d.length).toFixed(2), med: +d[d.length >> 1].toFixed(2), p95: +d[Math.floor(d.length * 0.95)].toFixed(2) });
          }
        };
        requestAnimationFrame(tick);
      }),
  );
  // Resize churn: RT reallocation path.
  for (const [w, h] of [[480, 272], [1920, 1080], [1280, 720]]) {
    await page.setViewportSize({ width: w, height: h });
    await page.waitForTimeout(300);
  }
  const snap = await page.evaluate(() => window.__moodwave.cards3d());
  console.log(`dsf=${dsf} frames:`, JSON.stringify(stats), "cards:", snap.cards?.length, "errors:", errs.length ? errs : "none");
  await browser.close();
}
await run(1);
await run(2);
