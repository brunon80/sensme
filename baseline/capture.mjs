// Phase 0 baseline capture for the Three.js migration (now-playing album
// carousel). READ-ONLY against the app: drives it through the public
// automation seam (window.__moodwave) + real input events, and measures the
// DOM. Artifacts land in baseline/ (this directory). Run against
// `pnpm preview` (http://127.0.0.1:4173/), same as the other gates.
//
// Fixtures: the real tagged MP3 in fixtures/formats (embedded APIC artwork)
// is served from a throwaway CORS file server on :4174 (nothing is copied
// into dist/) and imported 4x under distinct paths, scored for Morning
// (channel index 8) so boot deterministically lands on a 4-track queue.
import http from "node:http";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.join(here, "..");
// playwright is a devDependency of apps/web; resolve it from there.
const { chromium } = createRequire(path.join(repo, "apps/web/package.json"))("playwright");
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";
const FIXTURE = path.join(repo, "fixtures/formats/03 Ghost Of Days Gone By.mp3");
// Output root: baseline/ by default; point CAPTURE_DIR elsewhere (e.g.
// baseline/phase1) to capture a new implementation without overwriting
// the Phase 0 reference.
const outRoot = process.env.CAPTURE_DIR ?? here;
const SHOTS = path.join(outRoot, "shots");
const GEOM = path.join(outRoot, "geometry");
mkdirSync(SHOTS, { recursive: true });
mkdirSync(GEOM, { recursive: true });

// ---- throwaway fixture server (CORS) so the page can fetch() the real MP3 ----
const fixtureBytes = readFileSync(FIXTURE);
const fxServer = http.createServer((_req, res) => {
  res.setHeader("Access-Control-Allow-Origin", "*");
  res.setHeader("Content-Type", "audio/mpeg");
  res.end(fixtureBytes);
});
await new Promise((r) => fxServer.listen(4174, "127.0.0.1", r));

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
page.on("pageerror", (e) => {
  console.error("page error:", e);
  process.exit(1);
});

// ---- fresh library: 4 copies of the real track, scored Morning+Energetic ----
await page.goto(URL, { waitUntil: "load" });
await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.algorithmVersion, null, { timeout: 20000 });
await page.evaluate(async () => {
  const db = await new Promise((res, rej) => { const q = indexedDB.open("moodwave", 1); q.onsuccess = () => res(q.result); q.onerror = () => rej(q.error); });
  for (const s of ["tracks", "audio"]) await new Promise((res, rej) => { const t = db.transaction(s, "readwrite"); t.objectStore(s).clear(); t.oncomplete = res; t.onerror = () => rej(t.error); });
  localStorage.setItem("moodwave.settings", JSON.stringify({ showClock: true, showCaptions: true, dynamicNormalizer: true, allDayChannels: false }));
});
console.log("importing 4x real fixture (full WASM analysis, may take a while)...");
const t0 = Date.now();
await page.evaluate(async () => {
  const blob = await (await fetch("http://127.0.0.1:4174/track.mp3")).blob();
  await window.__moodwave.importFiles(
    [1, 2, 3, 4].map((n) => ({ file: new File([blob], `album${n}.mp3`, { type: "audio/mpeg" }), path: `album${n}.mp3` })),
    () => {},
  );
});
console.log(`import+analysis took ${((Date.now() - t0) / 1000).toFixed(1)}s`);
await page.evaluate(async () => {
  const db = await new Promise((res, rej) => { const q = indexedDB.open("moodwave", 1); q.onsuccess = () => res(q.result); q.onerror = () => rej(q.error); });
  const recs = await new Promise((res, rej) => { const t = db.transaction("tracks", "readonly"); const r = t.objectStore("tracks").getAll(); r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); });
  const t = db.transaction("tracks", "readwrite");
  for (const rec of recs) {
    rec.classification.channels.scores = rec.classification.channels.scores.map((s, i) => (i === 8 || i === 0 ? 1 : Math.min(s, 0.4)));
    t.objectStore("tracks").put(rec);
  }
  await new Promise((res, rej) => { t.oncomplete = res; t.onerror = () => rej(t.error); });
});

// Fixed clock at 07:30: boot lands on Morning with the 4-track queue.
await page.clock.install({ time: new Date("2026-06-01T07:30:00") });
await page.reload({ waitUntil: "load" });
await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 20000 });
let autoplay = true;
try {
  await page.waitForFunction(() => window.__moodwave.player.state === "playing", null, { timeout: 10000 });
} catch {
  autoplay = false; // recorded as a limitation; screenshots stay valid
}
await page.waitForTimeout(1200); // let the boot enter animation settle

// ---- measurement helpers (pure DOM reads) ----
async function geometry() {
  return page.evaluate(() => {
    const np = document.querySelector(".nowplaying");
    const cs = np ? getComputedStyle(np) : null;
    const cards = [...document.querySelectorAll(".np-track")].map((t) => {
      const r = t.getBoundingClientRect();
      const st = getComputedStyle(t);
      return {
        npIdx: t.dataset.npIdx,
        rect: { x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2) },
        transformMatrix: st.transform,
        npX: st.getPropertyValue("--np-x").trim(),
        npY: st.getPropertyValue("--np-y").trim(),
        npScale: st.getPropertyValue("--np-scale").trim(),
        npTilt: st.getPropertyValue("--np-tilt").trim(),
        opacity: st.opacity,
        zIndex: st.zIndex,
        hasImg: !!t.querySelector("img"),
        transition: st.transition,
      };
    });
    const root = getComputedStyle(document.documentElement);
    const tokensOut = {};
    for (const p of root) if (p.startsWith("--moodwave-")) tokensOut[p] = root.getPropertyValue(p).trim();
    return {
      viewport: { w: innerWidth, h: innerHeight, dpr: devicePixelRatio },
      nowplaying: cs ? { perspective: cs.perspective, perspectiveOrigin: cs.perspectiveOrigin, transform: cs.transform, opacity: cs.opacity } : null,
      waterlinePx: +(innerHeight * parseFloat(root.getPropertyValue("--moodwave-layout-waterlineY"))).toFixed(1),
      cards,
      tokens: tokensOut,
    };
  });
}
async function snap(name) {
  await page.screenshot({ path: path.join(SHOTS, name) });
  console.log(`shot: ${name}`);
}
async function snapGeom(name) {
  const g = await geometry();
  writeFileSync(path.join(GEOM, `${name}.json`), JSON.stringify(g, null, 2));
  console.log(`geom: ${name} (${g.cards.length} cards)`);
  return g;
}
const caption = () => page.evaluate(() => document.querySelector(".captions")?.innerText ?? "");

// ---- 1. initial album selection (boot state) ----
await snap("01-boot-initial.png");
await snapGeom("01-boot-initial");

// ---- 2/3. normal selected album + receding stack (steady state) ----
await page.waitForTimeout(600);
await snap("02-normal-selected.png");
const gNorm = await snapGeom("02-normal-selected");
// clipped view of the receding stack + its water reflection
const stack = gNorm.cards[0];
if (stack) {
  await page.screenshot({
    path: path.join(SHOTS, "03-receding-stack-reflection.png"),
    clip: { x: 0, y: Math.max(0, stack.rect.y), width: gNorm.viewport.w, height: Math.min(gNorm.viewport.h - stack.rect.y, stack.rect.h * 1.9) },
  });
  console.log("shot: 03-receding-stack-reflection.png (clip)");
}

// ---- 4. right navigation: stage the next candidate (pending) ----
await page.keyboard.press("ArrowRight");
await page.waitForFunction(() => (document.querySelector(".captions")?.innerText ?? "").includes("Confirm"), null, { timeout: 5000 });
await page.waitForTimeout(700); // step transition (npStepMs) settled
await snap("04-pending-next.png");
await snapGeom("04-pending-next");

// ---- 5. left navigation: stage the prev candidate ----
await page.keyboard.press("Enter"); // confirm next
await page.waitForFunction(() => !(document.querySelector(".captions")?.innerText ?? "").includes("Confirm"), null, { timeout: 5000 });
await page.waitForTimeout(700);
await page.keyboard.press("ArrowLeft");
await page.waitForFunction(() => (document.querySelector(".captions")?.innerText ?? "").includes("Confirm"), null, { timeout: 5000 });
await page.waitForTimeout(700);
await snap("05-pending-prev.png");
await snapGeom("05-pending-prev");

// ---- 6a. confirm morph + trace: the staged card scales up (pendingScale→1) ----
// During pending-prev the biggest card IS the staged candidate; on Enter it
// glides 0.72 -> 1.0. Trace that exact element through the confirm.
const stagedIdx = await page.evaluate(() => {
  let best = null, bestScale = -1;
  for (const t of document.querySelectorAll(".np-track")) {
    const s = parseFloat(getComputedStyle(t).getPropertyValue("--np-scale"));
    if (s > bestScale) { bestScale = s; best = t.dataset.npIdx; }
  }
  return best;
});
async function traceCards(indices) {
  await page.evaluate((idxs) => {
    window.__morph = [];
    const t0 = performance.now();
    const tick = () => {
      const row = { t: +(performance.now() - t0).toFixed(1), cards: {} };
      for (const i of idxs) {
        const e = document.querySelector(`.np-track[data-np-idx="${i}"]`);
        if (!e) continue;
        const st = getComputedStyle(e);
        row.cards[i] = {
          scale: st.getPropertyValue("--np-scale").trim(),
          x: st.getPropertyValue("--np-x").trim(),
          y: st.getPropertyValue("--np-y").trim(),
          tilt: st.getPropertyValue("--np-tilt").trim(),
          opacity: st.opacity,
        };
      }
      window.__morph.push(row);
      if (performance.now() - t0 < 1400) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }, indices.map(Number));
}
await traceCards([stagedIdx]);
await page.keyboard.press("Enter"); // confirm: staged card scales up
await page.waitForTimeout(260); // ~half of npStepMs (520)
await snap("06a-mid-confirm-morph.png");
await page.waitForTimeout(1300);
writeFileSync(path.join(GEOM, "06a-confirm-morph-trace.json"), JSON.stringify(await page.evaluate(() => window.__morph ?? []), null, 2));
console.log("trace: 06a-confirm-morph-trace");

// ---- 6b. step morph + trace: ArrowRight recedes the big card (slot 0->1)
// and advances the next card (slot 2 -> staged big) ----
await traceCards([Number(stagedIdx), Number(stagedIdx) + 1]);
await page.keyboard.press("ArrowRight"); // stage next: the full stack shifts
await page.waitForTimeout(260);
await snap("06b-mid-step-morph.png");
await page.waitForTimeout(1300);
writeFileSync(path.join(GEOM, "06b-step-morph-trace.json"), JSON.stringify(await page.evaluate(() => window.__morph ?? []), null, 2));
console.log("trace: 06b-step-morph-trace");
await page.keyboard.press("Enter"); // confirm so the drag section starts settled
await page.waitForFunction(() => !(document.querySelector(".captions")?.innerText ?? "").includes("Confirm"), null, { timeout: 5000 });
await page.waitForTimeout(700);

// ---- 7. fractional drag: hold the stack at ~0.5 slot under the pointer ----
const bigNow = await page.evaluate(() => {
  let best = null, bestScale = -1;
  for (const t of document.querySelectorAll(".np-track")) {
    const s = parseFloat(getComputedStyle(t).getPropertyValue("--np-scale"));
    if (s > bestScale) { bestScale = s; best = Number(t.dataset.npIdx); }
  }
  return best;
});
// Phase 2: with the Three.js card renderer the DOM cards are invisible
// proxies (Playwright's boundingBox() refuses hidden elements), so read
// the projected box via getBoundingClientRect, which proxies preserve.
const side = await page.evaluate((idx) => {
  const el = document.querySelector(`.np-track[data-np-idx="${idx}"]`);
  if (!el) return null;
  const r = el.getBoundingClientRect();
  return { x: r.x, y: r.y, width: r.width, height: r.height };
}, bigNow + 1);
const pitch = await page.evaluate(() => {
  // one slot step in px, same math as App's drag pitch (slotChain s1 - s0)
  const cards = [...document.querySelectorAll(".np-track")].map((t) => ({ i: Number(t.dataset.npIdx), x: t.getBoundingClientRect().x + t.getBoundingClientRect().width / 2 }));
  const big = cards.reduce((a, b) => (b.i < a.i ? b : a));
  const next = cards.find((c) => c.i === big.i + 1);
  return next ? next.x - big.x : 0;
});
await page.mouse.move(side.x + side.width / 2, side.y + side.height / 2);
await page.mouse.down();
await page.mouse.move(side.x + side.width / 2 - pitch * 0.5, side.y + side.height / 2, { steps: 10 });
await page.waitForTimeout(80); // one settled frame mid-drag (transitions off)
await snap("07-drag-fractional.png");
await snapGeom("07-drag-fractional");
await page.mouse.move(side.x + side.width / 2, side.y + side.height / 2, { steps: 6 }); // back under half
await page.mouse.up(); // springs back, no commit
await page.waitForTimeout(700);

// ---- 8. viewport variants ----
for (const [w, h] of [[480, 272], [960, 544], [1920, 1080]]) {
  await page.setViewportSize({ width: w, height: h });
  await page.waitForTimeout(900); // aspect-driven slotChain reflow settles
  await snap(`08-viewport-${w}x${h}.png`);
  await snapGeom(`08-viewport-${w}x${h}`);
}

// ---- 9. reflection + waterline record ----
const gVp = await geometry();
const big = gVp.cards.reduce((a, b) => (parseFloat(b.npScale) > parseFloat(a.npScale) ? b : a));
await page.screenshot({
  path: path.join(SHOTS, "09-reflection-waterline.png"),
  clip: { x: Math.max(0, big.rect.x - 40), y: gVp.waterlinePx - big.rect.h * 0.2, width: Math.min(gVp.viewport.w, big.rect.w + 240), height: Math.min(gVp.viewport.h - (gVp.waterlinePx - big.rect.h * 0.2), big.rect.h * 1.2) },
});
console.log("shot: 09-reflection-waterline.png (clip)");
writeFileSync(path.join(GEOM, "09-waterline-reflection.json"), JSON.stringify({
  autoplay,
  waterlineY: parseFloat(gVp.tokens["--moodwave-layout-waterlineY"]),
  waterlinePx: gVp.waterlinePx,
  cardReflect: parseFloat(gVp.tokens["--moodwave-water-cardReflect"]),
  npStepMs: parseFloat(gVp.tokens["--moodwave-motion-npStepMs"]),
  bigCard: big,
}, null, 2));

await browser.close();
fxServer.close();
console.log("CAPTURE OK");
