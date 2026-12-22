//! Background engine worker (Phase 9 §11).
//!
//! One OS thread owns the single `moodwave_core::Library` connection (rusqlite's
//! `Connection` is `Send` but not `Sync`, so it stays thread-confined). The UI
//! sends typed commands and drains typed events; long-running scan/decode/
//! analyze never touches the render loop. Analysis uses the bounded-memory
//! `load_pcm_streaming` path (AGENTS.md §11) and the frozen PSP classifier via
//! `moodwave_psp_orig` — no second engine, no fabricated results.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use moodwave_audio::load_pcm_streaming;
use moodwave_audio::loudness::{normalizer_gain, LOUDNESS_VERSION};
use moodwave_core::models::{ChannelScores, FeatureVector, LoudnessRecord, ToneAxes, Track};
use moodwave_core::scan::scan_directory;
use moodwave_core::Library;
use moodwave_psp_orig::{analyze_pcm, channel_scores, PSP_ENGINE_VERSION};

use super::model::{
    ClassifiedTrack, EngineCommand, EngineEvent, EngineStatus, LibrarySnapshot, N_CHANNELS,
};

/// Spawn the worker. Returns the join handle; the caller owns the command
/// sender and event receiver.
pub fn spawn(
    db_path: PathBuf,
    cancel: Arc<AtomicBool>,
    rx: Receiver<EngineCommand>,
    tx: Sender<EngineEvent>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("moodwave-engine".into())
        .spawn(move || worker(db_path, cancel, rx, tx))
        .expect("spawn engine worker")
}

fn worker(
    db_path: PathBuf,
    cancel: Arc<AtomicBool>,
    rx: Receiver<EngineCommand>,
    tx: Sender<EngineEvent>,
) {
    if let Some(parent) = db_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut lib = match Library::open(&db_path) {
        Ok(l) => l,
        Err(e) => {
            let _ = tx.send(EngineEvent::Error(format!("open library: {e}")));
            return;
        }
    };
    // Always publish the current on-disk state first, so a restart with an
    // already-analyzed library shows real data before any new scan.
    publish_snapshot(&lib, &tx);

    while let Ok(cmd) = rx.recv() {
        match cmd {
            EngineCommand::ScanAndAnalyze { music_dir } => {
                scan_and_analyze(&mut lib, &music_dir, &cancel, &tx);
            }
            EngineCommand::Rebuild { music_dir } => {
                if let Err(e) = lib.clear_all() {
                    let _ = tx.send(EngineEvent::Error(format!("clear: {e}")));
                    continue;
                }
                scan_and_analyze(&mut lib, &music_dir, &cancel, &tx);
            }
            EngineCommand::DeleteAll => {
                if let Err(e) = lib.clear_all() {
                    let _ = tx.send(EngineEvent::Error(format!("delete all: {e}")));
                }
                // Snapshot before Ready — same ordering rule as the scan
                // path (a frame must never see "done" against a stale
                // snapshot).
                publish_snapshot(&lib, &tx);
                let _ = tx.send(EngineEvent::Status(EngineStatus::Ready));
            }
            EngineCommand::RemoveTrack { id } => {
                // Eviction of a missing file: delete the track rows (the
                // schema cascades analysis + classification) and republish,
                // so the UI's queue refresh sees the track gone. An id that
                // is already gone (double eviction / stale reference) is a
                // no-op, not an error.
                match lib.delete_track(moodwave_core::models::TrackId(id)) {
                    Ok(true) => publish_snapshot(&lib, &tx),
                    Ok(false) => {}
                    Err(e) => {
                        let _ = tx.send(EngineEvent::Error(format!("remove track {id}: {e}")));
                    }
                }
            }
            EngineCommand::ArtworkFor(id) => {
                // On-demand art fetch (MEMORY_PERF_PLAN item 1): the
                // snapshot and queue carry metadata only; the shell
                // requests exactly the ids its cards need. A track that
                // vanished between the snapshot and this request answers
                // "no art" (empty payload), never an error — the race is
                // harmless and the renderer shows its placeholder.
                match lib.track_artwork(moodwave_core::models::TrackId(id)) {
                    Ok(bytes) => {
                        let _ = tx.send(EngineEvent::Artwork(id, bytes.unwrap_or_default()));
                    }
                    Err(e) => {
                        let _ = tx.send(EngineEvent::Error(format!("artwork {id}: {e}")));
                    }
                }
            }
            EngineCommand::Shutdown => break,
        }
    }
}

fn scan_and_analyze(
    lib: &mut Library,
    music_dir: &str,
    cancel: &AtomicBool,
    tx: &Sender<EngineEvent>,
) {
    let _ = tx.send(EngineEvent::Status(EngineStatus::Scanning));
    let stats = match scan_directory(lib, Path::new(music_dir)) {
        Ok(s) => s,
        Err(e) => {
            let _ = tx.send(EngineEvent::Error(format!("scan {music_dir}: {e}")));
            let _ = tx.send(EngineEvent::Status(EngineStatus::Ready));
            publish_snapshot(lib, tx);
            return;
        }
    };
    // Honest import seam: the scan outcome lands on stderr (run_win.bat
    // captures it), so an import that found nothing is diagnosable instead
    // of a silent no-transition.
    eprintln!(
        "scan {music_dir}: {} added, {} updated, {} unchanged, {} skipped",
        stats.added, stats.updated, stats.unchanged, stats.skipped
    );

    // Pending = tracks without a classification produced by the current engine
    // version. Re-classification never re-decodes audio that is already current.
    let tracks = match lib.all_tracks() {
        Ok(t) => t,
        Err(e) => {
            let _ = tx.send(EngineEvent::Error(format!("list tracks: {e}")));
            return;
        }
    };
    let pending: Vec<Track> = tracks
        .into_iter()
        .filter(|t| needs_analysis(lib, t.id.0))
        .collect();
    let total = pending.len();

    for (done, track) in pending.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            let _ = tx.send(EngineEvent::Status(EngineStatus::Idle));
            return;
        }
        let current = track.title.clone().unwrap_or_else(|| {
            track
                .path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("?")
                .to_string()
        });
        let _ = tx.send(EngineEvent::Status(EngineStatus::Analyzing {
            done,
            total,
            current,
        }));
        if let Err(msg) = analyze_one(lib, track) {
            // Per-track failures are reported, never fatal to the run, and never
            // silently swallowed (AGENTS.md §3).
            let _ = tx.send(EngineEvent::Error(format!("{}: {msg}", track.path)));
        }
    }

    // Publish the snapshot BEFORE the Ready status: the UI's landing check
    // runs once, on the update's completion edge, and the two sends can
    // land in different frame drains — with Ready first, a frame could see
    // "done" against a stale (pre-scan) snapshot and skip the landing.
    // Channel order guarantees any frame that sees Ready has already
    // applied the fresh snapshot.
    publish_snapshot(lib, tx);
    let _ = tx.send(EngineEvent::Status(EngineStatus::Ready));
}

/// True when the track must be decoded + analyzed + classified:
///
/// - no stored classification at the current engine version, OR
/// - no stored loudness at the current measurement version.
///
/// The second condition is the Dynamic Normalizer backfill (ADR-018): a
/// library analyzed before the feature carries no loudness record, so the
/// next scan re-decodes each track once to measure it (the analysis itself
/// is deterministic — re-running it changes nothing but adds the gain).
/// After the backfill, re-classification still never re-decodes current
/// tracks (AGENTS §2).
fn needs_analysis(lib: &Library, id: u64) -> bool {
    let classification_current = match lib.classification_for(moodwave_core::models::TrackId(id)) {
        Ok((_axes, channels)) => channels.weights_version == PSP_ENGINE_VERSION,
        Err(_) => false,
    };
    if !classification_current {
        return true;
    }
    match lib.loudness_for(moodwave_core::models::TrackId(id)) {
        // Missing or older measurement → re-decode so the normalizer gain
        // exists. A storage error also counts as "needs analysis": never
        // silently skip the loudness of a track. A current measurement
        // settles (the analysis stays deterministic; nothing to re-do).
        Ok(Some(rec)) => rec.loudness_version != LOUDNESS_VERSION,
        Ok(None) => true,
        Err(_) => true,
    }
}

/// Decode (bounded memory) → frozen PSP classify → persist analysis +
/// classification. Mirrors the production FFI/CLI orchestration exactly.
fn analyze_one(lib: &mut Library, track: &Track) -> Result<(), String> {
    let bytes = std::fs::read(&track.path).map_err(|e| format!("read: {e}"))?;
    let streamed = load_pcm_streaming(&track.path, &bytes).map_err(|e| e.to_string())?;
    let outcome = analyze_pcm(&streamed.pcm).map_err(|e| e.to_string())?;

    // Feature vector (layout v2) — identical field order to `moodwave-ffi`'s
    // `analyze_and_classify`, so stored analyses are cross-shell compatible.
    let mut values: Vec<f32> = Vec::with_capacity(28);
    for p in outcome.pairs {
        values.push(p as f32);
    }
    values.push(outcome.mask as f32);
    values.push(outcome.runs as f32);
    values.push(outcome.chunks as f32);
    values.push(outcome.fed_chunks as f32);
    values.push(outcome.engine_mask as f32);
    values.push(outcome.fallback_applied as u8 as f32);
    values.push(outcome.analysis_channels as f32);
    values.push(outcome.mono_unverified as u8 as f32);

    let fv = FeatureVector {
        algorithm_version: PSP_ENGINE_VERSION.into(),
        feature_vector_version: 2,
        values,
    };
    lib.store_analysis(moodwave_core::models::TrackId(track.id.0), &fv)
        .map_err(|e| e.to_string())?;

    // Dynamic Normalizer (ADR-018): loudness measured over the WHOLE track
    // during the same streaming decode (never fed to the engine, never
    // re-measured at playback), reduced once to its static gain and stored
    // beside the analysis. A record from an older LOUDNESS_VERSION is
    // re-measured by `needs_analysis` on the next scan.
    let loud = streamed.loudness;
    lib.store_loudness(
        moodwave_core::models::TrackId(track.id.0),
        &LoudnessRecord {
            loudness_version: LOUDNESS_VERSION,
            peak: loud.peak,
            rms: loud.rms,
            normalizer_gain: normalizer_gain(&loud),
        },
    )
    .map_err(|e| e.to_string())?;

    let axes = ToneAxes {
        scores: [0.0; 12],
        weights_version: PSP_ENGINE_VERSION.into(),
    };
    let channels = ChannelScores {
        scores: channel_scores(outcome.mask),
        weights_version: PSP_ENGINE_VERSION.into(),
    };
    lib.store_classification(moodwave_core::models::TrackId(track.id.0), &axes, &channels)
        .map_err(|e| e.to_string())
}

/// Read the whole library into a snapshot and send it to the UI.
/// Metadata-only (MEMORY_PERF_PLAN item 1): one `all_tracks_meta` query
/// (no artwork BLOBs) plus ONE `all_classifications` query joined in
/// memory — the per-track `classification_for` N+1 loop is gone, and
/// artwork never rides the snapshot (the shell fetches it on demand via
/// `EngineCommand::ArtworkFor`).
fn publish_snapshot(lib: &Library, tx: &Sender<EngineEvent>) {
    let tracks = match lib.all_tracks_meta() {
        Ok(t) => t,
        Err(e) => {
            let _ = tx.send(EngineEvent::Error(format!("snapshot: {e}")));
            return;
        }
    };
    // One pass over the classifications, keyed by track id.
    let classes: HashMap<u64, ChannelScores> = match lib.all_classifications() {
        Ok(v) => v.into_iter().map(|(id, ch)| (id.0, ch)).collect(),
        Err(e) => {
            let _ = tx.send(EngineEvent::Error(format!("snapshot: {e}")));
            return;
        }
    };
    // Dynamic Normalizer gains (ADR-018): ONE whole-library query, keyed by
    // track id — the snapshot/queue carry the stored gain so playback never
    // touches the DB. A failed query degrades to "no gain stored" (unity at
    // playback) with an explicit error event — never a silent swallow, and
    // never a fabricated gain.
    let gains: HashMap<u64, f32> = match lib.all_loudness() {
        Ok(v) => v
            .into_iter()
            .map(|(id, rec)| (id.0, rec.normalizer_gain))
            .collect(),
        Err(e) => {
            let _ = tx.send(EngineEvent::Error(format!(
                "snapshot: loudness (playing at unity): {e}"
            )));
            HashMap::new()
        }
    };
    let mut snap = LibrarySnapshot::default();
    for t in tracks {
        // Unclassified (e.g. an unsupported-rate file): a real library
        // member that belongs to no classifier channel. Never fabricated.
        let membership = match classes.get(&t.id.0) {
            Some(ch) => {
                let mut m = [false; N_CHANNELS];
                for (i, s) in ch.scores.iter().enumerate().take(N_CHANNELS) {
                    m[i] = *s >= 0.5;
                }
                m
            }
            None => [false; N_CHANNELS],
        };
        snap.tracks.push(ClassifiedTrack {
            id: t.id.0,
            path: t.path.clone(),
            title: t.title.clone().unwrap_or_default(),
            artist: t.artist.clone().unwrap_or_default(),
            album: t.album.clone().unwrap_or_default(),
            duration_ms: t.duration_ms,
            modified_epoch: t.modified_epoch,
            channels: membership,
            normalizer_gain: gains.get(&t.id.0).copied(),
        });
    }
    let _ = tx.send(EngineEvent::Snapshot(snap));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    const FIXTURES: [&str; 5] = ["tone.mp3", "tone.flac", "tone.ogg", "tone.m4a", "tone.wav"];

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mw-poc-engine-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("scratch dir");
        d
    }

    /// Copy the repo's synthetic tone fixtures (never the user's library)
    /// into a scratch music dir under `root`.
    fn fixture_music_dir(root: &Path) -> PathBuf {
        let dir = root.join("music");
        std::fs::create_dir_all(&dir).expect("music dir");
        // Shared repo fixtures: `fixtures/formats` at the workspace root
        // (the same source the engine crates' tests use).
        let src = format!("{}/../../fixtures/formats", env!("CARGO_MANIFEST_DIR"));
        for f in FIXTURES {
            std::fs::copy(format!("{src}/{f}"), dir.join(f)).expect("copy fixture");
        }
        dir
    }

    fn drain(rx: &Receiver<EngineEvent>) -> Vec<EngineEvent> {
        let mut v = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            v.push(ev);
        }
        v
    }

    #[test]
    fn pipeline_classifies_fixtures_and_skips_current() {
        let root = scratch("pipe");
        let music = fixture_music_dir(&root);
        let db = root.join("library.db");
        let mut lib = Library::open(&db).expect("open lib");
        let (tx, rx) = mpsc::channel();
        let cancel = AtomicBool::new(false);

        scan_and_analyze(&mut lib, music.to_str().unwrap(), &cancel, &tx);
        let events = drain(&rx);

        // Ready + exactly one snapshot, no errors.
        assert!(
            events
                .iter()
                .any(|e| matches!(e, EngineEvent::Status(EngineStatus::Ready))),
            "no Ready: {events:?}"
        );
        let errs: Vec<_> = events
            .iter()
            .filter(|e| matches!(e, EngineEvent::Error(_)))
            .collect();
        assert!(errs.is_empty(), "pipeline errors: {errs:?}");
        let snaps: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                EngineEvent::Snapshot(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(snaps.len(), 1);
        let snap = snaps[0];
        assert_eq!(snap.tracks.len(), FIXTURES.len(), "snapshot: {snap:?}");

        // Every fixture got a real classification at the current engine
        // version, with binary (0/1) channel scores.
        for t in &snap.tracks {
            let (_axes, ch) = lib
                .classification_for(moodwave_core::models::TrackId(t.id))
                .expect("classification stored");
            assert_eq!(ch.weights_version, PSP_ENGINE_VERSION);
            assert_eq!(ch.scores.len(), N_CHANNELS);
            for s in &ch.scores {
                assert!(*s == 0.0 || *s == 1.0, "non-binary score {s}");
            }
        }

        // Dynamic Normalizer (ADR-018): every fixture carries a loudness
        // record at the current measurement, its stored gain equals the
        // deterministic mapping recomputed from the stored loudness, and
        // the snapshot delivers the gain for playback.
        use moodwave_audio::loudness::Loudness;
        for t in &snap.tracks {
            let rec = lib
                .loudness_for(moodwave_core::models::TrackId(t.id))
                .expect("loudness query")
                .expect("loudness stored for every analyzed fixture");
            assert_eq!(rec.loudness_version, LOUDNESS_VERSION);
            let want = normalizer_gain(&Loudness {
                peak: rec.peak,
                rms: rec.rms,
            });
            assert_eq!(rec.normalizer_gain.to_bits(), want.to_bits());
            assert_eq!(t.normalizer_gain, Some(rec.normalizer_gain));
        }
        // The frozen engine deterministically classifies the tone fixtures
        // into at least one channel across the set (never fabricated: this
        // asserts the real pipeline produced membership).
        assert!(
            snap.tracks.iter().any(|t| t.channels.iter().any(|&m| m)),
            "no channel membership in {snap:?}"
        );

        // Second run: everything is current — no re-decode, no Analyzing.
        scan_and_analyze(&mut lib, music.to_str().unwrap(), &cancel, &tx);
        let events2 = drain(&rx);
        assert!(
            !events2
                .iter()
                .any(|e| matches!(e, EngineEvent::Status(EngineStatus::Analyzing { total, .. }) if *total > 0)),
            "re-scan re-analyzed current tracks: {events2:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn worker_thread_roundtrip_scan_delete_shutdown() {
        let root = scratch("thread");
        let music = fixture_music_dir(&root);
        let db = root.join("library.db");
        let (tx_cmd, rx_cmd) = mpsc::channel();
        let (tx_evt, rx_evt) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = spawn(db.clone(), Arc::clone(&cancel), rx_cmd, tx_evt);

        tx_cmd
            .send(EngineCommand::ScanAndAnalyze {
                music_dir: music.to_str().unwrap().to_string(),
            })
            .expect("send scan");

        // Wait (bounded) for the post-scan snapshot with all fixtures.
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut final_snap = None;
        while Instant::now() < deadline {
            for ev in drain(&rx_evt) {
                if let EngineEvent::Snapshot(s) = ev {
                    if s.tracks.len() == FIXTURES.len() {
                        final_snap = Some(s);
                    }
                }
            }
            if final_snap.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let snap = final_snap.expect("worker published full snapshot");
        assert!(snap.tracks.iter().all(|t| !t.path.is_empty()));

        // DeleteAll → empty snapshot.
        tx_cmd.send(EngineCommand::DeleteAll).expect("send delete");
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut emptied = false;
        while Instant::now() < deadline && !emptied {
            for ev in drain(&rx_evt) {
                if let EngineEvent::Snapshot(s) = ev {
                    emptied = s.tracks.is_empty();
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(emptied, "DeleteAll did not publish an empty snapshot");

        tx_cmd.send(EngineCommand::Shutdown).expect("send shutdown");
        worker.join().expect("worker joins");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Wait (bounded) for a snapshot holding exactly `want` tracks.
    fn wait_for_snapshot(
        rx: &Receiver<EngineEvent>,
        want: usize,
        timeout: Duration,
    ) -> LibrarySnapshot {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            for ev in drain(rx) {
                if let EngineEvent::Snapshot(s) = ev {
                    if s.tracks.len() == want {
                        return s;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no snapshot with {want} tracks within {timeout:?}");
    }

    /// Missing-file eviction end to end: scan, `RemoveTrack` one id, and the
    /// worker must delete the row (cascading analysis + classification) and
    /// republish a snapshot without it.
    #[test]
    fn worker_remove_track_evicts_and_republishes() {
        let root = scratch("remove");
        let music = fixture_music_dir(&root);
        let db = root.join("library.db");
        let (tx_cmd, rx_cmd) = mpsc::channel();
        let (tx_evt, rx_evt) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = spawn(db.clone(), Arc::clone(&cancel), rx_cmd, tx_evt);

        tx_cmd
            .send(EngineCommand::ScanAndAnalyze {
                music_dir: music.to_str().unwrap().to_string(),
            })
            .expect("send scan");
        let full = wait_for_snapshot(&rx_evt, FIXTURES.len(), Duration::from_secs(120));
        let victim = full.tracks[0].clone();

        // Evict: the refreshed snapshot must drop exactly the victim row.
        tx_cmd
            .send(EngineCommand::RemoveTrack { id: victim.id })
            .expect("send remove");
        let pruned = wait_for_snapshot(&rx_evt, FIXTURES.len() - 1, Duration::from_secs(10));
        assert!(pruned.tracks.iter().all(|t| t.id != victim.id));

        // The row (and its cascade) is really gone from the DB.
        let lib = Library::open(&db).expect("reopen lib");
        assert!(lib.track_by_path(&victim.path).expect("query").is_none());
        assert_eq!(lib.all_tracks().expect("list").len(), FIXTURES.len() - 1);
        assert!(lib
            .classification_for(moodwave_core::models::TrackId(victim.id))
            .is_err());

        // Evicting an already-gone id is a no-op (no crash, library intact).
        tx_cmd
            .send(EngineCommand::RemoveTrack { id: victim.id })
            .expect("send second remove");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(lib.all_tracks().expect("list").len(), FIXTURES.len() - 1);

        tx_cmd.send(EngineCommand::Shutdown).expect("send shutdown");
        worker.join().expect("worker joins");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The snapshot is metadata-only (MEMORY_PERF_PLAN item 1):
    /// `ClassifiedTrack` carries NO artwork field — a track stored WITH
    /// embedded art publishes its tags + channel membership, and the art
    /// simply is not on the wire (compile-time proof: the field does not
    /// exist). Membership still flows: stored scores >= 0.5 become
    /// channel members, below-threshold scores and unclassified tracks
    /// stay all-false.
    #[test]
    fn publish_snapshot_is_metadata_only_and_membership_flows() {
        let mut lib = Library::open_in_memory().unwrap();
        let t = moodwave_core::models::Track {
            id: moodwave_core::models::TrackId(0),
            path: "/m/art.mp3".into(),
            title: Some("Title".into()),
            artist: Some("Artist".into()),
            album: Some("Album".into()),
            genre: None,
            year: None,
            duration_ms: 1,
            size_bytes: 1,
            modified_epoch: 1,
            artwork: Some(b"art-bytes".to_vec()),
        };
        let id = lib.upsert_track(&t).expect("upsert");
        // A second, unclassified track: a real library member with no
        // channels (never fabricated).
        let mut plain = t.clone();
        plain.path = "/m/plain.mp3".into();
        plain.title = None;
        plain.artwork = None;
        let id_plain = lib.upsert_track(&plain).expect("upsert plain");

        // Classification: 1.0 → member, 0.49 → not (< 0.5 threshold).
        let axes = moodwave_core::models::ToneAxes {
            scores: [0.0; 12],
            weights_version: "w".into(),
        };
        let mut scores = [0.0f32; N_CHANNELS];
        scores[0] = 1.0;
        scores[1] = 0.49;
        let channels = moodwave_core::models::ChannelScores {
            scores,
            weights_version: "w".into(),
        };
        lib.store_classification(id, &axes, &channels)
            .expect("store");

        let (tx, rx) = mpsc::channel();
        publish_snapshot(&lib, &tx);
        let events = drain(&rx);
        assert!(
            !events.iter().any(|e| matches!(e, EngineEvent::Error(_))),
            "unexpected errors: {events:?}"
        );
        let snap = events
            .into_iter()
            .find_map(|e| match e {
                EngineEvent::Snapshot(s) => Some(s),
                _ => None,
            })
            .expect("snapshot");
        assert_eq!(snap.tracks.len(), 2);
        let art_track = snap
            .tracks
            .iter()
            .find(|t| t.id == id.0)
            .expect("art track");
        assert_eq!(art_track.path, "/m/art.mp3");
        assert_eq!(art_track.title, "Title");
        assert_eq!(art_track.artist, "Artist");
        assert_eq!(art_track.album, "Album");
        assert!(art_track.channels[0], "score 1.0 >= 0.5 is a member");
        assert!(!art_track.channels[1], "score 0.49 < 0.5 is not");
        assert!(art_track.channels[2..].iter().all(|&m| !m));
        let plain = snap
            .tracks
            .iter()
            .find(|t| t.id == id_plain.0)
            .expect("plain track");
        assert_eq!(plain.title, "", "missing tags default to empty");
        assert!(plain.channels.iter().all(|&m| !m));
    }

    /// `ArtworkFor` round-trip through the worker thread (item 1): a
    /// track stored with embedded art answers with its exact bytes; a
    /// track without art answers with an empty Vec (never fabricated —
    /// the renderer falls back to its placeholder cover).
    #[test]
    fn worker_artwork_for_roundtrip() {
        let root = scratch("artwork-for");
        let db = root.join("library.db");
        let (id_art, id_plain) = {
            let mut lib = Library::open(&db).expect("open lib");
            let mut t = moodwave_core::models::Track {
                id: moodwave_core::models::TrackId(0),
                path: "/m/art.mp3".into(),
                title: None,
                artist: None,
                album: None,
                genre: None,
                year: None,
                duration_ms: 1,
                size_bytes: 1,
                modified_epoch: 1,
                artwork: Some(b"\x89PNG-art".to_vec()),
            };
            let id_art = lib.upsert_track(&t).expect("upsert art");
            t.path = "/m/plain.mp3".into();
            t.artwork = None;
            let id_plain = lib.upsert_track(&t).expect("upsert plain");
            (id_art, id_plain)
        };

        let (tx_cmd, rx_cmd) = mpsc::channel();
        let (tx_evt, rx_evt) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = spawn(db.clone(), Arc::clone(&cancel), rx_cmd, tx_evt);

        tx_cmd
            .send(EngineCommand::ArtworkFor(id_art.0))
            .expect("send artwork");
        tx_cmd
            .send(EngineCommand::ArtworkFor(id_plain.0))
            .expect("send artwork");

        // Collect both answers (bounded).
        let mut art: Option<Vec<u8>> = None;
        let mut plain: Option<Vec<u8>> = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && (art.is_none() || plain.is_none()) {
            for ev in drain(&rx_evt) {
                if let EngineEvent::Artwork(id, bytes) = ev {
                    if id == id_art.0 {
                        art = Some(bytes);
                    } else if id == id_plain.0 {
                        plain = Some(bytes);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(art.as_deref(), Some(&b"\x89PNG-art"[..]));
        assert_eq!(plain.as_deref(), Some(&[][..]));

        tx_cmd.send(EngineCommand::Shutdown).expect("send shutdown");
        worker.join().expect("worker joins");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The Dynamic Normalizer gate (ADR-018): a current classification
    /// alone is NOT enough — the track also needs a loudness record at the
    /// current measurement version (the pre-feature backfill). Missing or
    /// stale loudness (and stale engine weights) force re-analysis; a
    /// current classification + current loudness settles.
    #[test]
    fn needs_analysis_backfills_missing_or_stale_loudness() {
        let mut lib = Library::open_in_memory().unwrap();
        let t = moodwave_core::models::Track {
            id: moodwave_core::models::TrackId(0),
            path: "/m/n.mp3".into(),
            title: None,
            artist: None,
            album: None,
            genre: None,
            year: None,
            duration_ms: 1,
            size_bytes: 1,
            modified_epoch: 1,
            artwork: None,
        };
        let id = lib.upsert_track(&t).unwrap();

        // Nothing stored at all.
        assert!(needs_analysis(&lib, id.0));

        // Current classification, no loudness → still needs analysis.
        let axes = moodwave_core::models::ToneAxes {
            scores: [0.0; 12],
            weights_version: PSP_ENGINE_VERSION.into(),
        };
        let channels = moodwave_core::models::ChannelScores {
            scores: [0.0; N_CHANNELS],
            weights_version: PSP_ENGINE_VERSION.into(),
        };
        lib.store_classification(id, &axes, &channels).unwrap();
        assert!(needs_analysis(&lib, id.0), "missing loudness must backfill");

        // Loudness at the current version → settled.
        let rec = |v| moodwave_core::models::LoudnessRecord {
            loudness_version: v,
            peak: 0.5,
            rms: 0.1,
            normalizer_gain: 1.0,
        };
        lib.store_loudness(id, &rec(LOUDNESS_VERSION)).unwrap();
        assert!(!needs_analysis(&lib, id.0));

        // Older measurement version → re-measure.
        lib.store_loudness(id, &rec(LOUDNESS_VERSION.saturating_sub(1)))
            .unwrap();
        assert!(needs_analysis(&lib, id.0), "stale loudness must re-measure");

        // Current loudness but stale engine weights → analysis regardless.
        // (The classifications schema stores ONE weights_version per row —
        // taken from the axes — so both halves go stale together, exactly
        // as `analyze_one` writes them.)
        lib.store_loudness(id, &rec(LOUDNESS_VERSION)).unwrap();
        let stale_axes = moodwave_core::models::ToneAxes {
            scores: [0.0; 12],
            weights_version: "old-engine".into(),
        };
        let stale = moodwave_core::models::ChannelScores {
            scores: [0.0; N_CHANNELS],
            weights_version: "old-engine".into(),
        };
        lib.store_classification(id, &stale_axes, &stale).unwrap();
        assert!(needs_analysis(&lib, id.0));
    }

    /// The end-to-end pre-feature backfill contract (ADR-018): a library
    /// whose tracks carry classifications but NO loudness — exactly what a
    /// database written before the Dynamic Normalizer looked like — is
    /// re-decoded once by the next scan, producing bit-identical results,
    /// and then settles.
    #[test]
    fn loudness_backfill_reanalyzes_pre_feature_records() {
        let root = scratch("backfill");
        let music = fixture_music_dir(&root);
        let db = root.join("library.db");
        let mut lib = Library::open(&db).expect("open lib");
        let (tx, rx) = mpsc::channel();
        let cancel = AtomicBool::new(false);

        // First scan: normal analysis + loudness.
        scan_and_analyze(&mut lib, music.to_str().unwrap(), &cancel, &tx);
        let _events1 = drain(&rx);
        let first: Vec<_> = lib
            .all_loudness()
            .expect("all loudness")
            .into_iter()
            .collect();
        assert_eq!(first.len(), FIXTURES.len());

        // Simulate the pre-feature state: drop every loudness record (the
        // classifications stay — this is the old-schema row set).
        {
            let conn = rusqlite::Connection::open(&db).expect("raw conn");
            conn.execute_batch("DELETE FROM loudness;")
                .expect("wipe loudness");
        }
        for t in lib.all_tracks().expect("tracks") {
            assert!(
                needs_analysis(&lib, t.id.0),
                "pre-feature track must need analysis"
            );
        }

        // Second scan: re-analyzes everything once …
        scan_and_analyze(&mut lib, music.to_str().unwrap(), &cancel, &tx);
        let events2 = drain(&rx);
        assert!(
            events2.iter().any(|e| matches!(
                e,
                EngineEvent::Status(EngineStatus::Analyzing { total, .. }) if *total == FIXTURES.len()
            )),
            "backfill did not re-analyze: {events2:?}"
        );
        let second: Vec<_> = lib
            .all_loudness()
            .expect("all loudness")
            .into_iter()
            .collect();
        assert_eq!(second.len(), FIXTURES.len());
        // … with bit-identical results (the analysis is deterministic).
        for ((id1, r1), (id2, r2)) in first.iter().zip(second.iter()) {
            assert_eq!(id1, id2);
            assert_eq!(r1.peak.to_bits(), r2.peak.to_bits());
            assert_eq!(r1.rms.to_bits(), r2.rms.to_bits());
            assert_eq!(r1.normalizer_gain.to_bits(), r2.normalizer_gain.to_bits());
        }

        // Third scan: everything is current again — no re-decode.
        scan_and_analyze(&mut lib, music.to_str().unwrap(), &cancel, &tx);
        let events3 = drain(&rx);
        assert!(
            !events3.iter().any(|e| matches!(
                e,
                EngineEvent::Status(EngineStatus::Analyzing { total, .. }) if *total > 0
            )),
            "settled library re-analyzed: {events3:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
