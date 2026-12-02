// Decode-degradation gate (Phase 17D, M-6): recoverable corrupt packets are
// counted through the full worker → importer → IndexedDB path; fatal failures
// never produce a record; cancellation stays distinct from degradation.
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

await page.goto(URL, { waitUntil: "load" });
await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.pspAlgorithmVersion, null, { timeout: 20000 });

// Fresh library (leave `meta`/fingerprint in place: boot set it on this
// fresh profile, so a later reload does not trigger a boot rebuild).
await page.evaluate(async () => {
  await new Promise((res, rej) => {
    const q = indexedDB.open("moodwave");
    q.onsuccess = () => {
      const db = q.result;
      const t = db.transaction(["tracks", "audio"], "readwrite");
      let pending = 2;
      for (const n of ["tracks", "audio"]) {
        const r = t.objectStore(n).clear();
        r.onsuccess = () => { if (--pending === 0) { db.close(); res(); } };
        r.onerror = () => rej(r.error);
      }
    };
    q.onerror = () => rej(q.error);
  });
});

// Byte-edit helper in page scope: XOR 8 bytes at a fixed offset of tone.mp3.
// Offsets are pinned against the repo fixture (sha aace2efb…): each edit
// corrupts one MP3 frame the symphonia decoder rejects with a per-packet
// decode error (verified by the Rust suite in decode_degraded.rs).
const corruptScript = `async (offsets) => {
  const buf = new Uint8Array(await (await fetch("/tone.mp3")).arrayBuffer());
  for (const off of offsets) for (let k = 0; k < 8; k++) buf[off + k] ^= 0xFF;
  return Array.from(buf);
}`;

// 1. Clean import: decodeReport present with zero skips; not degraded.
{
  const prog = await page.evaluate(async () => {
    const blob = await (await fetch("/tone.mp3")).blob();
    let last = null;
    await window.__moodwave.importFiles(
      [{ file: new File([blob], "clean.mp3", { type: "audio/mpeg" }), path: "clean.mp3" }],
      (p) => { last = { errors: p.errors, degraded: p.degraded }; },
    );
    return last;
  });
  if (prog.errors !== 0 || prog.degraded !== 0) throw new Error(`clean import: ${JSON.stringify(prog)}`);
  const recs = await page.evaluate(() => window.__moodwave.allRecords());
  if (recs.length !== 1) throw new Error(`clean import: ${recs.length} records`);
  if ((recs[0].decodeReport?.skippedPackets ?? -1) !== 0) {
    throw new Error(`clean record decodeReport: ${JSON.stringify(recs[0].decodeReport)}`);
  }
  if (recs[0].decodeReport.decodedPackets <= 0) throw new Error("clean record: zero decoded packets");
  ok("clean import: skippedPackets=0, decodedPackets>0, degraded=0");
}

// 2. Degraded import: one corrupt frame → exactly one skip, persisted,
//    classification still present (degraded ≠ fatal).
{
  const { prog, skipped, decoded, hasScores } = await page.evaluate(async (src) => {
    const bytes = await eval(src)([3000]);
    let last = null;
    await window.__moodwave.importFiles(
      [{ file: new File([new Uint8Array(bytes)], "corrupt1.mp3", { type: "audio/mpeg" }), path: "corrupt1.mp3" }],
      (p) => { last = { errors: p.errors, degraded: p.degraded }; },
    );
    const recs = await window.__moodwave.allRecords();
    const rec = recs.find((r) => r.name === "corrupt1.mp3");
    return {
      prog: last,
      skipped: rec?.decodeReport?.skippedPackets ?? -1,
      decoded: rec?.decodeReport?.decodedPackets ?? -1,
      hasScores: (rec?.classification?.channels?.scores?.length ?? 0) === 13,
    };
  }, corruptScript);
  if (prog.errors !== 0) throw new Error(`degraded import counted as failure: ${JSON.stringify(prog)}`);
  if (prog.degraded !== 1) throw new Error(`progress.degraded=${prog.degraded}, expected 1`);
  if (skipped !== 1) throw new Error(`persisted skippedPackets=${skipped}, expected 1`);
  if (decoded <= 0) throw new Error(`persisted decodedPackets=${decoded}`);
  if (!hasScores) throw new Error("degraded record lost its classification");
  ok("degraded import: skippedPackets=1 persisted, progress.degraded=1, classification intact");
}

// 3. Worker propagation: two corrupt frames → skippedPackets=2 via
//    engine.analyze directly (worker result carries the report).
{
  const report = await page.evaluate(async (src) => {
    const bytes = await eval(src)([60, 3000]);
    const r = await window.__moodwave.engine.analyze("corrupt2.mp3", new Uint8Array(bytes));
    return r.decodeReport;
  }, corruptScript);
  if (!report || report.skippedPackets !== 2) {
    throw new Error(`worker decodeReport: ${JSON.stringify(report)}, expected skipped=2`);
  }
  ok("worker propagation: decodeReport.skippedPackets=2 through engine.analyze");
}

// 4. Fatal failure: garbage bytes reject — no classification, no record.
{
  const { rejected, count } = await page.evaluate(async () => {
    let rejected = false;
    try {
      await window.__moodwave.engine.analyze("garbage.mp3", new Uint8Array(4096).fill(0x42));
    } catch {
      rejected = true;
    }
    const recs = await window.__moodwave.allRecords();
    return { rejected, count: recs.filter((r) => r.name === "garbage.mp3").length };
  });
  if (!rejected) throw new Error("garbage bytes were NOT rejected");
  if (count !== 0) throw new Error("garbage produced a record");
  ok("fatal decode: garbage rejected, no record, no classification");
}

// 5. Cancellation stays distinct: cancel after the first file — the
//    processed degraded file counts, the cancelled one never runs, and
//    neither is counted as an error.
{
  const { prog, added } = await page.evaluate(async (src) => {
    const bytes = await eval(src)([3000]);
    const mk = (n) => ({
      file: new File([new Uint8Array(bytes)], n, { type: "audio/mpeg" }),
      path: n,
    });
    let seen = 0;
    let last = null;
    await window.__moodwave.importFiles(
      [mk("cancel-a.mp3"), mk("cancel-b.mp3")],
      (p) => { last = { errors: p.errors, degraded: p.degraded, done: p.done }; },
      () => seen++ >= 1, // cancel before the second file's analysis
    );
    const recs = await window.__moodwave.allRecords();
    return {
      prog: last,
      added: recs.filter((r) => r.name.startsWith("cancel-")).length,
    };
  }, corruptScript);
  if (prog.errors !== 0) throw new Error(`cancellation counted as error: ${JSON.stringify(prog)}`);
  if (prog.degraded !== 1) throw new Error(`cancel run degraded=${prog.degraded}, expected 1`);
  if (added !== 1) throw new Error(`cancellation imported ${added} records, expected 1`);
  ok("cancellation distinct: processed degraded file counted, cancelled file absent, errors=0");
}

// 6. Reload consistency: decode status survives a page reload together with
//    the classification (same stored record).
{
  await page.reload({ waitUntil: "load" });
  await page.waitForFunction(() => !!window.__moodwave?.engine.contract()?.pspAlgorithmVersion, null, { timeout: 20000 });
  const rec = await page.evaluate(async () => {
    const recs = await window.__moodwave.allRecords();
    return recs.find((r) => r.name === "corrupt1.mp3") ?? null;
  });
  if (!rec) throw new Error("corrupt1.mp3 missing after reload");
  if (rec.decodeReport?.skippedPackets !== 1) {
    throw new Error(`after reload: decodeReport=${JSON.stringify(rec.decodeReport)}`);
  }
  if ((rec.classification?.channels?.scores?.length ?? 0) !== 13) {
    throw new Error("after reload: classification inconsistent with stored report");
  }
  ok("persistence: decodeReport + classification consistent after reload");
}

await browser.close();
console.log("decode-degraded gate: PASS");
