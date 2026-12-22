//! Typed application state + event/command contracts (Phase 9 §5).
//!
//! These are the ONLY shapes that cross the boundary between the Macroquad
//! presentation layer and the engine integration layer. The UI never touches
//! `rusqlite` or DSP directly. Everything here is a concrete Rust enum/struct —
//! no stringly-typed protocol.

use std::path::PathBuf;

use crate::channels::Entry;

/// Channel-count of the classifier output. Matches
/// `moodwave_core::models::Channel::ALL` and the PoC `tokens::CHANNEL_HUES`
/// dot-grid order (verified identical in Phase 9 discovery §9).
pub const N_CHANNELS: usize = 13;

/// Display-ready, classified view of one library track. Built by the engine
/// worker from the SQLite `tracks` + `classifications` tables. Metadata
/// only: embedded album art is NOT carried here — the shell fetches it on
/// demand per track (`EngineCommand::ArtworkFor` → `EngineEvent::Artwork`)
/// so resident artwork stays O(on-screen cards), not O(library).
#[derive(Debug, Clone)]
pub struct ClassifiedTrack {
    pub id: u64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Duration in milliseconds (from the stored tag row).
    pub duration_ms: u64,
    /// File modification time, unix epoch seconds (drives "Newly Added").
    pub modified_epoch: i64,
    /// Channel membership, ordered to match `Channel::ALL` / `CHANNEL_HUES`.
    /// `true` = the frozen engine classified this track into that channel.
    pub channels: [bool; N_CHANNELS],
    /// Static playback gain for the Dynamic Normalizer (ADR-018), measured
    /// at analysis time; `None` = the record predates the feature (plays at
    /// unity until re-analyzed). Carried on the snapshot/queue so playback
    /// never touches the DB.
    pub normalizer_gain: Option<f32>,
}

/// The full classified library, as observed by the UI. One copy lives in the
/// application layer; screens read it, never duplicate it.
#[derive(Debug, Clone, Default)]
pub struct LibrarySnapshot {
    pub tracks: Vec<ClassifiedTrack>,
}

impl LibrarySnapshot {
    pub fn count_for(&self, entry: Entry) -> usize {
        match entry_channel_index(entry) {
            Some(i) => self.tracks.iter().filter(|t| t.channels[i]).count(),
            None => match entry {
                // Utility entries: Shuffle = every track; Newly = every track
                // (ordered by recency when shown); Favourites is resolved by the
                // caller against the persisted favourites set.
                Entry::Shuffle | Entry::Newly => self.tracks.len(),
                _ => 0,
            },
        }
    }
}

/// One entry in the Now-Playing queue: a classified track plus the playback
/// path. The queue is the real, channel-filtered library slice. Like
/// [`ClassifiedTrack`] it carries no artwork bytes — the renderer resolves
/// covers through the on-demand artwork map (`AppCore::artwork`).
#[derive(Debug, Clone)]
pub struct QueueEntry {
    pub id: u64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Duration in milliseconds (from the stored tag row).
    pub duration_ms: u64,
    pub channels: [bool; N_CHANNELS],
    /// Dynamic Normalizer playback gain (ADR-018); `None` = record predates
    /// the feature (plays at unity). See [`ClassifiedTrack::normalizer_gain`].
    pub normalizer_gain: Option<f32>,
}

impl QueueEntry {
    pub(crate) fn from_track(t: &ClassifiedTrack) -> Self {
        QueueEntry {
            id: t.id,
            path: t.path.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            duration_ms: t.duration_ms,
            channels: t.channels,
            normalizer_gain: t.normalizer_gain,
        }
    }
}

/// High-level engine lifecycle status, surfaced to the UI (progress + errors).
/// `Analyzing.current` and the `Error` payload are written by the worker
/// but not displayed (the web status wording carries no per-track name,
/// and errors surface as the update counter + stderr seam) — kept as the
/// worker contract for future use.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum EngineStatus {
    Idle,
    Scanning,
    Analyzing {
        done: usize,
        total: usize,
        current: String,
    },
    Ready,
    Error(String),
}

/// Worker → UI events (drained non-blocking each frame).
#[derive(Debug, Clone)]
pub enum EngineEvent {
    Status(EngineStatus),
    Snapshot(LibrarySnapshot),
    /// Embedded album-art bytes for one track, answered to an
    /// [`EngineCommand::ArtworkFor`]. The `Vec` is EMPTY when the file
    /// carries no art — never fabricated; the renderer draws its
    /// placeholder cover for empty/absent bytes.
    Artwork(u64, Vec<u8>),
    Error(String),
}

/// UI → worker commands.
#[derive(Debug, Clone)]
pub enum EngineCommand {
    /// Scan `music_dir` and analyze any track lacking a current classification.
    ScanAndAnalyze { music_dir: String },
    /// Wipe the library rows, then scan + analyze everything (Options:
    /// "Clear and Rebuild").
    Rebuild { music_dir: String },
    /// Remove every track/analysis/classification (Options: "Delete All Music").
    DeleteAll,
    /// Delete one track (row + analysis + classification) — the eviction of
    /// a track whose stored location reference points at a missing file.
    /// The library holds references, never copies, so a vanished file removes
    /// the track instead of leaving a dangling reference.
    RemoveTrack { id: u64 },
    /// Deliver one track's embedded album art (on demand; the snapshot and
    /// queue carry metadata only). Answered with [`EngineEvent::Artwork`].
    ArtworkFor(u64),
    /// Stop the worker (app shutdown).
    Shutdown,
}

/// Map a PoC grid entry to its classifier-channel index (into `Channel::ALL` /
/// `CHANNEL_HUES`), or `None` for the utility entries (Shuffle / Favourites /
/// Newly Added).
pub fn entry_channel_index(entry: Entry) -> Option<usize> {
    match entry {
        Entry::Energetic => Some(0),
        Entry::Relax => Some(1),
        Entry::Upbeat => Some(2),
        Entry::Mellow => Some(3),
        Entry::Lounge => Some(4),
        Entry::Emotional => Some(5),
        Entry::Dance => Some(6),
        Entry::Extreme => Some(7),
        Entry::Morning => Some(8),
        Entry::Daytime => Some(9),
        Entry::Evening => Some(10),
        Entry::Night => Some(11),
        Entry::Midnight => Some(12),
        Entry::Shuffle | Entry::Favourites | Entry::Newly => None,
    }
}

/// The deterministic fallback queue used by shot mode and by an empty library,
/// transcribed from the frozen reference shots (Phase 8). Channels are all-false
/// (shot mode draws the fabricated dot grid, not real membership).
pub fn fallback_queue() -> Vec<QueueEntry> {
    let mk = |id: u64, title: &str, artist: &str, album: &str| QueueEntry {
        id,
        path: String::new(),
        title: title.to_string(),
        artist: artist.to_string(),
        album: album.to_string(),
        duration_ms: 0,
        channels: [false; N_CHANNELS],
        // Shot mode draws fabricated data: no real track, no stored gain.
        normalizer_gain: None,
    };
    vec![
        mk(
            0,
            "I'm Gone (Album Version)",
            "3 Doors Down",
            "3 Doors Down",
        ),
        mk(1, "Test Track 3", "Test Artist", "Test Album"),
        mk(2, "Test Track 6", "Test Artist", "Test Album"),
        mk(3, "Test Track 2", "Test Artist", "Test Album"),
        mk(4, "Test Track 4", "Test Artist", "Test Album"),
        mk(5, "Test Track 5", "Test Artist", "Test Album"),
    ]
}

/// Where the application keeps its runtime user data (DB, settings, logs).
/// Platform conventions (Phase 9 §10): never inside the executable.
pub fn default_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("MOODWAVE_DATA_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir());
        base.join("moodwave")
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir());
        home.join("Library")
            .join("Application Support")
            .join("moodwave")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            PathBuf::from(xdg).join("moodwave")
        } else {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            home.join(".local").join("share").join("moodwave")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_index_matches_channel_all_order() {
        // The 13 classifier entries map to distinct indices 0..12, matching the
        // CHANNEL_HUES / Channel::ALL order asserted in tokens.rs.
        let entries = [
            Entry::Energetic,
            Entry::Relax,
            Entry::Upbeat,
            Entry::Mellow,
            Entry::Lounge,
            Entry::Emotional,
            Entry::Dance,
            Entry::Extreme,
            Entry::Morning,
            Entry::Daytime,
            Entry::Evening,
            Entry::Night,
            Entry::Midnight,
        ];
        let idx: Vec<Option<usize>> = entries.iter().copied().map(entry_channel_index).collect();
        let flat: Vec<usize> = idx.iter().flatten().copied().collect();
        assert_eq!(flat, (0..13).collect::<Vec<_>>());
        assert_eq!(entry_channel_index(Entry::Shuffle), None);
        assert_eq!(entry_channel_index(Entry::Favourites), None);
        assert_eq!(entry_channel_index(Entry::Newly), None);
    }

    #[test]
    fn snapshot_count_for_channel_and_shuffle() {
        let mut snap = LibrarySnapshot::default();
        let mut t = ClassifiedTrack {
            id: 1,
            path: "a".into(),
            title: "A".into(),
            artist: "".into(),
            album: "".into(),
            duration_ms: 0,
            modified_epoch: 0,
            channels: [false; N_CHANNELS],
            normalizer_gain: None,
        };
        t.channels[0] = true; // energetic
        snap.tracks.push(t.clone());
        t.id = 2;
        t.channels = [false; N_CHANNELS];
        snap.tracks.push(t);
        assert_eq!(snap.count_for(Entry::Energetic), 1);
        assert_eq!(snap.count_for(Entry::Dance), 0);
        assert_eq!(snap.count_for(Entry::Shuffle), 2);
        assert_eq!(snap.count_for(Entry::Newly), 2);
    }

    #[test]
    fn fallback_queue_matches_reference_shots() {
        // Relocated from the Phase 8 npview test: the deterministic fallback
        // queue must keep the frozen reference-shot metadata.
        let q = fallback_queue();
        assert_eq!(q.len(), 6);
        assert_eq!(q[0].title, "I'm Gone (Album Version)");
        assert_eq!(q[0].artist, "3 Doors Down");
        assert_eq!(q[1].title, "Test Track 3");
        assert_eq!(q[2].title, "Test Track 6");
    }
}
