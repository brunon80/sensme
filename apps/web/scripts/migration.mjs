// Engine-migration gate (Phase 16, Gate E): a library produced by a different
// (legacy) engine must be reprocessed on boot with the frozen PSP engine, and
// the stored engine fingerprint updated. Run against `pnpm preview`.
import { chromium } from "playwright";
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";

function ok(msg) {
  console.log(`  ✓ ${msg}`);
}

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
page.on("pageerror", (e) => {
  console.error("page error:", e);
  process.exit(1);
});

// Open the live DB (current version) and run a store operation via page eval.
async function dbEval(fn, stores) {
  return page.evaluate(
    ({ src, storeNames }) =>
      new Promise((res, rej) => {
        const q = indexedDB.open("moodwave");
        q.onsuccess = () => {
          const db = q.result;
          const t = db.transaction(storeNames, "readwrite");
          const store = (n) => t.objectStore(n);
          // eslint-disable-next-line no-new-func
          const run = new Function("store", "Promise", `return (${src})(store, Promise)`);
          const out = run(store, Promise);
          Promise.resolve(out)
            .then((v) => {
              t.oncomplete = () => res(v);
              t.onerror = () => rej(t.error);
            })
            .catch(rej);
        };
        q.onerror = () => rej(q.error);
      }),
    { src: fn.toString(), storeNames: stores },
  );
}

// 1. Fresh DB, import one tone track with the CURRENT engine.
await page.goto(URL, { waitUntil: "load" });
await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.pspAlgorithmVersion, null, { timeout: 20000 });
await dbEval(async (store, Promise) => {
  for (const n of ["tracks", "audio", "meta"]) await new Promise((res, rej) => { const r = store(n).clear(); r.onsuccess = res; r.onerror = () => rej(r.error); });
}, ["tracks", "audio", "meta"]);
await page.evaluate(async () => {
  const blob = await (await fetch("/tone.mp3")).blob();
  await window.__moodwave.importFiles([{ file: new File([blob], "tone.mp3", { type: "audio/mpeg" }), path: "tone.mp3" }], () => {});
});
const currentFp = await page.evaluate(() => {
  const m = window.__moodwave.engine.contract();
  return `${m.pspAlgorithmVersion}|${m.pcmConversionVersion}|loud${m.loudnessVersion}|win-${m.analysisWindowVersion}`;
});
ok(`current engine fingerprint: ${currentFp}`);

// 2. Simulate a STALE library: rewrite the record to a legacy-engine shape
// (fake algorithm_version + a sentinel channel pattern the frozen engine would
// not produce) and stamp a stale fingerprint into the meta store.
await dbEval(async (store, Promise) => {
  const rec = await new Promise((res, rej) => { const r = store("tracks").getAll(); r.onsuccess = () => res(r.result[0]); r.onerror = () => rej(r.error); });
  rec.featureVector.algorithm_version = "legacy-fft-512";
  rec.classification.channels.scores = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
  rec.classification.channels.weights_version = "legacy-fft-512";
  store("tracks").put(rec);
  store("meta").put({ key: "engineFingerprint", value: "legacy-fft-512|f32i16-0|loud1" });
}, ["tracks", "meta"]);
ok("seeded a stale legacy-engine record + stale fingerprint");

// 3. Reload: boot must detect the mismatch and reprocess the library.
await page.reload({ waitUntil: "load" });
await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 30000 });

// 4. The record must now carry the frozen engine's version + real scores, and
// the stored fingerprint must equal the current engine's.
const after = await page.evaluate(async () => {
  const recs = await window.__moodwave.allRecords();
  const rec = recs[0];
  const fp = await new Promise((res, rej) => {
    const q = indexedDB.open("moodwave");
    q.onsuccess = () => {
      const t = q.result.transaction("meta", "readonly");
      const r = t.objectStore("meta").get("engineFingerprint");
      r.onsuccess = () => res(r.result?.value ?? null);
      r.onerror = () => rej(r.error);
    };
    q.onerror = () => rej(q.error);
  });
  return {
    algorithmVersion: rec.featureVector.algorithm_version,
    weightsVersion: rec.classification.channels.weights_version,
    scores: rec.classification.channels.scores,
    fp,
  };
});
if (after.algorithmVersion !== "psp-orig-0.1.0-frozen")
  throw new Error(`record not reprocessed: algorithm_version=${after.algorithmVersion}`);
if (after.weightsVersion !== "psp-orig-0.1.0-frozen")
  throw new Error(`classification not reprocessed: weights_version=${after.weightsVersion}`);
if (JSON.stringify(after.scores) === JSON.stringify([1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]))
  throw new Error("classification still the legacy sentinel — rebuild did not run");
if (after.fp !== currentFp)
  throw new Error(`fingerprint not updated: ${after.fp}, want ${currentFp}`);
ok("boot reprocessed the stale library with the frozen engine");
ok(`stored fingerprint updated to ${after.fp}`);

// 5. A second reload must NOT reprocess (fingerprint now matches): the record
// stays byte-identical to the post-migration analysis.
const before = after;
await page.reload({ waitUntil: "load" });
await page.waitForFunction(() => (document.querySelector(".np-title")?.textContent ?? "").length > 0, null, { timeout: 30000 });
const again = await page.evaluate(async () => {
  const rec = (await window.__moodwave.allRecords())[0];
  return { algorithmVersion: rec.featureVector.algorithm_version, scores: rec.classification.channels.scores };
});
if (JSON.stringify(again) !== JSON.stringify({ algorithmVersion: before.algorithmVersion, scores: before.scores }))
  throw new Error("library reprocessed again despite a matching fingerprint");
ok("matching fingerprint: no reprocess on the next boot");

await browser.close();
console.log("MIGRATION GATE OK");
