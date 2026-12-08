// Engine-migration safety gate (Phase 17A, H-1). Verifies that the engine
// fingerprint is recorded ONLY after a clean, complete rebuild pass:
//   1. empty library          -> fingerprint written (trivially migrated)
//   2. successful migration   -> fingerprint written
//   3. track failure          -> fingerprint stays STALE; good tracks kept
//   4. retry after failure    -> completes, fingerprint written
//   5. user cancellation      -> fingerprint stays STALE; retry completes
//   6. persistence failure    -> fingerprint stays STALE; retry completes
// Run against `pnpm preview`.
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

// Scenario 6 injects a persistence failure: a put of a record named badp*
// throws while the localStorage flag is set (installed before every load).
await page.addInitScript(() => {
  const orig = IDBObjectStore.prototype.put;
  IDBObjectStore.prototype.put = function (value, key) {
    if (
      localStorage.getItem("mwPutFail") === "1" &&
      value && typeof value === "object" && typeof value.name === "string" &&
      value.name.startsWith("badp")
    ) {
      throw new Error("simulated persistence failure");
    }
    return orig.call(this, value, key);
  };
});

async function dbEval(fn, stores, arg) {
  return page.evaluate(
    ({ src, storeNames, extra }) =>
      new Promise((res, rej) => {
        const q = indexedDB.open("moodwave");
        q.onsuccess = () => {
          const db = q.result;
          const t = db.transaction(storeNames, "readwrite");
          const store = (n) => t.objectStore(n);
          // eslint-disable-next-line no-new-func
          const run = new Function("store", "Promise", "extra", `return (${src})(store, Promise, extra)`);
          const out = run(store, Promise, extra);
          Promise.resolve(out)
            .then((v) => {
              t.oncomplete = () => res(v);
              t.onerror = () => rej(t.error);
            })
            .catch(rej);
        };
        q.onerror = () => rej(q.error);
      }),
    { src: fn.toString(), storeNames: stores, extra: arg },
  );
}

const getFp = () =>
  dbEval(async (store) => {
    const row = await new Promise((res, rej) => {
      const r = store("meta").get("engineFingerprint");
      r.onsuccess = () => res(r.result);
      r.onerror = () => rej(r.error);
    });
    return row?.value ?? null;
  }, ["meta"]);

async function importTones(names) {
  for (const name of names) {
    await page.evaluate(async (n) => {
      const blob = await (await fetch("/tone.mp3")).blob();
      await window.__moodwave.importFiles(
        [{ file: new File([blob], n, { type: "audio/mpeg" }), path: n }],
        () => {},
      );
    }, name);
  }
}

async function seedStale() {
  await dbEval(async (store, Promise) => {
    const recs = await new Promise((res, rej) => {
      const r = store("tracks").getAll();
      r.onsuccess = () => res(r.result);
      r.onerror = () => rej(r.error);
    });
    for (const rec of recs) {
      rec.featureVector.algorithm_version = "legacy-fft-512";
      rec.classification.channels.weights_version = "legacy-fft-512";
      store("tracks").put(rec);
    }
    store("meta").put({ key: "engineFingerprint", value: "legacy-fft-512|f32i16-0|loud1" });
  }, ["tracks", "meta"]);
}

async function versions() {
  return page.evaluate(async () => {
    const recs = await window.__moodwave.allRecords();
    return Object.fromEntries(
      recs.map((r) => [r.name, r.featureVector.algorithm_version]),
    );
  });
}

const waitLanded = () =>
  page.waitForFunction(
    () => (document.querySelector(".np-title")?.textContent ?? "").length > 0,
    null,
    { timeout: 30000 },
  );

// --- Scenario 1: empty library --------------------------------------------
await page.goto(URL, { waitUntil: "load" });
await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.pspAlgorithmVersion, null, { timeout: 20000 });
await dbEval(async (store, Promise) => {
  for (const n of ["tracks", "audio", "meta"]) await new Promise((res, rej) => { const r = store(n).clear(); r.onsuccess = res; r.onerror = () => rej(r.error); });
}, ["tracks", "audio", "meta"]);
const currentFp = await page.evaluate(() => {
  const m = window.__moodwave.engine.contract();
  return `${m.pspAlgorithmVersion}|${m.pcmConversionVersion}|loud${m.loudnessVersion}|win-${m.analysisWindowVersion}`;
});
await page.reload({ waitUntil: "load" });
await page.waitForFunction(() => !!document.querySelector(".empty-btn"), null, { timeout: 20000 });
if ((await getFp()) !== currentFp) throw new Error("empty library: fingerprint not written");
ok("empty library: fingerprint written without any rebuild");

// --- Scenario 2: successful complete migration -----------------------------
await importTones(["tone1.mp3", "tone2.mp3"]);
await seedStale();
await page.reload({ waitUntil: "load" });
await waitLanded();
if ((await getFp()) !== currentFp) throw new Error("success path: fingerprint not updated");
{
  const v = await versions();
  if (Object.values(v).some((x) => x !== "psp-orig-0.1.0-frozen"))
    throw new Error(`success path: records not reprocessed: ${JSON.stringify(v)}`);
}
ok("successful migration: fingerprint written, all records reprocessed");

// --- Scenario 3: one track fails (corrupt bytes) ---------------------------
await importTones(["bad.mp3"]);
const badId = await dbEval(async (store, Promise) => {
  const recs = await new Promise((res, rej) => {
    const r = store("tracks").getAll();
    r.onsuccess = () => res(r.result.find((x) => x.name === "bad.mp3"));
    r.onerror = () => rej(r.error);
  });
  await new Promise((res, rej) => { const r = store("audio").put(new Uint8Array([1, 2, 3]), recs.id); r.onsuccess = res; r.onerror = () => rej(r.error); });
  return recs.id;
}, ["tracks", "audio"]);
await seedStale();
await page.reload({ waitUntil: "load" });
await waitLanded();
const fpAfterFail = await getFp();
if (fpAfterFail !== "legacy-fft-512|f32i16-0|loud1")
  throw new Error(`failure path: fingerprint advanced despite errors: ${fpAfterFail}`);
{
  const v = await versions();
  if (v["tone1.mp3"] !== "psp-orig-0.1.0-frozen" || v["tone2.mp3"] !== "psp-orig-0.1.0-frozen")
    throw new Error(`failure path: good tracks lost their reprocessed results: ${JSON.stringify(v)}`);
  if (v["bad.mp3"] !== "legacy-fft-512")
    throw new Error(`failure path: failed track was not left stale: ${JSON.stringify(v)}`);
}
ok("track failure: fingerprint stays stale; good tracks keep new results");

// --- Scenario 4: retry after partial completion ----------------------------
await page.evaluate(async (id) => {
  const buf = await (await fetch("/tone.mp3")).arrayBuffer();
  await new Promise((res, rej) => {
    const q = indexedDB.open("moodwave");
    q.onsuccess = () => {
      const t = q.result.transaction("audio", "readwrite");
      t.objectStore("audio").put(buf, id);
      t.oncomplete = res;
      t.onerror = () => rej(t.error);
    };
    q.onerror = () => rej(q.error);
  });
}, badId);
await page.reload({ waitUntil: "load" });
await waitLanded();
if ((await getFp()) !== currentFp) throw new Error("retry: fingerprint not updated after fix");
{
  const v = await versions();
  if (Object.values(v).some((x) => x !== "psp-orig-0.1.0-frozen"))
    throw new Error(`retry: records not fully reprocessed: ${JSON.stringify(v)}`);
}
ok("retry after failure: completes and fingerprint written");

// --- Scenario 5: user cancellation -----------------------------------------
await importTones(["c1.mp3", "c2.mp3", "c3.mp3", "c4.mp3", "c5.mp3", "c6.mp3", "c7.mp3", "c8.mp3"]);
await seedStale();
await page.reload({ waitUntil: "load" });
await page.waitForSelector(".update-icon", { timeout: 10000 });
await page.keyboard.press("Escape"); // ✕ Cancel (UI_SPEC §4)
await waitLanded();
{
  const fp = await getFp();
  if (fp === currentFp) throw new Error("cancellation: fingerprint written despite cancelled rebuild");
}
ok("cancellation: fingerprint stays stale");
await page.reload({ waitUntil: "load" });
await waitLanded();
if ((await getFp()) !== currentFp) throw new Error("cancellation retry: fingerprint not updated");
{
  const v = await versions();
  if (Object.values(v).some((x) => x !== "psp-orig-0.1.0-frozen"))
    throw new Error(`cancellation retry: records not fully reprocessed: ${JSON.stringify(v)}`);
}
ok("cancellation retry: boot reprocesses everything and fingerprint written");

// --- Scenario 6: persistence failure before fingerprint write --------------
await importTones(["badp.mp3"]);
await seedStale();
await page.evaluate(() => localStorage.setItem("mwPutFail", "1"));
await page.reload({ waitUntil: "load" });
await waitLanded();
{
  const fp = await getFp();
  if (fp === currentFp) throw new Error("persistence failure: fingerprint written despite put error");
}
ok("persistence failure: fingerprint stays stale");
await page.evaluate(() => localStorage.removeItem("mwPutFail"));
await page.reload({ waitUntil: "load" });
await waitLanded();
if ((await getFp()) !== currentFp) throw new Error("persistence retry: fingerprint not updated");
ok("persistence retry: completes and fingerprint written");

await browser.close();
console.log("MIGRATION-H1 GATE OK");
