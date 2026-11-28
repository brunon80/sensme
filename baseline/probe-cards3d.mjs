// Phase 2 calibration probe: verify the Three.js card renderer's projected
// rects against the Phase 0 baseline table at 1280x720 (selected 427x453,
// slot1 244x246, slot2 186x189, slot3 151x153) and dump the snapshot.
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
page.on("console", (m) => { if (m.type() === "error") console.log("[console]", m.text()); });
page.on("pageerror", (e) => console.log("[pageerror]", e));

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

const snap = await page.evaluate(() => window.__moodwave.cards3d());
console.log(JSON.stringify(snap, null, 2));
const proxy = await page.evaluate(() =>
  [...document.querySelectorAll(".np-track")].map((t) => {
    const r = t.getBoundingClientRect();
    return { idx: t.dataset.npIdx, x: +r.x.toFixed(1), y: +r.y.toFixed(1), w: +r.width.toFixed(1), h: +r.height.toFixed(1) };
  })
);
console.log("proxy rects:", JSON.stringify(proxy));
await page.screenshot({ path: "baseline/probe-cards3d.png" });
await browser.close();
