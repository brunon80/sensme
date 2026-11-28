// Phase 4 perf matrix: viewport × card-motion state × reflection on/off.
//   - frame time: real rAF deltas (includes GPU raster under SwiftShader)
//   - CPU submission: app-side perf hook (tween update + uploads + render
//     calls, synchronous JS time)
//   - memory: JS heap + three.js GPU object counts + RT/backdrop byte math
// NOTE: headless Chromium here is SwiftShader (software) — see probe-gpu.
// Absolute frame times are NOT hardware GPU numbers; the reflection
// on/off A/B delta and the CPU-side stats are the meaningful signals.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";
const here = path.dirname(fileURLToPath(import.meta.url));

const VIEWPORTS = [
  [480, 272],
  [960, 544],
  [1280, 720],
  [1920, 1080],
];

async function bootPage(dsf) {
  const browser = await chromium.launch({ args: ["--enable-precise-memory-info"] });
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 }, deviceScaleFactor: dsf });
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
  await page.clock.install({ time: new Date("2026-06-01T07:30:00") });
  await page.reload({ waitUntil: "load" });
  await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 20000 });
  await page.waitForTimeout(1500);
  return { browser, page, errs };
}

function sampleFrames(page, n = 150) {
  return page.evaluate(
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
            res({ n: d.length, mean: +avg(d).toFixed(2), p50: d[d.length >> 1], p95: d[Math.floor(d.length * 0.95)] });
          }
        };
        function avg(a) { return a.reduce((s, x) => s + x, 0) / a.length; }
        requestAnimationFrame(tick);
      }),
    n,
  );
}

async function main() {
  const out = [];
  for (const refl of [true, false]) {
    const { browser, page, errs } = await bootPage(1);
    if (refl === false) {
      // noreflect is a URL flag: reload with it.
      await page.goto(URL + "?noreflect=1", { waitUntil: "load" });
      await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 20000 });
      await page.waitForTimeout(1200);
    }
    for (const [w, h] of VIEWPORTS) {
      await page.setViewportSize({ width: w, height: h });
      await page.waitForTimeout(700);
      const mem = () =>
        page.evaluate(() => ({
          heapMB: +((performance.memory?.usedJSHeapSize ?? 0) / 1048576).toFixed(1),
          scene: window.__moodwave.scene?.() ?? null,
        }));

      // state: static (idle stack; water still animates)
      await page.waitForTimeout(800);
      const stat = await sampleFrames(page);
      const cpuStat = await page.evaluate(() => window.__moodwave.perf?.() ?? null);
      const m1 = await mem();

      // state: continuous transitions (ArrowRight every 600 ms, npStepMs=520)
      const trans = sampleFrames(page);
      const press = (async () => {
        for (let i = 0; i < 12; i++) {
          await page.keyboard.press("ArrowRight");
          await page.waitForTimeout(600);
        }
      })();
      const transRes = await trans;
      await press;
      const cpuTrans = await page.evaluate(() => window.__moodwave.perf?.() ?? null);

      // state: fractional drag (continuous pointer motion across the stack)
      const drag = sampleFrames(page);
      const mv = (async () => {
        await page.mouse.move(w / 2, h * 0.4);
        await page.mouse.down();
        for (let i = 0; i < 40; i++) await page.mouse.move(w / 2 + (i % 20) * 8, h * 0.4 + (i % 7) * 3, { steps: 2 });
        await page.mouse.up();
      })();
      const dragRes = await drag;
      await mv;
      const cpuDrag = await page.evaluate(() => window.__moodwave.perf?.() ?? null);

      const m2 = await mem();
      out.push({
        viewport: `${w}x${h}`, dpr: 1, reflection: refl,
        frames: { static: stat, transition: transRes, drag: dragRes },
        cpu: { static: cpuStat, transition: cpuTrans, drag: cpuDrag },
        mem: { before: m1, after: m2 },
      });
      console.log(`${w}x${h} refl=${refl}`, JSON.stringify({ stat: stat.mean, trans: transRes.mean, drag: dragRes.mean, cpu: cpuStat?.mean, tex: m2.scene?.textures, rt: m2.scene?.rt }));
    }
    if (errs.length) console.log("PAGE ERRORS:", errs);
    await browser.close();
  }
  fs.writeFileSync(path.join(here, "perf.json"), JSON.stringify(out, null, 1));
  console.log("wrote perf.json");
}
await main();
