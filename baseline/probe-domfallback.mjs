// Rollback flag check (?domcards=1): DOM cards must stay visible (no
// np-proxy), clicks must go through the DOM onClick (no raycast), and the
// snapshot must report mode "dom".
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/?domcards=1";

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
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
await page.waitForTimeout(1200);

const state = await page.evaluate(() => {
  const snap = window.__moodwave.cards3d();
  const cards = [...document.querySelectorAll(".np-track")];
  return {
    snapMode: snap.mode,
    count: cards.length,
    proxyClass: cards.filter((c) => c.classList.contains("np-proxy")).length,
    visible: cards.filter((c) => getComputedStyle(c).visibility !== "hidden").length,
  };
});
console.log(JSON.stringify(state));
// DOM click path: click side card -> pending staged.
await page.locator('.np-track[data-np-idx="1"]').click();
const staged = await page.waitForFunction(() => (document.querySelector(".captions")?.innerText ?? "").includes("Confirm"), null, { timeout: 5000 }).then(() => true).catch(() => false);
console.log("dom click stages pending:", staged);
await page.screenshot({ path: "baseline/probe-domcards.png" });
await browser.close();
