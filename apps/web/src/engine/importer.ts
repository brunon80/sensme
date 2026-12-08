// Folder import: pick files (File System Access API where available,
// `webkitdirectory` input as fallback), analyze via wasm, tag-parse via
// music-metadata (pure JS — lofty is native-only, ADR-016), persist.
import { parseBlob } from "music-metadata";
import { engine } from "./engine";
import { getAudioBytes, putRecord, updateRecord } from "./library";
import { isDegradedAnalysis, type LibraryRecord } from "./types";

const AUDIO_EXT = ["mp3", "flac", "ogg", "oga", "m4a", "mp4", "wav", "aac"];

export function isAudioFile(name: string): boolean {
  const dot = name.lastIndexOf(".");
  return dot >= 0 && AUDIO_EXT.includes(name.slice(dot + 1).toLowerCase());
}

/** A picked audio file plus its display path relative to the picked root.
 * (`File.webkitRelativePath` is a read-only getter in Chromium, so the
 * directory-picker path must be carried alongside the file, not on it.) */
export interface PickedFile {
  file: File;
  path: string;
}

/** Ask the user for audio files; returns them with display paths. */
export async function pickAudioFiles(): Promise<PickedFile[]> {
  const w = window as unknown as { showDirectoryPicker?: () => Promise<FileSystemDirectoryHandle> };
  if (typeof w.showDirectoryPicker === "function") {
    const root = await w.showDirectoryPicker();
    const out: PickedFile[] = [];
    const walk = async (dir: FileSystemDirectoryHandle, prefix: string): Promise<void> => {
      const entries = (dir as unknown as { values: () => AsyncIterable<FileSystemHandle> }).values();
      for await (const entry of entries) {
        if (entry instanceof FileSystemFileHandle && isAudioFile(entry.name)) {
          const file = await entry.getFile();
          out.push({ file, path: prefix ? `${prefix}/${entry.name}` : entry.name });
        } else if (entry instanceof FileSystemDirectoryHandle) {
          await walk(entry, prefix ? `${prefix}/${entry.name}` : entry.name);
        }
      }
    };
    await walk(root, "");
    return out;
  }
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.multiple = true;
    (input as HTMLInputElement & { webkitdirectory: boolean }).webkitdirectory = true;
    input.addEventListener("change", () => {
      const files = Array.from(input.files ?? []);
      resolve(files.map((file) => ({ file, path: file.webkitRelativePath || file.name })));
    });
    input.click();
  });
}

export interface ImportProgress {
  done: number;
  total: number;
  current: string;
  errors: number;
  /** Files already in the library (unchanged) — skipped, not re-analyzed. */
  skipped: number;
  /** Tracks analyzed with recoverable decode corruption (M-6): the
   * classification used incomplete audio. Imported, but disclosed. */
  degraded: number;
}

/** Analyze + persist every file. Returns the number imported.
 * `shouldCancel` (checked before each file) aborts the scan (UI_SPEC §4:
 * `✕ Cancel` on the first-run progress card). `isDuplicate` lets the
 * caller skip files already in the library — making re-import a true
 * rescan that only adds new/changed tracks. */
export async function importFiles(
  picked: PickedFile[],
  onProgress: (p: ImportProgress) => void,
  shouldCancel?: () => boolean,
  isDuplicate?: (path: string, sizeBytes: number, modifiedEpoch: number) => boolean,
): Promise<number> {
  let done = 0;
  let errors = 0;
  let skipped = 0;
  let degraded = 0;
  for (const { file, path } of picked) {
    if (shouldCancel?.()) break;
    const modifiedEpoch = Math.round(file.lastModified / 1000);
    if (isDuplicate?.(path || file.name, file.size, modifiedEpoch)) {
      skipped += 1;
      done += 1;
      onProgress({ done, total: picked.length, current: file.name, errors, skipped, degraded });
      continue;
    }
    onProgress({ done, total: picked.length, current: file.name, errors, skipped, degraded });
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      const { featureVector, classification, loudness, normalizerGain, decodeReport, analysisWindowStartMs } =
        await engine.analyze(file.name, bytes);
      let title: string | null = null;
      let artist: string | null = null;
      let album: string | null = null;
      let durationMs = 0;
      let artwork: Uint8Array | null = null;
      try {
        const meta = await parseBlob(file, { duration: true });
        title = meta.common.title ?? null;
        artist = meta.common.artist ?? null;
        album = meta.common.album ?? null;
        durationMs = Math.round((meta.format.duration ?? 0) * 1000);
        const pic = meta.common.picture?.[0];
        artwork = pic ? new Uint8Array(pic.data) : null;
      } catch {
        // Untagged files are fine: display name + no artwork (UI_SPEC §2).
      }
      const rec: LibraryRecord = {
        id: 0,
        path: path || file.name,
        name: file.name,
        sizeBytes: file.size,
        modifiedEpoch: Math.round(file.lastModified / 1000),
        durationMs,
        title,
        artist,
        album,
        artwork,
        favourite: false,
        blocked: false,
        addedEpoch: Math.floor(Date.now() / 1000),
        featureVector,
        classification,
        loudness: loudness ?? null,
        normalizerGain: normalizerGain ?? null,
        // M-6: the decode report is stored with the record in the same put,
        // so classification and decode status can never disagree.
        decodeReport: decodeReport ?? null,
        // Phase 20 (GAP-2b): provenance of the analyzed window.
        analysisWindowStartMs: analysisWindowStartMs ?? null,
      };
      if (isDegradedAnalysis(rec)) degraded += 1;
      await putRecord(rec, bytes);
    } catch (err) {
      errors += 1; // surfaced in the status line (UI_SPEC §4 deviation)
      console.error(`import failed: ${file.name}`, err);
    }
    done += 1;
    onProgress({ done, total: picked.length, current: file.name, errors, skipped, degraded });
    // Yield to the event loop so the PSP UI keeps animating.
    await new Promise((r) => setTimeout(r, 0));
  }
  return done - errors;
}

export interface RebuildProgress {
  done: number;
  total: number;
  current: string;
  errors: number;
  /** Re-analyzed tracks with recoverable decode corruption (M-6). */
  degraded: number;
}

/** Outcome of a rebuild pass (Phase 17A, H-1). `done` is true only when every
 * record was processed and persisted without cancellation — callers must treat
 * `!done || errors > 0` as "library not fully migrated" and must NOT record
 * the engine fingerprint for such a pass (the stale fingerprint makes the next
 * boot retry; reprocessing is idempotent). `degraded` counts tracks whose
 * decode skipped corrupt packets (M-6): a property of the stored audio, not a
 * migration failure — it does NOT invalidate the fingerprint. */
export interface RebuildResult {
  done: boolean;
  errors: number;
  cancelled: boolean;
  degraded: number;
}

/** Clear every stored analysis + classification and recreate them from the
 * stored audio bytes with the faithful PSP engine (Options → Database
 * Settings). Metadata (tags, artwork, favourite/blocked flags) is kept;
 * a failed re-analysis keeps the record's previous vectors. */
export async function rebuildLibrary(
  records: LibraryRecord[],
  onProgress: (p: RebuildProgress) => void,
  shouldCancel?: () => boolean,
): Promise<RebuildResult> {
  let done = 0;
  let errors = 0;
  let cancelled = false;
  let degraded = 0;
  for (const rec of records) {
    if (shouldCancel?.()) {
      cancelled = true;
      break;
    }
    onProgress({ done, total: records.length, current: rec.name, errors, degraded });
    try {
      const bytes = await getAudioBytes(rec.id);
      if (!bytes) throw new Error("audio bytes missing");
      const { featureVector, classification, loudness, normalizerGain, decodeReport, analysisWindowStartMs } =
        await engine.analyze(rec.name, bytes);
      const next: LibraryRecord = {
        ...rec,
        featureVector,
        classification,
        loudness: loudness ?? null,
        normalizerGain: normalizerGain ?? null,
        decodeReport: decodeReport ?? null,
        analysisWindowStartMs: analysisWindowStartMs ?? null,
      };
      if (isDegradedAnalysis(next)) degraded += 1;
      await updateRecord(next);
    } catch (err) {
      errors += 1;
      console.error(`rebuild failed: ${rec.name}`, err);
    }
    done += 1;
    onProgress({ done, total: records.length, current: rec.name, errors, degraded });
    // Yield to the event loop so the PSP UI keeps animating.
    await new Promise((r) => setTimeout(r, 0));
  }
  return { done: !cancelled && done === records.length, errors, cancelled, degraded };
}
