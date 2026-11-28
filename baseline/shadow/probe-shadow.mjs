// Shadow investigation: capture the SAME album-stack state under each
// diagnostic mode (?shadowdiag=off|only|opaque|nozw|order|heat) plus the
// default, for A/B comparison of the far-end black accumulation.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";
const here = path.dirname(fileURLToPath(import.meta.url));

const MODES = (process.env.MODES ?? "default,off,only,opaque,nozw,order,heat,fix,dom").split(",");

for (const mode of MODES) {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  const errs = [];
  page.on("pageerror", (e) => errs.push(String(e)));
  await page.goto(URL + (mode === "default" ? "" : mode === "dom" ? "?domcards=1" : `?shadowdiag=${mode}`), { waitUntil: "load" });
  await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.algorithmVersion, null, { timeout: 20000 });
  await page.evaluate(async () => {
    const db = await new Promise((res, rej) => { const q = indexedDB.open("moodwave", 1); q.onsuccess = () => res(q.result); q.onerror = () => rej(q.error); });
    for (const s of ["tracks", "audio"]) await new Promise((res, rej) => { const t = db.transaction(s, "readwrite"); t.objectStore(s).clear(); t.oncomplete = res; t.onerror = () => rej(t.error); });
  });
  await page.evaluate(async () => {
    const blob = await (await fetch("/tone.mp3")).blob();
    const items = [];
    for (let i = 0; i < 12; i++) items.push({ file: new File([blob], `tone${i}.mp3`, { type: "audio/mpeg" }), path: `tone${i}.mp3` });
    await window.__moodwave.importFiles(items, () => {});
  });
  await page.clock.install({ time: new Date("2026-06-01T07:30:00") });
  await page.reload({ waitUntil: "load" });
  await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 20000 });
  await page.waitForTimeout(2500); // stack tweens settle
  const shotPath = path.join(here, `shadow-${mode}.png`);
  await page.screenshot({ path: shotPath });
  // Quantitative: mean luminance of each card face, sampled at the DOM
  // proxy rects (hidden anchors that mirror the 3D card geometry).
  const buf = fs.readFileSync(shotPath).toString("base64");
  const faceLum = await page.evaluate(
    async ([b64]) => {
      const img = await new Promise((res, rej) => { const i = new Image(); i.onload = () => res(i); i.onerror = rej; i.src = "data:image/png;base64," + b64; });
      const cv = document.createElement("canvas");
      cv.width = img.width;
      cv.height = img.height;
      const ctx = cv.getContext("2d");
      ctx.drawImage(img, 0, 0);
      const rects = [...document.querySelectorAll(".np-track:not(.np-proxy), .np-track.np-proxy")].map((el) => {
        const r = el.getBoundingClientRect();
        return { x: r.x, y: r.y, w: r.width, h: r.height };
      });
      return rects
        .filter((r) => r.w > 4 && r.h > 4 && r.x + r.w > 0 && r.x < img.width)
        .map((r) => {
          const x0 = Math.max(0, Math.round(r.x + r.w * 0.2));
          const x1 = Math.min(img.width, Math.round(r.x + r.w * 0.8));
          const y0 = Math.max(0, Math.round(r.y + r.h * 0.2));
          const y1 = Math.min(img.height, Math.round(r.y + r.h * 0.8));
          const d = ctx.getImageData(x0, y0, x1 - x0, y1 - y0).data;
          let s = 0;
          for (let i = 0; i < d.length; i += 4) s += (d[i] + d[i + 1] + d[i + 2]) / 3;
          return Math.round(s / (d.length / 4));
        });
    },
    [buf],
  );
  console.log(mode, "face luminance by card:", JSON.stringify(faceLum), "errors:", errs.length);
  await browser.close();
}
