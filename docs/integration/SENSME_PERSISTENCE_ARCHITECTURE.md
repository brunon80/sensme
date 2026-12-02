# SensMe Integration — Persistence Architecture (Phase 15)

Design only. No schema was changed. The existing IndexedDB architecture is
reused; **no second database is introduced** — the current one already stores
everything the classification pipeline needs, with versioned records.

---

## 1. Existing persistence (from source)

- **Web:** raw IndexedDB, DB `moodwave`, version 1
  (`apps/web/src/engine/library.ts:14-31`):
  - `tracks` store — keyPath `id` (autoIncrement), value `LibraryRecord`
    (`apps/web/src/engine/types.ts:22-53`): file identity (`path`,
    `sizeBytes`, `modifiedEpoch`), tags (`title/artist/album/artwork/...`),
    `featureVector` (versioned), `classification` (13 channel scores +
    weights_version), `loudness`, `normalizerGain`, timestamps
    (`addedEpoch`), flags (`favourite`, `blocked`).
  - `audio` store — key `id`, value raw file `Uint8Array` (playback +
    re-analysis source; avoids re-reading the file system).
- **Desktop/CLI (native shells):** SQLite (`moodwave-core/src/storage.rs`)
  with `tracks` / `analyses` / `classifications` tables, `PRAGMA user_version`
  migrations. Not used by the web app; Phase 5 shells will use it.

## 2. What the frozen-engine integration adds to a record

All additions are **fields on the existing `LibraryRecord`** (no new store):

| Field (proposed) | Purpose |
|---|---|
| `featureVector.algorithm_version` = `"psp-orig-0.1.0-frozen"` | engine identity (release ID pin) |
| `featureVector.feature_vector_version` = 2 (unchanged layout) | 20 pairs + mask + runs + chunks |
| `featureVector.values[20]` (mask) | raw 13-bit DB-layout mask, verbatim |
| `classification.channels.weights_version` = same pin | drives re-analysis |
| `analysisSampleRate: number` | decoded rate fed to engine |
| `analysisChannels: 1|2` | fed channel count (mono ⇒ GAP-6 flag) |
| `analysisDecoder: "symphonia-0.6"` | decoder provenance (never claim PSP equivalence) |
| `analysisWindow?: { startMs, lengthMs }` | if window policy B chosen (PIPELINE §9) |
| `analysisError?: string` | last failure (rate/decode/short) |
| `analyzedAtEpoch: number` | audit |

Classification stays a pure function of stored vector + version: re-mapping
mask → channel scores never requires re-decoding (AGENTS.md §2).

## 3. Versioning and re-analysis

- `contract_meta.pspAlgorithmVersion` changes from `"psp-1.0.0"` to
  `"psp-orig-0.1.0-frozen"`. On boot, the app compares the pin against each
  record's `classification.channels.weights_version`; mismatched records are
  re-classifiable from the stored v2 vector **if** the vector layout version
  matches, otherwise re-analyzed.
- The mask bit-layout bug fix (DISCOVERY §4.3) lands with the same version
  bump, forcing re-analysis of all old `psp-1.0.0` records — old vectors
  (pairs/mask from the old engine) are not re-mappable to correct channels
  because the old engine's DSP differs; full re-analysis is required.
- Existing `rebuildLibrary()` (`importer.ts:153-185`) is the migration
  vehicle: re-analyzes stored bytes with the current engine. No new DB, no
  data loss; runs incrementally with progress.

## 4. Lifecycle strategies

| Case | Strategy (mostly existing) |
|---|---|
| Incremental analysis | per-track record written on completion; partial import leaves absent records |
| Interrupted analysis | no partial classification is ever written; next pass re-does the track |
| File replacement | dedup key `path|sizeBytes|modifiedEpoch` (`importer.ts:75`): changed file → new analysis; old record updated in place |
| Missing files | bytes live in IndexedDB, so playback/analysis survive file removal; re-import of a folder reconciles by path |
| Duplicate tracks | current dedup is path-based; content-hash dedup is a possible later improvement (not required) |
| Library migration | IndexedDB `onupgradeneeded` bump to version 2 adding the new optional fields (they are additive; old records keep working with `undefined` until re-analyzed) |
| Transient playback state | stays out of the DB (player state in memory only) — classification and playback state remain separate (already true) |

## 5. Storage sizing (labeled estimates)

- Classification payload per track: v2 vector 23×f32 ≈ 92 B + tags —
  negligible vs. stored audio bytes (MBs/track), which the app already
  stores today.
- No new store ⇒ no change to the app's storage-quota posture
  (`navigator.storage` handling unchanged).

## 6. Native shells (Phase 5 preview)

- SQLite schema already has versioned `analyses`/`classifications` rows;
  the frozen-engine pin goes into `algorithm_version`/`weights_version`
  columns verbatim. No schema change needed beyond the same optional
  metadata (can ride in the vector BLOB header or added columns at Phase 5
  time — decision deferred, flagged).
