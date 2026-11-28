// Debug probe: reproduce the post-resize black band and dump renderer state.
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";
const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
page.on("console", (m) => console.log("[console]", m.type(), m.text()));
page.on("pageerror", (e) => console.log("[pageerror]", e));

await page.goto(URL, { waitUntil: "load" });
await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.algorithmVersion, null, { timeout: 20000 });
await page.evaluate(async () => {
  const db = await new Promise((res, rej) => { const q = indexedDB.open("moodwave", 1); q.onsuccess = () => res(q.result); q.onerror = () => rej(q.error); });
  for (const s of ["tracks", "audio"]) await new Promise((res, rej) => { const t = db.transaction(s, "readwrite"); t.objectStore(s).clear(); t.oncomplete = res; t.onerror = () => rej(t.error); });
});
await page.evaluate(async () => {
  const blob = await (await fetch("/tone.mp3")).blob();
  await window.__moodwave.importFiles([{ file: new File([blob], "tone.mp3", { type: "audio/mpeg" }), path: "tone.mp3" }], () => {});
});
await page.clock.install({ time: new Date("2026-06-01T07:30:00") });
await page.reload({ waitUntil: "load" });
await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 20000 });
await page.waitForTimeout(1500);

const diag = () =>
  page.evaluate(() => {
    const c = document.querySelector("canvas.scene");
    const gl = c.getContext("webgl2") || c.getContext("webgl"); // existing context (same canvas)
    return {
      canvasAttr: { w: c.width, h: c.height },
      css: { w: c.clientWidth, h: c.clientHeight },
      drawingBuffer: gl ? { w: gl.drawingBufferWidth, h: gl.drawingBufferHeight } : null,
      viewport: gl ? Array.from(gl.getParameter(gl.VIEWPORT)) : null,
      contextLost: gl ? gl.isContextLost() : null,
    };
  });

console.log("before resize:", JSON.stringify(await diag()));
await page.screenshot({ path: "baseline/probe-before.png" });
await page.setViewportSize({ width: 1920, height: 1080 });
await page.waitForTimeout(900);
console.log("after resize:", JSON.stringify(await diag()));
await page.screenshot({ path: "baseline/probe-after900.png" });
await page.waitForTimeout(2500);
console.log("after +2.5s:", JSON.stringify(await diag()));
await page.screenshot({ path: "baseline/probe-after3400.png" });
await browser.close();
