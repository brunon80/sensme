// Phase 4 lifecycle probe: GPU/JS resource accounting under stress.
//  A) artwork texture cache: import 40 copies of the REAL APIC-tagged
//     fixture (distinct paths → distinct records → distinct textures),
//     cycle through all of them, assert the LRU cap holds (three.js
//     texture count stays bounded, no growth per lap).
//  B) resize/DPR churn: repeated viewport changes (RT setSize + shadow tex
//     rebuild) — counts must stay flat.
//  C) JS heap via CDP Performance metrics before/after the stress.
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";
const here = path.dirname(fileURLToPath(import.meta.url));
const FIXTURE = path.join(here, "..", "..", "fixtures/formats/03 Ghost Of Days Gone By.mp3");
const N = +(process.env.TRACKS ?? "40");

const fixtureBytes = fs.readFileSync(FIXTURE);
const fxServer = http.createServer((_req, res) => {
  res.setHeader("Access-Control-Allow-Origin", "*");
  res.setHeader("Content-Type", "audio/mpeg");
  res.end(fixtureBytes);
});
await new Promise((r) => fxServer.listen(4175, "127.0.0.1", r));

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
const cdp = await page.context().newCDPSession(page);
await cdp.send("Performance.enable");
const heapMB = async () => {
  const { metrics } = await cdp.send("Performance.getMetrics");
  const m = metrics.find((x) => x.name === "JSHeapUsedSize");
  return m ? +(m.value / 1048576).toFixed(1) : null;
};
const errs = [];
page.on("console", (m) => m.type() === "error" && errs.push(m.text()));
page.on("pageerror", (e) => errs.push(String(e)));
await page.goto(URL, { waitUntil: "load" });
await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.algorithmVersion, null, { timeout: 20000 });
await page.evaluate(async () => {
  const db = await new Promise((res, rej) => { const q = indexedDB.open("moodwave", 1); q.onsuccess = () => res(q.result); q.onerror = () => rej(q.error); });
  for (const s of ["tracks", "audio"]) await new Promise((res, rej) => { const t = db.transaction(s, "readwrite"); t.objectStore(s).clear(); t.oncomplete = res; t.onerror = () => rej(t.error); });
});
const snap = async () => ({
  scene: await page.evaluate(() => window.__moodwave.scene?.() ?? null),
  cards: await page.evaluate(() => { const s = window.__moodwave.cards3d?.(); return s ? { cacheSize: s.cacheSize, live: s.cards?.length } : null; }),
  heapMB: await heapMB(),
});

console.log(`importing ${N}x tagged fixture (full WASM analysis, slow)...`);
await page.evaluate(async (N) => {
  const blob = await (await fetch("http://127.0.0.1:4175/track.mp3")).blob();
  const items = [];
  for (let i = 0; i < N; i++) items.push({ file: new File([blob], `tone${i}.mp3`, { type: "audio/mpeg" }), path: `tone${i}.mp3` });
  await window.__moodwave.importFiles(items, () => {});
}, N);
await page.clock.install({ time: new Date("2026-06-01T07:30:00") });
await page.reload({ waitUntil: "load" });
await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 30000 });
await page.waitForTimeout(1500);
const t0 = await snap();

// A) cycle through all 40 tracks forward then back; sample GPU texture
// count + JS cache size + live card count after each lap.
const laps = [];
for (const dir of ["ArrowRight", "ArrowLeft"]) {
  for (let i = 0; i < N; i++) await page.keyboard.press(dir);
  await page.waitForTimeout(2000);
  const s = await page.evaluate(() => window.__moodwave.cards3d?.());
  laps.push({ textures: (await snap()).scene?.textures, cacheSize: s?.cacheSize, liveCards: s?.cards?.length });
}

// B) resize + DPR churn.
for (let i = 0; i < 6; i++) {
  for (const [w, h] of [[480, 272], [1920, 1080], [960, 544]]) {
    await page.setViewportSize({ width: w, height: h });
    await page.waitForTimeout(150);
  }
}
await page.waitForTimeout(600);
const t1 = await snap();

// C) card churn: enter/exit now-playing (dim/enter phase tweens).
for (let i = 0; i < 10; i++) {
  await page.keyboard.press("Escape");
  await page.waitForTimeout(150);
  await page.keyboard.press("Enter");
  await page.waitForTimeout(150);
}
await page.waitForTimeout(600);
const t2 = await snap();

const result = { afterBoot: t0, textureCountByLap: laps, afterResizeChurn: t1, afterPhaseChurn: t2, errors: errs };
fs.writeFileSync(path.join(here, `lifecycle${N === 40 ? "" : `-${N}`}.json`), JSON.stringify(result, null, 1));
console.log(JSON.stringify(result, null, 1));
fxServer.close();
await browser.close();
