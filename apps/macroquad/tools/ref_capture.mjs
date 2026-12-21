// Reference-app capture for the Phase 2 comparison gate.
// Serves nothing itself: expects `pnpm preview` on :4173 (read-only).
// Viewport 960x544 = 2x the PoC canvas; rects are halved for comparison.
import pw from "/home/bruno/projects/sensme/node_modules/.pnpm/playwright@1.65.1/node_modules/playwright/index.js";
const { chromium } = pw;
import { readFileSync } from "node:fs";

const OUT = "/home/bruno/projects/sensme/apps/macroquad/shots";
const LIB = [1, 2, 3, 4, 5, 6].map((i) => `/tmp/reflib/t${i}.mp3`);

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 960, height: 544 } });
page.on("pageerror", (e) => console.error("pageerror:", e.message));
await page.goto("http://localhost:4173/", { waitUntil: "load" });
await page.waitForFunction(() => window.__moodwave !== undefined, null, { timeout: 15000 });

// Import the 6 tagged tracks through the automation seam.
const buffers = LIB.map((p) => [...readFileSync(p)]);
const importResult = await page.evaluate(
  async (bufs) => {
    const files = bufs.map((b, i) => ({
      file: new File([new Uint8Array(b)], `t${i + 1}.mp3`, { type: "audio/mpeg" }),
      path: `/tmp/reflib/t${i + 1}.mp3`,
    }));
    return window.__moodwave.importFiles(files, () => {});
  },
  buffers
);
console.log("imported:", importResult);

// The library persists in IndexedDB; reload so App boots into the carousel
// (calling importFiles directly bypasses App's records state refresh).
await page.reload({ waitUntil: "load" });
await page.waitForFunction(() => window.__moodwave !== undefined, null, { timeout: 15000 });

// Wait for the channel grid, then enter the first channel that has tracks
// (Enter = select; walk the carousel with → if needed).
await page.waitForFunction(() => (window.__moodwave.grid ?? []).length > 0, null, { timeout: 30000 });
const gridLen = await page.evaluate(() => window.__moodwave.grid.length);
let entered = false;
for (let i = 0; i < gridLen && !entered; i++) {
  await page.keyboard.press("Enter");
  await page.waitForTimeout(600);
  entered = await page.evaluate(() => {
    const s = window.__moodwave.cards3d();
    return s.mode === "three" && s.cards.length > 0;
  });
  if (!entered) await page.keyboard.press("ArrowRight");
}
if (!entered) throw new Error("no channel with tracks after walking the grid");
// Let the entry transition + texture uploads settle.
await page.waitForTimeout(1200);

async function capture(name) {
  const snap = await page.evaluate(() => ({
    t: performance.now(),
    snap: window.__moodwave.cards3d(),
  }));
  await page.screenshot({ path: `${OUT}/ref_${name}.png` });
  const fs = await import("node:fs");
  fs.writeFileSync(`${OUT}/ref_${name}.json`, JSON.stringify(snap, null, 1));
  console.log(`captured ${name}: ${snap.snap.cards.length} cards, selected=${snap.snap.selected}`);
}

await capture("idle");

// → transition: stage next (dispatched keydown so we can timestamp t0
// exactly; the app listens on window keydown). Mid-transition states are
// captured PROGRESS-MATCHED: poll rAF until the k=0 card's scale crosses
// the exact PoC value at p=25%/50% of the eased morph, so the snapshot
// compares identical tween progress (screenshots lag a few ms, acceptable
// for visual comparison).
const scaleAt = (target) =>
  page.evaluate(
    (t) =>
      new Promise((resolve) => {
        const check = () => {
          const s = window.__moodwave.cards3d();
          const c = s.cards.find((x) => x.k === 0);
          // scale < 0.9 guards against matching the outgoing card (scale 1)
          // before the retarget frame lands.
          if (c && c.scale >= t && c.scale < 0.9) resolve({ t: performance.now(), snap: s });
          else requestAnimationFrame(check);
        };
        check();
      }),
    target
  );
await page.evaluate(() => {
  window.__t0 = performance.now();
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }));
});
// PoC eased values: scale = 0.55 + (0.72-0.55)*ease(p); ease(0.25)=0.17240883, ease(0.5)=0.72935454.
{
  const s = await scaleAt(0.57931);
  await page.screenshot({ path: `${OUT}/ref_nav25.png` });
  const fs = await import("node:fs");
  fs.writeFileSync(`${OUT}/ref_nav25.json`, JSON.stringify(s, null, 1));
  console.log(`captured nav25 at scale ${s.snap.cards.find((c) => c.k === 0).scale}`);
}
{
  const s = await scaleAt(0.67399);
  await page.screenshot({ path: `${OUT}/ref_nav50.png` });
  const fs = await import("node:fs");
  fs.writeFileSync(`${OUT}/ref_nav50.json`, JSON.stringify(s, null, 1));
  console.log(`captured nav50 at scale ${s.snap.cards.find((c) => c.k === 0).scale}`);
}
await page.waitForFunction(() => performance.now() - window.__t0 >= 520);
await capture("nav100");
// pending staged, settled (same state as nav100 by design).
await page.waitForTimeout(400);
await capture("pending");

// confirm, then a second next+confirm -> pos=2 settled ("final").
await page.keyboard.press("Enter");
await page.waitForTimeout(700);
await page.keyboard.press("ArrowRight");
await page.waitForTimeout(700);
await page.keyboard.press("Enter");
await page.waitForTimeout(700);
await capture("final");

await browser.close();
console.log("done");
