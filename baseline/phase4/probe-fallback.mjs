// Phase 4 fallback/feature-detection probe. Three modes:
//  A) default (3D cards): proxies invisible (visibility hidden), no
//     duplicate visible cards, raycast clicks work, reflection present.
//  B) ?domcards=1: DOM renderer visible, no proxies, scrape reflection
//     present, interactions work.
//  C) WebGL blocked at init (getContext override): automatic fallback —
//     Canvas-2D scene + visible DOM cards, no proxies, no crash,
//     interactions work.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";
const here = path.dirname(fileURLToPath(import.meta.url));

async function boot(page, url) {
  await page.goto(url, { waitUntil: "load" });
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
}

async function inspect(page) {
  return page.evaluate(() => {
    const tracks = [...document.querySelectorAll(".np-track")];
    const vis = (el) => getComputedStyle(el).visibility !== "hidden" && getComputedStyle(el).display !== "none";
    const canvas = document.querySelector("canvas.scene");
    return {
      cards3dMode: window.__moodwave.cards3d?.().mode,
      sceneDiag: window.__moodwave.scene?.() ?? null,
      tracks: tracks.length,
      visibleTracks: tracks.filter(vis).length,
      proxyTracks: tracks.filter((t) => t.classList.contains("np-proxy")).length,
      canvas2d: !!canvas.getContext("2d"), // non-null only when the canvas is a 2D context (fallback path)
      title: document.querySelector(".np-title")?.textContent ?? "",
    };
  });
}

async function reflectionPixels(page, tag) {
  const buf = await page.screenshot({ path: path.join(here, `fallback-${tag}.png`) });
  return page.evaluate(
    async (b64) => {
      const img = await new Promise((res, rej) => { const i = new Image(); i.onload = () => res(i); i.onerror = rej; i.src = "data:image/png;base64," + b64; });
      const cv = document.createElement("canvas");
      cv.width = img.width;
      cv.height = img.height;
      const ctx = cv.getContext("2d");
      ctx.drawImage(img, 0, 0);
      return [[290, 620], [560, 520]].map(([x, y]) => [...ctx.getImageData(x, y, 1, 1).data].slice(0, 3));
    },
    buf.toString("base64"),
  );
}

const out = {};
const browser = await chromium.launch();

// A) default 3D mode.
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  const errs = [];
  page.on("pageerror", (e) => errs.push(String(e)));
  await boot(page, URL);
  const s0 = await inspect(page);
  const refl = await reflectionPixels(page, "3d");
  // interaction: ArrowRight changes the title; click on card area raycasts.
  const t1 = s0.title;
  await page.keyboard.press("ArrowRight");
  await page.waitForTimeout(900);
  const t2 = await page.evaluate(() => document.querySelector(".np-title")?.textContent ?? "");
  out.threeD = { ...s0, refl, titleChanged: t1 !== t2, errors: errs };
  await page.close();
}

// B) ?domcards=1 rollback.
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  const errs = [];
  page.on("pageerror", (e) => errs.push(String(e)));
  await boot(page, URL + "?domcards=1");
  const s0 = await inspect(page);
  const refl = await reflectionPixels(page, "domcards");
  const t1 = s0.title;
  await page.keyboard.press("ArrowRight");
  await page.waitForTimeout(900);
  const t2 = await page.evaluate(() => document.querySelector(".np-title")?.textContent ?? "");
  out.domcards = { ...s0, refl, titleChanged: t1 !== t2, errors: errs };
  await page.close();
}

// C) WebGL blocked: init failure must fall back automatically.
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  const errs = [];
  page.on("pageerror", (e) => errs.push(String(e)));
  await page.addInitScript(() => {
    const orig = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (type, ...rest) {
      if (type === "webgl2" || type === "webgl") return null;
      return orig.call(this, type, ...rest);
    };
  });
  await boot(page, URL);
  const s0 = await inspect(page);
  const refl = await reflectionPixels(page, "nowebgl");
  const t1 = s0.title;
  await page.keyboard.press("ArrowRight");
  await page.waitForTimeout(900);
  const t2 = await page.evaluate(() => document.querySelector(".np-title")?.textContent ?? "");
  out.noWebGL = { ...s0, refl, titleChanged: t1 !== t2, errors: errs };
  await page.close();
}

await browser.close();
fs.writeFileSync(path.join(here, "fallback.json"), JSON.stringify(out, null, 1));
console.log(JSON.stringify(out, null, 1));
