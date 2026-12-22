//! SQLite persistence: schema migrations, tracks, versioned analyses,
//! classifications, and Dynamic Normalizer loudness records. rusqlite with
//! the bundled SQLite (ADR-006).
//!
//! Feature vectors are stored as little-endian `f32` blobs — a fixed,
//! endian-explicit layout so stored vectors are byte-identical across
//! platforms (AGENTS.md §2).

use std::path::Path;

use rusqlite::{params, Connection};

use crate::error::CoreError;
use crate::models::{ChannelScores, FeatureVector, LoudnessRecord, ToneAxes, Track, TrackId};

/// Current schema version. Migrations are numbered and additive.
const SCHEMA_VERSION: i64 = 3;

/// Open (creating if needed) the library database at `path`.
pub struct Library {
    conn: Connection,
}

impl Library {
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        let conn = Connection::open(path).map_err(|e| CoreError::Storage(e.to_string()))?;
        Self::init(conn)
    }

    /// In-memory database for tests.
    pub fn open_in_memory() -> Result<Self, CoreError> {
        let conn = Connection::open_in_memory().map_err(|e| CoreError::Storage(e.to_string()))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, CoreError> {
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        if version < 1 {
            conn.execute_batch(
                "BEGIN;
                CREATE TABLE tracks (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT NOT NULL UNIQUE,
                    title TEXT,
                    artist TEXT,
                    album TEXT,
                    genre TEXT,
                    year INTEGER,
                    duration_ms INTEGER NOT NULL,
                    size_bytes INTEGER NOT NULL,
                    modified_epoch INTEGER NOT NULL
                );
                CREATE TABLE analyses (
                    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
                    algorithm_version TEXT NOT NULL,
                    feature_vector_version INTEGER NOT NULL,
                    features BLOB NOT NULL,
                    analyzed_at INTEGER NOT NULL
                );
                CREATE TABLE classifications (
                    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
                    weights_version TEXT NOT NULL,
                    axis_scores BLOB NOT NULL,
                    channel_scores BLOB NOT NULL,
                    classified_at INTEGER NOT NULL
                );
                PRAGMA user_version = 1;
                COMMIT;",
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        }
        if version < 2 {
            // v2: embedded album art per track (shells display it on the
            // now-playing cards; NULL = the file carries no embedded art).
            conn.execute_batch(
                "BEGIN;
                ALTER TABLE tracks ADD COLUMN artwork BLOB;
                PRAGMA user_version = 2;
                COMMIT;",
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        }
        if version < 3 {
            // v3: Dynamic Normalizer (ADR-018): per-track loudness + the
            // static playback gain it maps to, measured at analysis time.
            // A track with no row predates the feature — shells play it at
            // unity until it is re-analyzed (the scan backfills).
            conn.execute_batch(
                "BEGIN;
                CREATE TABLE loudness (
                    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
                    loudness_version INTEGER NOT NULL,
                    peak REAL NOT NULL,
                    rms REAL NOT NULL,
                    normalizer_gain REAL NOT NULL
                );
                PRAGMA user_version = 3;
                COMMIT;",
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        }
        debug_assert_eq!(SCHEMA_VERSION, 3);
        Ok(Self { conn })
    }

    // --- tracks ---

    /// Insert or refresh the track row for `track.path` (keyed by path).
    /// Returns the stable track id.
    pub fn upsert_track(&mut self, track: &Track) -> Result<TrackId, CoreError> {
        self.conn
            .execute(
                "INSERT INTO tracks (path, title, artist, album, genre, year,
                                     duration_ms, size_bytes, modified_epoch, artwork)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(path) DO UPDATE SET
                     title = excluded.title, artist = excluded.artist,
                     album = excluded.album, genre = excluded.genre,
                     year = excluded.year, duration_ms = excluded.duration_ms,
                     size_bytes = excluded.size_bytes,
                     modified_epoch = excluded.modified_epoch,
                     artwork = excluded.artwork",
                params![
                    track.path,
                    track.title,
                    track.artist,
                    track.album,
                    track.genre,
                    track.year.map(|y| y as i64),
                    track.duration_ms as i64,
                    track.size_bytes as i64,
                    track.modified_epoch,
                    track.artwork.as_deref(),
                ],
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let id = self
            .conn
            .query_row(
                "SELECT id FROM tracks WHERE path = ?1",
                params![track.path],
                |r| r.get::<_, i64>(0),
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(TrackId(id as u64))
    }

    /// Delete one track (keyed by id) together with its analysis and
    /// classification rows (the foreign keys cascade). Used by shells that
    /// store location references instead of copying audio: when a referenced
    /// file is found missing at playback time the track is evicted from the
    /// library rather than kept as a dangling reference.
    /// Returns `true` when a row existed and was deleted.
    pub fn delete_track(&mut self, id: TrackId) -> Result<bool, CoreError> {
        let n = self
            .conn
            .execute("DELETE FROM tracks WHERE id = ?1", params![id.0 as i64])
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(n > 0)
    }

    pub fn track_by_path(&self, path: &str) -> Result<Option<Track>, CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, path, title, artist, album, genre, year, duration_ms, size_bytes, modified_epoch, artwork FROM tracks WHERE path = ?1")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut rows = stmt
            .query_map(params![path], row_to_track)
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        match rows.next() {
            Some(r) => r.map(Some).map_err(|e| CoreError::Storage(e.to_string())),
            None => Ok(None),
        }
    }

    pub fn track_by_id(&self, id: TrackId) -> Result<Track, CoreError> {
        self.conn
            .query_row(
                "SELECT id, path, title, artist, album, genre, year, duration_ms, size_bytes, modified_epoch, artwork FROM tracks WHERE id = ?1",
                params![id.0 as i64],
                row_to_track,
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => CoreError::TrackNotFound(id.0),
                e => CoreError::Storage(e.to_string()),
            })
    }

    pub fn all_tracks(&self) -> Result<Vec<Track>, CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, path, title, artist, album, genre, year, duration_ms, size_bytes, modified_epoch, artwork FROM tracks ORDER BY id")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], row_to_track)
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| CoreError::Storage(e.to_string()))
    }

    /// Metadata-only variant of [`Library::all_tracks`]: same rows, same
    /// ordering by id, but the SELECT omits the `artwork` BLOB column —
    /// every returned `Track` carries `artwork: None`. Shells that display
    /// metadata first and fetch art on demand (via
    /// [`Library::track_artwork`]) use this to keep a whole-library
    /// snapshot O(metadata) instead of O(artwork bytes).
    pub fn all_tracks_meta(&self) -> Result<Vec<Track>, CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, path, title, artist, album, genre, year, duration_ms, size_bytes, modified_epoch FROM tracks ORDER BY id")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], row_to_track_meta)
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| CoreError::Storage(e.to_string()))
    }

    /// One track's embedded album-art BLOB: `Some(bytes)` when the file
    /// carries art, `None` when the `artwork` column is NULL **or the
    /// track does not exist** (a vanished track is "no art", never an
    /// error — shells race eviction against in-flight art requests).
    pub fn track_artwork(&self, id: TrackId) -> Result<Option<Vec<u8>>, CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT artwork FROM tracks WHERE id = ?1")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut rows = stmt
            .query_map(params![id.0 as i64], |r| r.get::<_, Option<Vec<u8>>>(0))
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        match rows.next() {
            Some(r) => r.map_err(|e| CoreError::Storage(e.to_string())),
            None => Ok(None),
        }
    }

    // --- analyses ---

    /// Store (replacing any previous) analysis for a track.
    pub fn store_analysis(
        &mut self,
        track_id: TrackId,
        fv: &FeatureVector,
    ) -> Result<(), CoreError> {
        let blob = f32_slice_to_blob(&fv.values);
        self.conn
            .execute(
                "INSERT INTO analyses (track_id, algorithm_version, feature_vector_version, features, analyzed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(track_id) DO UPDATE SET
                     algorithm_version = excluded.algorithm_version,
                     feature_vector_version = excluded.feature_vector_version,
                     features = excluded.features,
                     analyzed_at = excluded.analyzed_at",
                params![
                    track_id.0 as i64,
                    fv.algorithm_version,
                    fv.feature_vector_version as i64,
                    blob,
                    now_epoch()
                ],
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn analysis_for(&self, track_id: TrackId) -> Result<FeatureVector, CoreError> {
        self.conn
            .query_row(
                "SELECT algorithm_version, feature_vector_version, features FROM analyses WHERE track_id = ?1",
                params![track_id.0 as i64],
                |r| {
                    let algorithm_version: String = r.get(0)?;
                    let version: i64 = r.get(1)?;
                    let blob: Vec<u8> = r.get(2)?;
                    Ok(FeatureVector {
                        algorithm_version,
                        feature_vector_version: version as u32,
                        values: blob_to_f32_vec(&blob),
                    })
                },
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => CoreError::AnalysisMissing(track_id.0),
                e => CoreError::Storage(e.to_string()),
            })
    }

    // --- loudness (Dynamic Normalizer, ADR-018) ---

    /// Store (replacing any previous) loudness record for a track. Written
    /// at analysis time beside the feature vector; the gain is the pure
    /// function `moodwave_audio::loudness::normalizer_gain` of the measured
    /// loudness, stored once so playback never re-decodes.
    ///
    /// The track row must exist (the foreign key cascades on track delete).
    pub fn store_loudness(
        &mut self,
        track_id: TrackId,
        rec: &LoudnessRecord,
    ) -> Result<(), CoreError> {
        self.conn
            .execute(
                "INSERT INTO loudness (track_id, loudness_version, peak, rms, normalizer_gain)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(track_id) DO UPDATE SET
                     loudness_version = excluded.loudness_version,
                     peak = excluded.peak,
                     rms = excluded.rms,
                     normalizer_gain = excluded.normalizer_gain",
                params![
                    track_id.0 as i64,
                    rec.loudness_version as i64,
                    rec.peak,
                    rec.rms,
                    rec.normalizer_gain,
                ],
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }

    /// One track's loudness record: `Some(rec)` when the track was analyzed
    /// with loudness measurement, `None` when it predates the Dynamic
    /// Normalizer (or was never analyzed). A missing record is a state,
    /// never an error — shells play at unity until re-analysis.
    pub fn loudness_for(&self, track_id: TrackId) -> Result<Option<LoudnessRecord>, CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT loudness_version, peak, rms, normalizer_gain FROM loudness WHERE track_id = ?1")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut rows = stmt
            .query_map(params![track_id.0 as i64], row_to_loudness_record)
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        match rows.next() {
            Some(r) => r.map(Some).map_err(|e| CoreError::Storage(e.to_string())),
            None => Ok(None),
        }
    }

    /// Every stored loudness record in ONE query — `(track_id,
    /// LoudnessRecord)` ordered by track id, the whole-library seam for
    /// shells (same pattern as [`Library::all_classifications`]). Tracks
    /// without a record (pre-feature) are simply absent.
    pub fn all_loudness(&self) -> Result<Vec<(TrackId, LoudnessRecord)>, CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id, loudness_version, peak, rms, normalizer_gain FROM loudness ORDER BY track_id")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| {
                let track_id = r.get::<_, i64>(0)? as u64;
                Ok((
                    TrackId(track_id),
                    LoudnessRecord {
                        loudness_version: r.get::<_, i64>(1)? as u32,
                        peak: r.get(2)?,
                        rms: r.get(3)?,
                        normalizer_gain: r.get(4)?,
                    },
                ))
            })
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| CoreError::Storage(e.to_string()))
    }

    // --- classifications ---

    pub fn store_classification(
        &mut self,
        track_id: TrackId,
        axes: &ToneAxes,
        channels: &ChannelScores,
    ) -> Result<(), CoreError> {
        self.conn
            .execute(
                "INSERT INTO classifications (track_id, weights_version, axis_scores, channel_scores, classified_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(track_id) DO UPDATE SET
                     weights_version = excluded.weights_version,
                     axis_scores = excluded.axis_scores,
                     channel_scores = excluded.channel_scores,
                     classified_at = excluded.classified_at",
                params![
                    track_id.0 as i64,
                    axes.weights_version,
                    f32_slice_to_blob(&axes.scores),
                    f32_slice_to_blob(&channels.scores),
                    now_epoch()
                ],
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn classification_for(
        &self,
        track_id: TrackId,
    ) -> Result<(ToneAxes, ChannelScores), CoreError> {
        self.conn
            .query_row(
                "SELECT weights_version, axis_scores, channel_scores FROM classifications WHERE track_id = ?1",
                params![track_id.0 as i64],
                |r| {
                    let weights_version: String = r.get(0)?;
                    let axis_blob: Vec<u8> = r.get(1)?;
                    let channel_blob: Vec<u8> = r.get(2)?;
                    Ok((
                        ToneAxes {
                            scores: blob_to_f32_array(&axis_blob),
                            weights_version: weights_version.clone(),
                        },
                        ChannelScores {
                            scores: blob_to_f32_array(&channel_blob),
                            weights_version,
                        },
                    ))
                },
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => CoreError::AnalysisMissing(track_id.0),
                e => CoreError::Storage(e.to_string()),
            })
    }

    /// Every stored classification in ONE query — `(track_id,
    /// ChannelScores)` ordered by track id, the channel blob parsed
    /// exactly like [`Library::classification_for`]. Replaces the
    /// per-track `classification_for` loop when a shell needs the whole
    /// library's channel membership (N+1 queries → 1); the axis scores
    /// are not read (membership needs only the channel scores), and the
    /// returned `ChannelScores` — scores and `weights_version` — match
    /// `classification_for`'s channel component for the same rows.
    pub fn all_classifications(&self) -> Result<Vec<(TrackId, ChannelScores)>, CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id, weights_version, channel_scores FROM classifications ORDER BY track_id")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| {
                let track_id = r.get::<_, i64>(0)? as u64;
                let weights_version: String = r.get(1)?;
                let channel_blob: Vec<u8> = r.get(2)?;
                Ok((
                    TrackId(track_id),
                    ChannelScores {
                        scores: blob_to_f32_array(&channel_blob),
                        weights_version,
                    },
                ))
            })
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| CoreError::Storage(e.to_string()))
    }

    /// Delete every track, analysis, classification, and loudness record
    /// from the library (schema is kept). Used to rebuild the library with
    /// a different analysis engine.
    pub fn clear_all(&mut self) -> Result<(), CoreError> {
        self.conn
            .execute_batch(
                "BEGIN;
                DELETE FROM classifications;
                DELETE FROM analyses;
                DELETE FROM loudness;
                DELETE FROM tracks;
                COMMIT;",
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }
}

fn row_to_track(r: &rusqlite::Row<'_>) -> rusqlite::Result<Track> {
    Ok(Track {
        id: TrackId(r.get::<_, i64>(0)? as u64),
        path: r.get(1)?,
        title: r.get(2)?,
        artist: r.get(3)?,
        album: r.get(4)?,
        genre: r.get(5)?,
        year: r.get::<_, Option<i64>>(6)?.map(|y| y as u16),
        duration_ms: r.get::<_, i64>(7)? as u64,
        size_bytes: r.get::<_, i64>(8)? as u64,
        modified_epoch: r.get(9)?,
        artwork: r.get(10)?,
    })
}

/// Row mapper for the metadata-only SELECT ([`Library::all_tracks_meta`]):
/// identical to [`row_to_track`] minus the artwork BLOB column — the
/// column is not read at all, so `artwork` is always `None`.
fn row_to_track_meta(r: &rusqlite::Row<'_>) -> rusqlite::Result<Track> {
    Ok(Track {
        id: TrackId(r.get::<_, i64>(0)? as u64),
        path: r.get(1)?,
        title: r.get(2)?,
        artist: r.get(3)?,
        album: r.get(4)?,
        genre: r.get(5)?,
        year: r.get::<_, Option<i64>>(6)?.map(|y| y as u16),
        duration_ms: r.get::<_, i64>(7)? as u64,
        size_bytes: r.get::<_, i64>(8)? as u64,
        modified_epoch: r.get(9)?,
        artwork: None,
    })
}

/// Row mapper for the loudness SELECTs: `loudness_version` is stored as
/// INTEGER, the three scalars as REAL — f32 round-trips exactly through
/// SQLite's REAL (IEEE-754 double is a superset of f32; the f32→f64→f32
/// round trip is lossless).
fn row_to_loudness_record(r: &rusqlite::Row<'_>) -> rusqlite::Result<LoudnessRecord> {
    Ok(LoudnessRecord {
        loudness_version: r.get::<_, i64>(0)? as u32,
        peak: r.get(1)?,
        rms: r.get(2)?,
        normalizer_gain: r.get(3)?,
    })
}

fn f32_slice_to_blob(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn blob_to_f32_vec(blob: &[u8]) -> Vec<f32> {
    blob.as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}

fn blob_to_f32_array<const N: usize>(blob: &[u8]) -> [f32; N] {
    let mut out = [0.0f32; N];
    for (slot, b) in out.iter_mut().zip(blob.as_chunks::<4>().0.iter()) {
        *slot = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    }
    out
}

fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fresh scratch dir under the platform temp dir, unique per test.
    fn scratch_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("moodwave-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    fn sample_track(path: &str) -> Track {
        Track {
            id: TrackId(0),
            path: path.to_string(),
            title: Some("Test".into()),
            artist: Some("Artist".into()),
            album: Some("Album".into()),
            genre: Some("Rock".into()),
            year: Some(2001),
            duration_ms: 183_000,
            size_bytes: 4_000_000,
            modified_epoch: 1_000_000,
            artwork: None,
        }
    }

    #[test]
    fn upsert_is_idempotent_and_stable() {
        let mut lib = Library::open_in_memory().unwrap();
        let a = lib.upsert_track(&sample_track("/m/a.mp3")).unwrap();
        let b = lib.upsert_track(&sample_track("/m/a.mp3")).unwrap();
        assert_eq!(a, b);
        assert_eq!(lib.all_tracks().unwrap().len(), 1);
    }

    #[test]
    fn track_roundtrip() {
        let mut lib = Library::open_in_memory().unwrap();
        let mut t = sample_track("/m/b.mp3");
        let id = lib.upsert_track(&t).unwrap();
        t.id = id;
        assert_eq!(lib.track_by_id(id).unwrap(), t);
        assert_eq!(lib.track_by_path("/m/b.mp3").unwrap().unwrap(), t);
        assert!(lib.track_by_path("/nope.mp3").unwrap().is_none());
    }

    #[test]
    fn analysis_roundtrip_preserves_exact_f32() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib.upsert_track(&sample_track("/m/c.mp3")).unwrap();
        let fv = FeatureVector {
            algorithm_version: "0.1.0".into(),
            feature_vector_version: 1,
            values: vec![0.0, 0.5, 1.0, 0.3000001f32, 1e-12],
        };
        lib.store_analysis(id, &fv).unwrap();
        let got = lib.analysis_for(id).unwrap();
        assert_eq!(got, fv);
        // replace, not append
        lib.store_analysis(id, &fv).unwrap();
        assert_eq!(lib.analysis_for(id).unwrap(), fv);
    }

    #[test]
    fn missing_analysis_errors() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib.upsert_track(&sample_track("/m/d.mp3")).unwrap();
        assert!(matches!(
            lib.analysis_for(id),
            Err(CoreError::AnalysisMissing(_))
        ));
    }

    #[test]
    fn clear_all_removes_everything() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib.upsert_track(&sample_track("/m/e.mp3")).unwrap();
        let fv = FeatureVector {
            algorithm_version: "0.1.0".into(),
            feature_vector_version: 1,
            values: vec![0.5],
        };
        lib.store_analysis(id, &fv).unwrap();
        let axes = ToneAxes {
            scores: [0.5; 12],
            weights_version: "w1".into(),
        };
        let channels = ChannelScores {
            scores: [1.0; 13],
            weights_version: "w1".into(),
        };
        lib.store_classification(id, &axes, &channels).unwrap();
        lib.store_loudness(id, &loud_record(2, 0.5, 0.1, 1.25))
            .unwrap();
        lib.clear_all().unwrap();
        assert!(lib.all_tracks().unwrap().is_empty());
        assert!(matches!(
            lib.analysis_for(id),
            Err(CoreError::AnalysisMissing(_))
        ));
        assert!(lib.classification_for(id).is_err());
        // Loudness went with it: a wiped library has no records (a missing
        // record is "no gain stored", never an error).
        assert_eq!(lib.loudness_for(id).unwrap(), None);
        assert!(lib.all_loudness().unwrap().is_empty());
        // library stays usable after clearing
        let id2 = lib.upsert_track(&sample_track("/m/f.mp3")).unwrap();
        assert_eq!(lib.all_tracks().unwrap().len(), 1);
        assert_ne!(id2, id);
    }

    #[test]
    fn delete_track_removes_row_and_cascades() {
        let mut lib = Library::open_in_memory().unwrap();
        let keep = lib.upsert_track(&sample_track("/m/keep.mp3")).unwrap();
        let gone = lib.upsert_track(&sample_track("/m/gone.mp3")).unwrap();
        let fv = FeatureVector {
            algorithm_version: "0.1.0".into(),
            feature_vector_version: 1,
            values: vec![0.5],
        };
        lib.store_analysis(gone, &fv).unwrap();
        let axes = ToneAxes {
            scores: [0.5; 12],
            weights_version: "w1".into(),
        };
        let channels = ChannelScores {
            scores: [1.0; 13],
            weights_version: "w1".into(),
        };
        lib.store_classification(gone, &axes, &channels).unwrap();
        lib.store_loudness(gone, &loud_record(2, 0.4, 0.08, 1.5))
            .unwrap();

        // Existing id → deleted, analysis + classification + loudness
        // cascade away.
        assert!(lib.delete_track(gone).unwrap());
        assert_eq!(lib.track_by_path("/m/gone.mp3").unwrap(), None);
        assert!(matches!(
            lib.analysis_for(gone),
            Err(CoreError::AnalysisMissing(_))
        ));
        assert_eq!(lib.loudness_for(gone).unwrap(), None);
        assert!(lib.classification_for(gone).is_err());

        // Deleting again (or an unknown id) is a no-op, not an error.
        assert!(!lib.delete_track(gone).unwrap());
        assert!(!lib.delete_track(TrackId(u64::MAX)).unwrap());

        // Sibling rows survive untouched.
        assert_eq!(lib.all_tracks().unwrap().len(), 1);
        assert!(lib.track_by_path("/m/keep.mp3").is_ok());
        let _ = keep;
    }

    #[test]
    fn classification_roundtrip() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib.upsert_track(&sample_track("/m/e.mp3")).unwrap();
        let axes = ToneAxes {
            scores: [0.1; 12],
            weights_version: "0".into(),
        };
        let channels = ChannelScores {
            scores: [0.2; 13],
            weights_version: "0".into(),
        };
        lib.store_classification(id, &axes, &channels).unwrap();
        let (a, c) = lib.classification_for(id).unwrap();
        assert_eq!(a, axes);
        assert_eq!(c, channels);
    }
    /// ID3v2.3 tag carrying a single APIC frame (front cover) with `data`.
    /// The bytes are opaque to lofty (it stores them verbatim), so the test
    /// need not embed a decodable image.
    fn id3v23_with_apic(data: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.push(0u8); // text encoding: latin1
        body.extend_from_slice(b"image/png");
        body.push(0); // NUL-terminated mime
        body.push(3u8); // picture type: cover (front)
        body.push(0); // empty, NUL-terminated description
        body.extend_from_slice(data);
        let mut out = Vec::new();
        out.extend_from_slice(b"ID3");
        out.extend_from_slice(&[3, 0, 0]); // version 2.3, no flags
        let frame = 4 + 4 + 2 + body.len(); // name + size + flags + body
                                            // Synchsafe tag size.
        out.push((frame >> 21) as u8);
        out.push(((frame >> 14) & 0x7f) as u8);
        out.push(((frame >> 7) & 0x7f) as u8);
        out.push((frame & 0x7f) as u8);
        out.extend_from_slice(b"APIC");
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(&[0, 0]); // frame flags
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn artwork_roundtrips_and_is_replaced() {
        let mut lib = Library::open_in_memory().unwrap();
        let mut t = sample_track("/m/art.mp3");
        t.artwork = Some(vec![9, 8, 7]);
        let id = lib.upsert_track(&t).unwrap();
        assert_eq!(lib.track_by_id(id).unwrap().artwork, Some(vec![9, 8, 7]));
        // A rescan of a file that lost its embedded art clears the column.
        t.artwork = None;
        lib.upsert_track(&t).unwrap();
        assert_eq!(lib.track_by_id(id).unwrap().artwork, None);
    }

    /// `all_tracks_meta` is the metadata-only `all_tracks`: same rows in
    /// the same id order with identical metadata, but the artwork BLOB
    /// column is never read (every row carries `artwork: None`).
    #[test]
    fn all_tracks_meta_carries_metadata_never_artwork() {
        let mut lib = Library::open_in_memory().unwrap();
        let mut with_art = sample_track("/m/meta-a.mp3");
        with_art.artwork = Some(b"png-bytes".to_vec());
        lib.upsert_track(&with_art).unwrap();
        lib.upsert_track(&sample_track("/m/meta-b.mp3")).unwrap();

        let metas = lib.all_tracks_meta().unwrap();
        assert_eq!(metas.len(), 2);
        // Ordering by id, as `all_tracks`.
        assert!(metas[0].id.0 < metas[1].id.0);
        // Metadata identical to the full rows …
        let full = lib.all_tracks().unwrap();
        for (m, f) in metas.iter().zip(full.iter()) {
            assert_eq!(m.id, f.id);
            assert_eq!(m.path, f.path);
            assert_eq!(m.title, f.title);
            assert_eq!(m.artist, f.artist);
            assert_eq!(m.album, f.album);
            assert_eq!(m.genre, f.genre);
            assert_eq!(m.year, f.year);
            assert_eq!(m.duration_ms, f.duration_ms);
            assert_eq!(m.size_bytes, f.size_bytes);
            assert_eq!(m.modified_epoch, f.modified_epoch);
        }
        // … artwork never present, even for the row that has it.
        assert!(metas.iter().all(|t| t.artwork.is_none()));
    }

    /// `track_artwork`: single-BLOB fetch — the stored bytes when the
    /// file carries art, `None` when the column is NULL or the track is
    /// gone (a vanished track is "no art", never an error).
    #[test]
    fn track_artwork_fetches_one_blob_or_none() {
        let mut lib = Library::open_in_memory().unwrap();
        let mut with_art = sample_track("/m/single-art.mp3");
        with_art.artwork = Some(b"\x89PNG-fake".to_vec());
        let id_art = lib.upsert_track(&with_art).unwrap();
        let id_plain = lib
            .upsert_track(&sample_track("/m/single-plain.mp3"))
            .unwrap();

        assert_eq!(
            lib.track_artwork(id_art).unwrap().as_deref(),
            Some(&b"\x89PNG-fake"[..])
        );
        assert_eq!(lib.track_artwork(id_plain).unwrap(), None);
        // Unknown id: no row → no art (never an error).
        assert_eq!(lib.track_artwork(TrackId(u64::MAX)).unwrap(), None);
    }

    /// `all_classifications` (one query) must match the per-track
    /// `classification_for` results for the same rows: same ids, same
    /// scores, same weights version, ordered by track id; unclassified
    /// tracks are simply absent.
    #[test]
    fn all_classifications_matches_per_track_queries() {
        let mut lib = Library::open_in_memory().unwrap();
        let id_a = lib.upsert_track(&sample_track("/m/ac-a.mp3")).unwrap();
        let id_b = lib.upsert_track(&sample_track("/m/ac-b.mp3")).unwrap();
        let id_unclassified = lib.upsert_track(&sample_track("/m/ac-none.mp3")).unwrap();
        let axes_a = ToneAxes {
            scores: [0.1; 12],
            weights_version: "wA".into(),
        };
        let ch_a = ChannelScores {
            scores: [
                0.9, 0.0, 0.5, 1.0, 0.25, 0.75, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            ],
            weights_version: "wA".into(),
        };
        let axes_b = ToneAxes {
            scores: [0.2; 12],
            weights_version: "wB".into(),
        };
        let ch_b = ChannelScores {
            scores: [0.0; 13],
            weights_version: "wB".into(),
        };
        lib.store_classification(id_a, &axes_a, &ch_a).unwrap();
        lib.store_classification(id_b, &axes_b, &ch_b).unwrap();

        let all = lib.all_classifications().unwrap();
        assert_eq!(all.len(), 2, "unclassified track must be absent");
        assert_eq!(all[0].0, id_a);
        assert_eq!(all[1].0, id_b);
        // Byte-for-byte parity with the per-track queries.
        let (_axes, per_a) = lib.classification_for(id_a).unwrap();
        let (_axes, per_b) = lib.classification_for(id_b).unwrap();
        assert_eq!(all[0].1, per_a);
        assert_eq!(all[1].1, per_b);
        assert_eq!(all[0].1.weights_version, "wA");
        assert_eq!(all[1].1.weights_version, "wB");
        // The unclassified track has no entry and still errors per-track.
        assert!(!all.iter().any(|(id, _)| *id == id_unclassified));
        assert!(lib.classification_for(id_unclassified).is_err());
        // Empty library → empty result.
        lib.clear_all().unwrap();
        assert!(lib.all_classifications().unwrap().is_empty());
    }

    /// A loudness record with exact f32 values (no tolerance anywhere in
    /// the loudness tests: SQLite REAL round-trips f32 losslessly).
    fn loud_record(version: u32, peak: f32, rms: f32, gain: f32) -> LoudnessRecord {
        LoudnessRecord {
            loudness_version: version,
            peak,
            rms,
            normalizer_gain: gain,
        }
    }

    #[test]
    fn loudness_roundtrip_is_exact_and_missing_is_none() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib.upsert_track(&sample_track("/m/l.mp3")).unwrap();
        // Never analyzed → no record, and that is a state, not an error.
        assert_eq!(lib.loudness_for(id).unwrap(), None);

        // Bit-exact round trip. The rms/gain values are inexact in decimal
        // but exact as f32 (1/3, 2/3): the f32→REAL→f32 round trip must be
        // lossless for them too (REAL is a superset of f32).
        let rec = loud_record(2, 0.875, 1.0 / 3.0, 2.0 / 3.0);
        lib.store_loudness(id, &rec).unwrap();
        assert_eq!(lib.loudness_for(id).unwrap(), Some(rec));

        // Replacing (re-analysis) overwrites, never appends.
        let rec2 = loud_record(2, 0.5, 0.25, 0.8);
        lib.store_loudness(id, &rec2).unwrap();
        assert_eq!(lib.loudness_for(id).unwrap(), Some(rec2));
    }

    #[test]
    fn all_loudness_matches_per_track_queries() {
        let mut lib = Library::open_in_memory().unwrap();
        let a = lib.upsert_track(&sample_track("/m/l-a.mp3")).unwrap();
        let b = lib.upsert_track(&sample_track("/m/l-b.mp3")).unwrap();
        let c = lib.upsert_track(&sample_track("/m/l-c.mp3")).unwrap();
        let rec_a = loud_record(2, 0.9, 0.3, 0.4);
        let rec_b = loud_record(2, 0.1, 0.01, 3.0);
        lib.store_loudness(a, &rec_a).unwrap();
        lib.store_loudness(b, &rec_b).unwrap();
        // `c` stays record-less (pre-feature track): simply absent.

        let all = lib.all_loudness().unwrap();
        assert_eq!(all.len(), 2, "record-less track must be absent");
        assert_eq!(all[0].0, a);
        assert_eq!(all[1].0, b);
        assert_eq!(all[0].1, rec_a);
        assert_eq!(all[1].1, rec_b);
        // Byte-for-byte parity with the per-track queries.
        assert_eq!(lib.loudness_for(a).unwrap(), Some(rec_a));
        assert_eq!(lib.loudness_for(c).unwrap(), None);
        // Empty library → empty result.
        lib.clear_all().unwrap();
        assert!(lib.all_loudness().unwrap().is_empty());
    }

    /// A v2 database (pre-loudness schema) migrates additively: existing
    /// tracks/analyses/classifications survive, the loudness table appears,
    /// and records for the migrated rows read as "none" until re-analysis.
    #[test]
    fn v2_database_migrates_with_loudness_table() {
        let dir = scratch_dir("loudness-migrate");
        let path = dir.join("v2.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE tracks (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT NOT NULL UNIQUE,
                    title TEXT, artist TEXT, album TEXT, genre TEXT, year INTEGER,
                    duration_ms INTEGER NOT NULL, size_bytes INTEGER NOT NULL,
                    modified_epoch INTEGER NOT NULL,
                    artwork BLOB
                );
                CREATE TABLE analyses (
                    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
                    algorithm_version TEXT NOT NULL,
                    feature_vector_version INTEGER NOT NULL,
                    features BLOB NOT NULL,
                    analyzed_at INTEGER NOT NULL
                );
                CREATE TABLE classifications (
                    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
                    weights_version TEXT NOT NULL,
                    axis_scores BLOB NOT NULL,
                    channel_scores BLOB NOT NULL,
                    classified_at INTEGER NOT NULL
                );
                INSERT INTO tracks (path, duration_ms, size_bytes, modified_epoch)
                VALUES ('/m/old.mp3', 1, 1, 1);
                PRAGMA user_version = 2;",
            )
            .unwrap();
        }
        let mut lib = Library::open(&path).unwrap();
        // Old data intact.
        let t = lib.track_by_path("/m/old.mp3").unwrap().unwrap();
        assert_eq!(t.path, "/m/old.mp3");
        // Pre-feature record state: none.
        assert_eq!(lib.loudness_for(t.id).unwrap(), None);
        assert!(lib.all_loudness().unwrap().is_empty());
        // The migrated schema is writable: a record lands and reads back.
        let rec = loud_record(2, 0.75, 0.2, 1.1);
        lib.store_loudness(t.id, &rec).unwrap();
        assert_eq!(lib.loudness_for(t.id).unwrap(), Some(rec));
        drop(lib);
        // Survives reopen.
        let lib = Library::open(&path).unwrap();
        assert_eq!(lib.loudness_for(t.id).unwrap(), Some(rec));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn scan_extracts_embedded_artwork() {
        let dir = scratch_dir("artwork");
        let src = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/formats/tone.mp3"
        );
        let mp3 = std::fs::read(src).expect("read tone.mp3 fixture");
        let art: &[u8] = b"\x89PNG-fake-art-bytes";
        let mut tagged = id3v23_with_apic(art);
        tagged.extend_from_slice(&mp3);
        let path = dir.join("art.mp3");
        std::fs::write(&path, tagged).expect("write tagged mp3");

        let mut lib = Library::open_in_memory().unwrap();
        crate::scan::scan_directory(&mut lib, &dir).unwrap();
        let track = lib.track_by_path(path.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(track.artwork.as_deref(), Some(art));

        // A second scan of the same file keeps the art (unchanged path).
        crate::scan::scan_directory(&mut lib, &dir).unwrap();
        let track = lib.track_by_path(path.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(track.artwork.as_deref(), Some(art));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn v1_database_migrates_additively() {
        let dir = scratch_dir("migrate");
        let path = dir.join("legacy.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE tracks (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT NOT NULL UNIQUE,
                    title TEXT, artist TEXT, album TEXT, genre TEXT, year INTEGER,
                    duration_ms INTEGER NOT NULL, size_bytes INTEGER NOT NULL,
                    modified_epoch INTEGER NOT NULL
                );
                INSERT INTO tracks (path, duration_ms, size_bytes, modified_epoch)
                VALUES ('/m/old.mp3', 1, 1, 1);
                PRAGMA user_version = 1;",
            )
            .unwrap();
        }
        let lib = Library::open(&path).unwrap();
        let t = lib.track_by_path("/m/old.mp3").unwrap().unwrap();
        assert_eq!(t.artwork, None);
        assert_eq!(t.path, "/m/old.mp3");
        // The migrated schema is writable: art lands via a normal upsert.
        drop(lib);
        let mut lib = Library::open(&path).unwrap();
        let mut t = lib.track_by_path("/m/old.mp3").unwrap().unwrap();
        t.artwork = Some(vec![1, 2, 3]);
        lib.upsert_track(&t).unwrap();
        assert_eq!(
            lib.track_by_path("/m/old.mp3").unwrap().unwrap().artwork,
            Some(vec![1, 2, 3])
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;
    use crate::models::{ToneAxes, TrackId};

    fn track(path: &str, title: &str) -> Track {
        Track {
            id: TrackId(0),
            path: path.to_string(),
            title: Some(title.into()),
            artist: None,
            album: None,
            genre: None,
            year: None,
            duration_ms: 1000,
            size_bytes: 10,
            modified_epoch: 1,
            artwork: None,
        }
    }

    #[test]
    fn file_database_persists_across_reopen() {
        // Platform temp dir, unique per test: CI runners have no
        // `/tmp/opencode`, and parallel tests must not collide.
        let path = std::env::temp_dir().join(format!("moodwave-storage-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let mut lib = Library::open(&path).unwrap();
            lib.upsert_track(&track("/m/persist.mp3", "Kept")).unwrap();
        }
        let lib = Library::open(&path).unwrap();
        let t = lib.track_by_path("/m/persist.mp3").unwrap().unwrap();
        assert_eq!(t.title.as_deref(), Some("Kept"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn upsert_updates_existing_fields() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.upsert_track(&track("/m/u.mp3", "Old")).unwrap();
        lib.upsert_track(&track("/m/u.mp3", "New")).unwrap();
        let t = lib.track_by_path("/m/u.mp3").unwrap().unwrap();
        assert_eq!(t.title.as_deref(), Some("New"));
        assert_eq!(lib.all_tracks().unwrap().len(), 1);
    }

    #[test]
    fn analysis_replaces_previous_version() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib.upsert_track(&track("/m/v.mp3", "V")).unwrap();
        let v1 = FeatureVector {
            algorithm_version: "0.1.0".into(),
            feature_vector_version: 1,
            values: vec![1.0; 30],
        };
        let mut v2 = v1.clone();
        v2.algorithm_version = "0.2.0".into();
        v2.values = vec![0.5; 30];
        lib.store_analysis(id, &v1).unwrap();
        lib.store_analysis(id, &v2).unwrap();
        assert_eq!(lib.analysis_for(id).unwrap(), v2);
    }

    #[test]
    fn missing_track_errors() {
        let lib = Library::open_in_memory().unwrap();
        assert!(matches!(
            lib.track_by_id(TrackId(999)),
            Err(CoreError::TrackNotFound(999))
        ));
    }

    #[test]
    fn classification_upsert_replaces() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib.upsert_track(&track("/m/c.mp3", "C")).unwrap();
        let axes = ToneAxes {
            scores: [0.1; 12],
            weights_version: "1".into(),
        };
        let ch = ChannelScores {
            scores: [0.1; 13],
            weights_version: "1".into(),
        };
        lib.store_classification(id, &axes, &ch).unwrap();
        let axes2 = ToneAxes {
            scores: [0.9; 12],
            weights_version: "2".into(),
        };
        let ch2 = ChannelScores {
            scores: [0.9; 13],
            weights_version: "2".into(),
        };
        lib.store_classification(id, &axes2, &ch2).unwrap();
        let (a, c) = lib.classification_for(id).unwrap();
        assert_eq!(a, axes2);
        assert_eq!(c, ch2);
    }
}
