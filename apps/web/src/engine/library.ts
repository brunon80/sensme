// IndexedDB persistence (ADR-016). Two stores: `tracks` holds the record
// with its versioned feature vector + classification; `audio` holds the
// file bytes keyed by id (kept separate so listing a channel never touches
// megabytes). Classification is read back, never recomputed (AGENTS §2).
import type { LibraryRecord } from "./types";

const DB_NAME = "moodwave";
const TRACKS = "tracks";
const AUDIO = "audio";
const META = "meta";
// v2 (Phase 16): adds the additive `meta` store that records the analysis
// engine fingerprint so the app can detect a stale library and reprocess it
// with the frozen PSP engine. The v1 `tracks`/`audio` stores are untouched —
// the migration never drops data (AGENTS §2, ADR-016).
const DB_VERSION = 2;

let dbPromise: Promise<IDBDatabase> | null = null;

/** True once a database upgrade has been reported as blocked by another tab's
 * connection (Phase 17A, M-3). Diagnostic state for the shell/tests. */
let dbUpgradeBlocked = false;

export function isDbUpgradeBlocked(): boolean {
  return dbUpgradeBlocked;
}

export function openDb(): Promise<IDBDatabase> {
  if (!dbPromise) {
    dbPromise = new Promise((resolve, reject) => {
      const req = indexedDB.open(DB_NAME, DB_VERSION);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(TRACKS)) {
          db.createObjectStore(TRACKS, { keyPath: "id", autoIncrement: true });
        }
        if (!db.objectStoreNames.contains(AUDIO)) {
          db.createObjectStore(AUDIO);
        }
        // Additive: a v1 database gains this store on upgrade; a fresh one
        // creates it empty. Existing records are left in place for the
        // boot-time engine-migration reprocess.
        if (!db.objectStoreNames.contains(META)) {
          db.createObjectStore(META, { keyPath: "key" });
        }
      };
      req.onsuccess = () => {
        dbUpgradeBlocked = false;
        resolve(req.result);
      };
      req.onerror = () => reject(req.error);
      // M-3: another tab holding an older-version connection blocks the v1→v2
      // upgrade. Never leave boot silently waiting: report an actionable
      // diagnostic once, then keep waiting — if the other tab closes, the
      // upgrade proceeds and onsuccess/onerror resolve as usual. We never
      // force-close another tab's connection from here. While the open is
      // pending, every store operation (including the engine-fingerprint
      // write) is queued behind it, so a blocked upgrade cannot record a
      // migrated library.
      req.onblocked = () => {
        if (dbUpgradeBlocked) return; // no duplicate callbacks
        dbUpgradeBlocked = true;
        console.error(
          "moodwave: database upgrade blocked by another open tab — " +
            "close other Moodwave tabs (or the tab holding the old database) to continue",
        );
      };
    });
  }
  return dbPromise;
}

function tx<T>(store: string, mode: IDBTransactionMode, fn: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  return openDb().then(
    (db) =>
      new Promise<T>((resolve, reject) => {
        const t = db.transaction(store, mode);
        const req = fn(t.objectStore(store));
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => reject(req.error);
      }),
  );
}

export async function putRecord(rec: LibraryRecord, bytes: Uint8Array): Promise<number> {
  // id 0 means "new": omit the key so autoIncrement assigns it (an explicit
  // undefined/0 key is invalid or collides).
  const stored: Partial<LibraryRecord> = { ...rec };
  if (rec.id === 0) delete stored.id;
  const id = await tx<number>(TRACKS, "readwrite", (s) => s.put(stored) as IDBRequest<number>);
  await tx(AUDIO, "readwrite", (s) => s.put(bytes, id) as IDBRequest<IDBValidKey>);
  return id;
}

export function allRecords(): Promise<LibraryRecord[]> {
  return tx<LibraryRecord[]>(TRACKS, "readonly", (s) => s.getAll() as IDBRequest<LibraryRecord[]>);
}

export function getRecord(id: number): Promise<LibraryRecord | undefined> {
  return tx<LibraryRecord | undefined>(TRACKS, "readonly", (s) => s.get(id) as IDBRequest<LibraryRecord | undefined>);
}

export function updateRecord(rec: LibraryRecord): Promise<unknown> {
  return tx(TRACKS, "readwrite", (s) => s.put(rec));
}

export function getAudioBytes(id: number): Promise<Uint8Array | undefined> {
  return tx<ArrayBuffer | undefined>(AUDIO, "readonly", (s) => s.get(id) as IDBRequest<ArrayBuffer | undefined>)
    .then((b) => (b ? new Uint8Array(b) : undefined));
}

export async function clearLibrary(): Promise<void> {
  await tx(TRACKS, "readwrite", (s) => s.clear());
  await tx(AUDIO, "readwrite", (s) => s.clear());
}

export async function countRecords(): Promise<number> {
  return tx<number>(TRACKS, "readonly", (s) => s.count() as IDBRequest<number>);
}

// --- engine fingerprint (Phase 16 additive migration) ---------------------
//
// The `meta` store holds one row: the composite fingerprint of the analysis
// engine that produced the current library. On boot the app compares it to the
// live engine's fingerprint; a mismatch (or a missing row, i.e. a pre-v2
// library) means the stored classifications were produced by a different
// engine and must be reprocessed via `rebuildLibrary()`.

const ENGINE_FP_KEY = "engineFingerprint";

/** Fingerprint of the engine that last (re)built this library, or null when
 * the library predates the fingerprint (a v1 database). */
export function getEngineFingerprint(): Promise<string | null> {
  return tx<{ key: string; value: string } | undefined>(
    META,
    "readonly",
    (s) => s.get(ENGINE_FP_KEY) as IDBRequest<{ key: string; value: string } | undefined>,
  ).then((row) => row?.value ?? null);
}

/** Record the engine fingerprint that produced the current library. */
export function setEngineFingerprint(value: string): Promise<unknown> {
  return tx(META, "readwrite", (s) => s.put({ key: ENGINE_FP_KEY, value }));
}
