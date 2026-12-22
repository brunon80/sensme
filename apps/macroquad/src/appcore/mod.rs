//! Application integration layer (Phase 9 §3B).
//!
//! `AppCore` is the single bridge between the Macroquad presentation layer and
//! the directly-linked Moodwave engine. It owns: the engine worker handle, the
//! one classified-library snapshot, the persisted settings + favourites + the
//! saved per-channel pseudo-random play orders (see [`order`]), the current
//! channel and Now-Playing queue, and the isolated playback component. Screens
//! never touch the engine directly.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::channels::Entry;

mod engine;
mod model;
mod order;
mod picker;
mod playback;
mod settings;

// OS desktop-shell integration (media session + tray icon). The platform
// implementations hang off `shell`; the X11 window helper is Linux-only.
pub mod shell;
#[cfg(windows)]
pub mod win_hwnd;
#[cfg(target_os = "linux")]
pub mod x11win;
// Single-instance lock (named mutex on Windows, flock on Linux): the
// second launch foregrounds the running one instead of opening a duplicate.
pub mod single_instance;

pub use model::{
    default_data_dir, entry_channel_index, fallback_queue, ClassifiedTrack, EngineCommand,
    EngineEvent, EngineStatus, LibrarySnapshot, QueueEntry, N_CHANNELS,
};
pub use picker::spawn_pick_folder;
pub use playback::Playback;
pub use settings::PersistedSettings;
pub use shell::{
    DesktopIntegration, MediaCommand, MediaUpdate, ShellCommand, TrackInfo, TransportState,
};

/// The window title, shared by `window_conf` (macroquad) and the Linux
/// close-to-tray window lookup (X11 finds the window by this exact title —
/// miniquad sets only `_NET_WM_NAME`). Single source of truth: changing it
/// here changes both.
pub const WINDOW_TITLE: &str = "SensMe Macroquad PoC — Channels + Now Playing (Phase 6)";

/// Track id → embedded album-art bytes, fetched on demand from the engine
/// worker (`EngineCommand::ArtworkFor` → `EngineEvent::Artwork`) and
/// drained by [`AppCore::poll`]. An empty slice means the file carries no
/// art (never fabricated). The snapshot and queue carry metadata only, so
/// resident artwork is O(on-screen cards), not O(library)
/// (MEMORY_PERF_PLAN item 1).
pub type ArtworkMap = HashMap<u64, Arc<[u8]>>;

pub struct AppCore {
    tx_cmd: Sender<EngineCommand>,
    rx_evt: Receiver<EngineEvent>,
    worker: Option<JoinHandle<()>>,
    cancel: Arc<AtomicBool>,

    pub snapshot: LibrarySnapshot,
    pub status: EngineStatus,
    pub settings: PersistedSettings,
    pub now_playing: Vec<QueueEntry>,
    pub current_channel: Option<Entry>,
    pub playback: Playback,
    /// Embedded album art per track id (id → art bytes), drained from the
    /// worker on demand. The draw path resolves covers through this map;
    /// ids it lacks (not yet arrived, or no art) draw the placeholder.
    pub artwork: ArtworkMap,
    /// Track ids already handed to [`AppCore::request_artwork`] — the
    /// anti-spam guard: a track is fetched at most once per session (the
    /// worker answers every request exactly once, and re-prefetching an
    /// arrived id would be a pointless round-trip).
    pub artwork_requested: HashSet<u64>,
    /// Cumulative engine error events (each failed track/operation).
    /// The UI folds these into the update state's failure counter.
    pub errors_seen: usize,
    /// A scan has been requested at least once (boot or import): the
    /// boot screen must not resolve on the worker's first `Ready`,
    /// which precedes the scan lifecycle.
    pub scan_requested: bool,

    data_dir: PathBuf,
}

impl AppCore {
    /// Boot the application layer. `cli_music_dir` (from `--music`) overrides the
    /// persisted/env music directory. Spawns the engine worker; if a music
    /// directory is known, requests a scan + analyze.
    pub fn new(data_dir: PathBuf, cli_music_dir: Option<String>) -> Self {
        let _ = std::fs::create_dir_all(&data_dir);
        let mut settings = settings::load(&data_dir);

        let music_dir = cli_music_dir
            .filter(|d| !d.is_empty())
            .or_else(|| {
                std::env::var_os("MOODWAVE_MUSIC_DIR")
                    .map(|s| s.to_string_lossy().into_owned())
                    .filter(|d| !d.is_empty())
            })
            .or_else(|| {
                if settings.music_dir.is_empty() {
                    None
                } else {
                    Some(settings.music_dir.clone())
                }
            });

        if let Some(dir) = &music_dir {
            if settings.music_dir != *dir {
                settings.music_dir = dir.clone();
                if let Err(e) = settings::save(&data_dir, &settings) {
                    eprintln!("settings save: {e}");
                }
            }
        }

        let (tx_cmd, rx_cmd) = mpsc::channel();
        let (tx_evt, rx_evt) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let db_path = data_dir.join("library.db");
        let worker = engine::spawn(db_path, Arc::clone(&cancel), rx_cmd, tx_evt);

        let scan_requested = music_dir.is_some();
        let core = AppCore {
            tx_cmd,
            rx_evt,
            worker: Some(worker),
            cancel,
            snapshot: LibrarySnapshot::default(),
            status: EngineStatus::Idle,
            settings,
            now_playing: fallback_queue(),
            current_channel: None,
            playback: Playback::new(),
            artwork: ArtworkMap::new(),
            artwork_requested: HashSet::new(),
            errors_seen: 0,
            scan_requested,
            data_dir,
        };

        if let Some(dir) = music_dir {
            let _ = core
                .tx_cmd
                .send(EngineCommand::ScanAndAnalyze { music_dir: dir });
        }
        core
    }

    /// Drain worker events without blocking. Returns `true` if the snapshot
    /// changed (so the caller can refresh grid counts / the current queue).
    pub fn poll(&mut self) -> bool {
        let mut snapshot_changed = false;
        while let Ok(ev) = self.rx_evt.try_recv() {
            match ev {
                EngineEvent::Status(s) => self.status = s,
                EngineEvent::Snapshot(snap) => {
                    self.snapshot = snap;
                    snapshot_changed = true;
                }
                EngineEvent::Artwork(id, bytes) => {
                    // On-demand art landed: keep it as a shared slice so
                    // the draw path can hand it out without another copy.
                    self.artwork.insert(id, Arc::from(bytes));
                }
                EngineEvent::Error(msg) => {
                    eprintln!("engine: {msg}");
                    self.status = EngineStatus::Error(msg);
                    self.errors_seen += 1;
                }
            }
        }
        if snapshot_changed && order::prune_channel_orders(&mut self.settings, &self.snapshot) {
            // A track was deleted/evicted/wiped: its position is gone from
            // every saved play order, persisted once. The orders themselves
            // never re-shuffle — only the removed entries drop out.
            self.persist_settings();
        }
        snapshot_changed
    }

    /// Request the engine worker to deliver one track's embedded album
    /// art (on demand; the snapshot/queue carry metadata only). Anti-spam:
    /// ids already fetched ([`AppCore::artwork`]) or already requested
    /// ([`AppCore::artwork_requested`]) are ignored. Returns `true` when
    /// a command was actually sent.
    pub fn request_artwork(&mut self, id: u64) -> bool {
        if self.artwork.contains_key(&id) || !self.artwork_requested.insert(id) {
            return false;
        }
        let _ = self.tx_cmd.send(EngineCommand::ArtworkFor(id));
        true
    }

    /// Track counts per grid entry (drives the real empty-channel path).
    pub fn counts(&self) -> HashMap<Entry, usize> {
        let mut m = HashMap::new();
        for e in [
            Entry::Morning,
            Entry::Daytime,
            Entry::Evening,
            Entry::Night,
            Entry::Midnight,
            Entry::Energetic,
            Entry::Mellow,
            Entry::Emotional,
            Entry::Dance,
            Entry::Relax,
            Entry::Upbeat,
            Entry::Lounge,
            Entry::Extreme,
        ] {
            m.insert(e, self.snapshot.count_for(e));
        }
        m.insert(Entry::Shuffle, self.snapshot.tracks.len());
        m.insert(Entry::Newly, self.snapshot.tracks.len());
        m.insert(
            Entry::Favourites,
            self.snapshot
                .tracks
                .iter()
                .filter(|t| self.settings.is_favourite(t.id))
                .count(),
        );
        m
    }

    /// Build the Now-Playing queue for `entry` from the real classified library.
    /// The order is the channel's SAVED pseudo-random order (generated once
    /// by [`order::ensure_channel_order`], persisted in `settings.json`,
    /// never re-shuffled in place — see the `order` module docs); `Newly`
    /// stays recency-ordered.
    pub fn set_channel(&mut self, entry: Entry) {
        self.current_channel = Some(entry);
        // Sync the saved order with the current library: first visit
        // generates it, deletions prune their positions, additions insert.
        if order::ensure_channel_order(&mut self.settings, &self.snapshot, entry) {
            self.persist_settings();
        }
        self.now_playing = self.build_queue(entry);
    }

    fn build_queue(&self, entry: Entry) -> Vec<QueueEntry> {
        build_queue(&self.snapshot, &self.settings, entry)
    }

    pub fn toggle_favourite(&mut self, id: u64) -> bool {
        let now = self.settings.toggle_favourite(id);
        if let Err(e) = settings::save(&self.data_dir, &self.settings) {
            eprintln!("settings save: {e}");
        }
        now
    }

    pub fn is_favourite(&self, id: u64) -> bool {
        self.settings.is_favourite(id)
    }

    // ---- Options library actions (real, engine-backed) ----

    pub fn request_scan(&mut self) {
        if !self.settings.music_dir.is_empty() {
            self.scan_requested = true;
            let _ = self.tx_cmd.send(EngineCommand::ScanAndAnalyze {
                music_dir: self.settings.music_dir.clone(),
            });
        }
    }

    pub fn request_rebuild(&mut self) {
        if !self.settings.music_dir.is_empty() {
            self.scan_requested = true;
            let _ = self.tx_cmd.send(EngineCommand::Rebuild {
                music_dir: self.settings.music_dir.clone(),
            });
        }
    }

    pub fn request_delete_all(&mut self) {
        let _ = self.tx_cmd.send(EngineCommand::DeleteAll);
    }

    /// Ask the engine worker to delete one track (the eviction of a track
    /// whose stored location reference points at a missing file). The worker
    /// republishes the snapshot once the rows are gone.
    pub fn request_remove_track(&mut self, id: u64) {
        let _ = self.tx_cmd.send(EngineCommand::RemoveTrack { id });
    }

    /// Bind the library to a newly picked music folder and persist it, so
    /// the import survives restart exactly like the `--music`/env binding.
    /// The folder is stored as a location reference — audio is never copied
    /// into the library database.
    pub fn set_music_dir(&mut self, dir: &std::path::Path) {
        self.settings.music_dir = dir.to_string_lossy().into_owned();
        if let Err(e) = settings::save(&self.data_dir, &self.settings) {
            eprintln!("settings save: {e}");
        }
    }

    pub fn clear_favourites(&mut self) {
        self.settings.clear_favourites();
        if let Err(e) = settings::save(&self.data_dir, &self.settings) {
            eprintln!("settings save: {e}");
        }
    }

    pub fn persist_settings(&mut self) {
        if let Err(e) = settings::save(&self.data_dir, &self.settings) {
            eprintln!("settings save: {e}");
        }
    }

    /// The user-data directory (`settings.json`, `library.db`, and the
    /// MPRIS album-art cache live here).
    pub fn data_dir(&self) -> &std::path::Path {
        &self.data_dir
    }

    /// Clean shutdown: cancel any running analysis, tell the worker to stop,
    /// stop playback, and join the worker thread.
    pub fn shutdown(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        let _ = self.tx_cmd.send(EngineCommand::Shutdown);
        self.playback.stop();
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

/// macroquad drops the main future when the window closes — the Drop path
/// is the shutdown hook: the worker sees the closed command channel (or the
/// explicit `Shutdown`) and exits with the `Library` connection finalized.
impl Drop for AppCore {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Track ids belonging to `entry` (the Now-Playing candidate set),
/// ascending. `Newly` returns an empty set: its queue is recency-ordered
/// and never saved-shuffled (see [`order`]). Shared by
/// [`order::ensure_channel_order`] and [`build_queue`] so the candidate
/// definition cannot drift between them.
fn candidate_ids(
    snapshot: &LibrarySnapshot,
    settings: &PersistedSettings,
    entry: Entry,
) -> Vec<u64> {
    let mut ids: Vec<u64> = match entry_channel_index(entry) {
        Some(i) => snapshot
            .tracks
            .iter()
            .filter(|t| t.channels[i])
            .map(|t| t.id)
            .collect(),
        None => match entry {
            Entry::Shuffle => snapshot.tracks.iter().map(|t| t.id).collect(),
            Entry::Favourites => snapshot
                .tracks
                .iter()
                .filter(|t| settings.is_favourite(t.id))
                .map(|t| t.id)
                .collect(),
            _ => Vec::new(),
        },
    };
    ids.sort_unstable();
    ids
}

/// Build the Now-Playing queue for `entry` from the real classified library.
/// Pure function of (snapshot, favourites, saved channel orders, entry) —
/// testable without booting the worker or an audio device.
///
/// Order: the channel's SAVED pseudo-random order when present (generated
/// once by [`order::ensure_channel_order`] and persisted — re-entering the
/// channel replays the same order, never re-shuffled); ids missing from the
/// saved order (added since it was last written) append at the tail in
/// ascending id order. Without a saved order (e.g. before the first visit,
/// or in tests) the deterministic id order applies. `Newly` keeps its
/// recency order. The candidate set is [`candidate_ids`], shared with
/// [`order::ensure_channel_order`] so the two cannot drift apart.
pub fn build_queue(
    snapshot: &LibrarySnapshot,
    settings: &PersistedSettings,
    entry: Entry,
) -> Vec<QueueEntry> {
    if entry == Entry::Newly {
        // Newly Added: most recently modified first — recency IS its
        // identity, never a saved shuffle.
        let mut v: Vec<&ClassifiedTrack> = snapshot.tracks.iter().collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.modified_epoch));
        return v.iter().map(|t| QueueEntry::from_track(t)).collect();
    }
    let ids = candidate_ids(snapshot, settings, entry);
    let by_id: HashMap<u64, &ClassifiedTrack> = snapshot.tracks.iter().map(|t| (t.id, t)).collect();
    let ordered: Vec<u64> = match settings.channel_orders.get(entry.key()) {
        Some(saved) => {
            let pos: HashMap<u64, usize> =
                saved.iter().enumerate().map(|(i, &id)| (id, i)).collect();
            // Stable sort: ids missing from the saved order keep ascending
            // id order at the tail.
            let mut v = ids;
            v.sort_by_key(|id| pos.get(id).copied().unwrap_or(usize::MAX));
            v
        }
        None => ids,
    };
    ordered
        .iter()
        .filter_map(|id| by_id.get(id))
        .map(|t| QueueEntry::from_track(t))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap_with(entries: &[(u64, &[usize], i64)]) -> LibrarySnapshot {
        let mut s = LibrarySnapshot::default();
        for (id, chans, mod_epoch) in entries {
            let mut c = [false; N_CHANNELS];
            for &i in *chans {
                c[i] = true;
            }
            s.tracks.push(ClassifiedTrack {
                id: *id,
                path: format!("/m/{id}.mp3"),
                title: format!("T{id}"),
                artist: "A".into(),
                album: "B".into(),
                duration_ms: 1000,
                modified_epoch: *mod_epoch,
                channels: c,
                normalizer_gain: None,
            });
        }
        s
    }

    #[test]
    fn build_queue_filters_by_channel_membership() {
        let snap = snap_with(&[(1, &[0], 10), (2, &[6], 20), (3, &[0, 6], 30)]);
        let s = PersistedSettings::default();
        // energetic = index 0 → tracks 1,3 ; dance = index 6 → tracks 2,3
        let q = build_queue(&snap, &s, Entry::Energetic);
        assert_eq!(q.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 3]);
        let q = build_queue(&snap, &s, Entry::Dance);
        assert_eq!(q.iter().map(|t| t.id).collect::<Vec<_>>(), vec![2, 3]);
    }

    #[test]
    fn newly_orders_by_recency_shuffle_is_all_favourites_filtered() {
        let snap = snap_with(&[(1, &[0], 10), (2, &[6], 30), (3, &[0], 20)]);
        let mut s = PersistedSettings::default();
        let q = build_queue(&snap, &s, Entry::Newly);
        assert_eq!(q.iter().map(|t| t.id).collect::<Vec<_>>(), vec![2, 3, 1]);
        let q = build_queue(&snap, &s, Entry::Shuffle);
        assert_eq!(q.len(), 3);
        s.toggle_favourite(2);
        let q = build_queue(&snap, &s, Entry::Favourites);
        assert_eq!(q.iter().map(|t| t.id).collect::<Vec<_>>(), vec![2]);
    }

    /// Missing-file eviction contract: the library stores location
    /// references, so evicting a track prunes its row from the snapshot and
    /// the rebuilt queue keeps the remaining order — with the position
    /// preserved (scene::rebind) playback continues with the NEXT track.
    #[test]
    fn eviction_prunes_the_track_and_keeps_queue_order() {
        let snap = snap_with(&[(1, &[0], 10), (2, &[0], 20), (3, &[0], 30)]);
        let s = PersistedSettings::default();
        let q = build_queue(&snap, &s, Entry::Energetic);
        assert_eq!(q.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 2, 3]);

        // The worker evicted track 2 (its file was missing): the published
        // snapshot no longer holds it.
        let pruned = LibrarySnapshot {
            tracks: snap.tracks.iter().filter(|t| t.id != 2).cloned().collect(),
        };
        let q = build_queue(&pruned, &s, Entry::Energetic);
        assert_eq!(q.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 3]);
        // Position 1 in the old queue (track 2) now indexes track 3 — the
        // next one — which is what `Scene::rebind` preserves.
        assert_eq!(q[1].id, 3);
    }

    /// Item 1: the core boots with NO resident artwork — the snapshot and
    /// queue are metadata-only, and art is fetched per id on demand
    /// (`request_artwork` → worker → `poll()` drains `EngineEvent::Artwork`
    /// into `artwork`). The anti-spam guard records every requested id, so
    /// a second request for the same id is a no-op.
    #[test]
    fn core_boots_without_resident_artwork_and_guards_requests() {
        let root = std::env::temp_dir().join(format!("mw-poc-artboot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut core = AppCore::new(root.clone(), None);
        // Wait for the worker's initial (empty) snapshot publish.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < deadline && !core.poll() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(core.artwork.is_empty(), "no artwork resident at boot");
        assert!(core.artwork_requested.is_empty());
        // The guard: first request sends, repeats do not.
        assert!(core.request_artwork(1));
        assert!(!core.request_artwork(1));
        assert!(core.artwork_requested.contains(&1));
        core.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The saved pseudo-random order (`settings.json` `channel_orders`)
    /// drives the queue; ids missing from the saved order (added since it
    /// was last written) append at the tail in ascending id order.
    #[test]
    fn build_queue_follows_saved_channel_order() {
        let snap = snap_with(&[(1, &[0], 10), (2, &[0], 20), (3, &[0], 30)]);
        let mut s = PersistedSettings::default();
        s.channel_orders.insert("energetic".into(), vec![3, 1, 2]);
        let q = build_queue(&snap, &s, Entry::Energetic);
        assert_eq!(q.iter().map(|t| t.id).collect::<Vec<_>>(), vec![3, 1, 2]);

        // A track added after the order was written lands at the tail.
        s.channel_orders.insert("energetic".into(), vec![2, 3]);
        let q = build_queue(&snap, &s, Entry::Energetic);
        assert_eq!(q.iter().map(|t| t.id).collect::<Vec<_>>(), vec![2, 3, 1]);
    }

    /// `set_channel` wiring: entering a channel generates + persists its
    /// saved pseudo-random order (`settings.json`), and re-entering reuses
    /// it unchanged — the queue never re-shuffles in place.
    #[test]
    fn set_channel_persists_the_saved_order() {
        let root = std::env::temp_dir().join(format!("mw-poc-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut core = AppCore::new(root.clone(), None);
        // Drive the snapshot in directly: the order logic is a pure
        // function of it (the worker's own publish races with this test).
        core.snapshot = LibrarySnapshot {
            tracks: (1..=8)
                .map(|id| ClassifiedTrack {
                    id,
                    path: format!("/m/{id}.mp3"),
                    title: format!("T{id}"),
                    artist: "A".into(),
                    album: "B".into(),
                    duration_ms: 1000,
                    modified_epoch: 0,
                    channels: [true; N_CHANNELS],
                    normalizer_gain: None,
                })
                .collect(),
        };
        core.set_channel(Entry::Energetic);
        let saved = core
            .settings
            .channel_orders
            .get("energetic")
            .cloned()
            .expect("saved order");
        assert_eq!(saved.len(), 8);
        // The queue plays in the saved order.
        assert_eq!(
            core.now_playing.iter().map(|t| t.id).collect::<Vec<_>>(),
            saved
        );
        // Persisted to disk (survives restart).
        let back = settings::load(&root);
        assert_eq!(back.channel_orders.get("energetic"), Some(&saved));
        // Re-entry: same order, never re-shuffled.
        core.set_channel(Entry::Energetic);
        assert_eq!(core.settings.channel_orders.get("energetic"), Some(&saved));
        core.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
