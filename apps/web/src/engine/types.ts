// Shared engine types: ts-rs generated contracts + the web library record.
import type { FeatureVector } from "../../../../contracts/generated/FeatureVector";
import type { Classification } from "../../../../contracts/generated/Classification";
import type { Channel } from "../../../../contracts/generated/Channel";

export type { FeatureVector, Classification, Channel };

/** Shape of `contract_meta()` from moodwave-wasm (Phase 16: PSP engine only). */
export interface ContractMeta {
  pspAlgorithmVersion: string;
  pcmConversionVersion: string;
  loudnessVersion: number;
  /** Analysis-window policy version (Phase 20, GAP-2b): the native seek
   * offset applied before classification. */
  analysisWindowVersion: string;
  channels: string[];
}

/** Composite fingerprint of every analysis-affecting engine version. Stored in
 * IndexedDB and compared on boot: a change means stored classifications are
 * stale and the library must be reprocessed with the current engine (Phase 16).
 * The PSP channel mapping is baked into `pspAlgorithmVersion` (a re-vendor of
 * the frozen engine bumps it), so it is covered transitively. The
 * analysis-window policy (`analysisWindowVersion`, Phase 20) changes the
 * classifier input window and is part of the fingerprint too. */
export function engineFingerprint(m: ContractMeta): string {
  return `${m.pspAlgorithmVersion}|${m.pcmConversionVersion}|loud${m.loudnessVersion}|win-${m.analysisWindowVersion}`;
}

/** One library record persisted in IndexedDB (ADR-016). Audio bytes live
 * in a separate store; classification is stored, never recomputed at read. */
export interface LibraryRecord {
  id: number;
  /** Path within the imported folder (webkitRelativePath), for display. */
  path: string;
  name: string;
  sizeBytes: number;
  modifiedEpoch: number;
  durationMs: number;
  title: string | null;
  artist: string | null;
  album: string | null;
  /** Embedded artwork bytes (from tags), if any. */
  artwork: Uint8Array | null;
  favourite: boolean;
  blocked: boolean;
  addedEpoch: number;
  featureVector: FeatureVector;
  classification: Classification;
  /** Per-track loudness for the Dynamic Normalizer (ADR-018); null on
   * records analyzed before the measurement existed. */
  loudness: Loudness | null;
  /** Static playback gain from the versioned Rust mapping (ADR-018). */
  normalizerGain: number | null;
  /** Decode-stage accounting (Phase 17D, M-6); absent/null on records
   * analyzed before degradation reporting existed. */
  decodeReport?: DecodeReport | null;
  /** Start of the analyzed window in the decoded track, ms (Phase 20,
   * GAP-2b): the native seek offset (≈15 s) or 0 for short tracks. Absent
   * on records analyzed before the window offset existed. */
  analysisWindowStartMs?: number | null;
  /** Record label from metadata enrichment (ADR-019); null when unknown. */
  label?: string | null;
  /** Release catalog number alongside the label (ADR-019). */
  catalogNumber?: string | null;
  /** Release year (ADR-019). */
  releaseYear?: number | null;
  /** Provenance of enrichment fields ("musicbrainz"); null = local tags. */
  metaSource?: string | null;
}

/** Per-track loudness measured in the Rust core (normalized −1..=1). */
export interface Loudness {
  peak: number;
  rms: number;
}

/** Recoverable decode-error accounting from the Rust decode stage
 * (Phase 17D, M-6). `skippedPackets > 0` means the analysis used incomplete
 * audio: the classification is **degraded**, not a clean success. Fatal
 * decode failures never produce a record at all. */
export interface DecodeReport {
  decodedPackets: number;
  skippedPackets: number;
}

/** True when a stored/returned analysis used incomplete audio (M-6).
 * Records analyzed before M-6 have no report and are treated as clean. */
export function isDegradedAnalysis(r: { decodeReport?: DecodeReport | null }): boolean {
  return (r.decodeReport?.skippedPackets ?? 0) > 0;
}

/** What the analysis worker returns per track. */
export interface AnalysisResult {
  featureVector: FeatureVector;
  classification: Classification;
  loudness?: Loudness | null;
  normalizerGain?: number | null;
  decodeReport?: DecodeReport | null;
  /** Analyzed-window start in the decoded track, ms (Phase 20, GAP-2b). */
  analysisWindowStartMs?: number;
}

/** Channels a track belongs to (score ≥ 0.5 — same threshold as the bench
 * metrics, docs/BENCHMARK_FORMAT.md). */
export function memberChannels(rec: LibraryRecord): Channel[] {
  const ids = ["energetic", "relax", "upbeat", "mellow", "lounge", "emotional",
    "dance", "extreme", "morning", "daytime", "evening", "night", "midnight"] as const;
  return ids.filter((_, i) => (rec.classification.channels.scores[i] ?? 0) >= 0.5) as Channel[];
}

/** Highest-scoring channel; null when no channel reaches the threshold. */
export function topChannel(rec: LibraryRecord): Channel | null {
  let best: Channel | null = null;
  let bestScore = 0.5;
  const ids = ["energetic", "relax", "upbeat", "mellow", "lounge", "emotional",
    "dance", "extreme", "morning", "daytime", "evening", "night", "midnight"] as const;
  ids.forEach((id, i) => {
    const s = rec.classification.channels.scores[i] ?? 0;
    if (s >= bestScore) {
      bestScore = s;
      best = id;
    }
  });
  return best;
}
