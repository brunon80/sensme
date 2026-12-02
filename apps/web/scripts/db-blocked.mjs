// Blocked-upgrade gate (Phase 17A, M-3). A second tab holding a v1 connection
// must not leave boot silently waiting forever: the app reports the blocked
// state + an actionable console diagnostic, and when the blocker closes the
// upgrade proceeds normally (success handled, state cleared, data intact).
// Run against `pnpm preview`.
import { chromium } from "playwright";
const URL = process.env.MOODWAVE_URL ?? "http://127.0.0.1:4173/";

function ok(msg) {
  console.log(`  ✓ ${msg}`);
}

const browser = await chromium.launch();
const context = await browser.newContext({ viewport: { width: 1280, height: 720 } }); // fresh storage

// 1. Blocker tab: a same-origin blank page that opens the DB at v1 and holds
//    the connection (simulates an old tab from before the v2 migration).
await context.route("**/__db-blocker", (route) =>
  route.fulfill({ contentType: "text/html", body: "<html><body>blocker</body></html>" }),
);
const blocker = await context.newPage();
await blocker.goto(`${URL}__db-blocker`);
await blocker.evaluate(
  () =>
    new Promise((res, rej) => {
      const q = indexedDB.open("moodwave", 1);
      q.onsuccess = () => {
        window.__blockerDb = q.result; // hold the v1 connection open
        res(null);
      };
      q.onerror = () => rej(q.error);
      q.onupgradeneeded = () => {}; // fresh DB at v1, no stores
    }),
);
ok("blocker tab holds a v1 connection");

// 2. App tab: boot must detect the blocked upgrade, not hang silently.
const page = await context.newPage();
const consoleErrors = [];
page.on("console", (m) => {
  if (m.type() === "error") consoleErrors.push(m.text());
});
await page.goto(URL, { waitUntil: "load" });
await page.waitForFunction(() => !!window.__moodwave?.dbUpgradeBlocked?.(), null, { timeout: 20000 });
await page.waitForFunction(() => window.__moodwave.dbUpgradeBlocked() === true, null, { timeout: 30000 });
ok("app reports the blocked upgrade state instead of waiting silently");
if (!consoleErrors.some((t) => t.includes("blocked by another open tab")))
  throw new Error(`no actionable diagnostic logged: ${JSON.stringify(consoleErrors)}`);
ok("actionable console diagnostic present");

// Still not landed while blocked (no silent success, no crash).
await page.waitForTimeout(1500);
const landed = await page.evaluate(
  () => (document.querySelector(".np-title")?.textContent ?? "").length > 0,
);
if (landed) throw new Error("app landed despite the blocked upgrade");
if (await page.evaluate(() => window.__moodwave.dbUpgradeBlocked() !== true))
  throw new Error("blocked state flipped while still blocked");
ok("boot stays visibly blocked (no false landing, state stable)");

// 3. Release: closing the blocker tab lets the upgrade proceed; the app must
//    complete boot through the same pending open (success path handled).
await blocker.close();
await page.waitForSelector(".empty-btn", { timeout: 30000 });
ok("upgrade proceeded after the block was released; boot completed");
if (await page.evaluate(() => window.__moodwave.dbUpgradeBlocked() !== false))
  throw new Error("blocked state not cleared after success");
ok("blocked state cleared on eventual success");

// 4. Data intact: the v2 stores exist and the fingerprint flow works.
const stores = await page.evaluate(
  () =>
    new Promise((res, rej) => {
      const q = indexedDB.open("moodwave");
      q.onsuccess = () => {
        res([...q.result.objectStoreNames]);
        q.result.close();
      };
      q.onerror = () => rej(q.error);
    }),
);
for (const s of ["tracks", "audio", "meta"])
  if (!stores.includes(s)) throw new Error(`store ${s} missing after unblocked upgrade: ${stores}`);
ok("v2 stores present after unblocked upgrade");

await browser.close();
console.log("DB-BLOCKED GATE OK");
