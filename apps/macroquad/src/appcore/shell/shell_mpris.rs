//! Linux desktop integration: the MPRIS2 media session + the
//! StatusNotifierItem tray icon, on one D-Bus thread.
//!
//! The native twin of the web shell's Media Session integration
//! (apps/web/src/engine/mediaSession.ts, ADR-017): MPRIS2 is the freedesktop
//! standard every Linux desktop media surface speaks — KDE/GNOME overlays
//! show the track + album art, hardware media keys and media applets drive
//! playback (`Play`/`Pause`/`PlayPause`/`Stop`/`Next`/`Previous`/`Seek`/
//! `SetPosition`), and `Raise`/`Quit` reach the window.
//!
//! Thread model (mirrors the folder picker, `crate::picker`): a dedicated
//! thread hosts a small tokio runtime; zbus's session-bus connection, the
//! `org.mpris.MediaPlayer2` object server (root + Player interfaces on one
//! path, as separate objects sharing one state) and the ksni tray service
//! all live on it. Commands (media keys, tray menu, `Raise`/`Quit`) travel
//! back to the render loop as [`ShellCommand`]s over the shared `mpsc`
//! channel; state updates ([`MediaUpdate`]) and tray lifecycle
//! ([`ShellJob::Tray`]) flow in over the unbounded job channel.
//!
//! The tray icon is the app's own mark (`assets/icon.png` — the same Moodwave
//! web mark the Windows installer renders into `app.ico`), decoded at startup
//! and scaled to a 32 px ARGB32 pixmap; its right-click menu offers **Open
//! Moodwave** / **Close Moodwave**.
//!
//! Honesty contract: without a session bus (a bare WSL shell, a headless
//! host) there is nothing to register against — the thread reports it on
//! stderr once and exits; the in-app transport keeps working, the OS surfaces
//! simply stay absent. Album art is published as a `file://` URI cached under
//! `<data dir>/media-art/` (one file, the current track's; MPRIS clients
//! read art from URIs, never from memory).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::mpsc::UnboundedSender;
use zbus::zvariant::{ObjectPath, Value};

use super::{MediaCommand, MediaUpdate, ShellCommand, ShellJob};

/// The MPRIS object path + bus name + interface names (freedesktop spec).
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const MPRIS_NAME: &str = "org.mpris.MediaPlayer2.Moodwave";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

/// The app mark for the tray (the same file the Windows installer renders
/// into `app.ico`; provenance: `docs/UI_REFERENCES/PROVENANCE.md` — our own
/// web mark, no Sony assets). Embedded: the tray must work from any CWD
/// (AppImage, installer shortcut).
const TRAY_ICON_PNG: &[u8] = include_bytes!("../../../assets/icon.png");

/// The MPRIS metadata map (`a{sv}`): a plain string→variant dict. zvariant
/// gives `HashMap<String, Value>` the `a{sv}` signature directly (the map
/// `Type` impl) and serializes the entries as variants, so no newtype is
/// needed — and the zbus property path (`Value::from`) accepts it as-is.
type MetaMap = HashMap<String, Value<'static>>;

/// The shared player state behind the D-Bus interfaces.
#[derive(Default)]
struct MprisState {
    status: String,
    metadata: MetaMap,
    position_us: u64,
}

/// State + command channel shared by the root and Player interface objects
/// (one `Arc`, two registrations at the same object path — the zbus object
/// server keys interfaces by name per node).
struct MprisShared {
    cmd_tx: UnboundedSender<ShellCommand>,
    state: Mutex<MprisState>,
}

impl MprisShared {
    /// Lock the state, recovering from a poisoned lock (a handler panic must
    /// not brick the session).
    fn state(&self) -> std::sync::MutexGuard<'_, MprisState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&self, c: MediaCommand) {
        // Unbounded channel: never blocks the D-Bus dispatch thread (a
        // blocking send here would also deadlock the shutdown join); Err
        // only when the render loop is gone — nothing to deliver to.
        let _ = self.cmd_tx.send(ShellCommand::Media(c));
    }
}

// ---- org.mpris.MediaPlayer2 (root) --------------------------------------

/// The root interface object. All properties are read-only from zbus's
/// perspective — the change notifications go out as the MPRIS spec signals
/// (`Metadata`, `PlaybackStatus`) from the job loop, hence
/// `emits_changed_signal = "const"`.
struct MprisRoot(Arc<MprisShared>);

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl MprisRoot {
    #[zbus(property(emits_changed_signal = "const"))]
    fn identity(&self) -> String {
        "Moodwave".into()
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    /// Show the main window (undo a close-to-tray hide).
    fn raise(&self) {
        let _ = self.0.cmd_tx.send(ShellCommand::ShowWindow);
    }

    /// Quit the application for real (tray "Close Moodwave" equivalent).
    fn quit(&self) {
        let _ = self.0.cmd_tx.send(ShellCommand::Quit);
    }

    fn open_uri(&self, _uri: String) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::NotSupported(
            "opening URIs is not supported".into(),
        ))
    }
}

// ---- org.mpris.MediaPlayer2.Player ---------------------------------------

/// The Player interface object (transport methods + the published state).
struct MprisPlayer(Arc<MprisShared>);

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl MprisPlayer {
    fn play(&self) {
        self.0.send(MediaCommand::Play);
    }
    fn pause(&self) {
        self.0.send(MediaCommand::Pause);
    }
    fn play_pause(&self) {
        self.0.send(MediaCommand::PlayPause);
    }
    fn stop(&self) {
        self.0.send(MediaCommand::Stop);
    }
    fn next(&self) {
        self.0.send(MediaCommand::Next);
    }
    fn previous(&self) {
        self.0.send(MediaCommand::Previous);
    }

    /// Relative seek (µs offset from the current position; the MPRIS spec
    /// types positions as int64 — `x` on the wire).
    fn seek(&self, offset: i64) -> zbus::fdo::Result<()> {
        let pos = self.0.state().position_us as i64;
        let target = (pos + offset).max(0) as u64;
        self.0.send(MediaCommand::SeekTo(target / 1000));
        Ok(())
    }

    /// Absolute seek (µs within the current track).
    fn set_position(
        &self,
        _track_id: zbus::zvariant::ObjectPath<'_>,
        position: i64,
    ) -> zbus::fdo::Result<()> {
        self.0
            .send(MediaCommand::SeekTo(position.max(0) as u64 / 1000));
        Ok(())
    }

    fn open_uri(&self, _uri: String) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::NotSupported(
            "opening URIs is not supported".into(),
        ))
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn playback_status(&self) -> String {
        self.0.state().status.clone()
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn metadata(&self) -> zbus::fdo::Result<MetaMap> {
        Ok(self.0.state().metadata.clone())
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn volume(&self) -> f64 {
        1.0
    }
    /// Playhead position in µs (int64 per the MPRIS spec).
    #[zbus(property(emits_changed_signal = "const"))]
    fn position(&self) -> i64 {
        self.0.state().position_us.min(i64::MAX as u64) as i64
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn can_seek(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn can_go_next(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn can_go_previous(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn shuffle(&self) -> bool {
        false
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn loop_status(&self) -> String {
        "None".into()
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn rate(&self) -> f64 {
        1.0
    }
}

// ---- The tray service (StatusNotifierItem via ksni) ----------------------

/// The tray item: left-click restores the window; the right-click menu offers
/// Open / Close. Both hand off to the render loop over the command channel —
/// the ksni docs are explicit that activate callbacks must not block.
struct MoodwaveTray {
    cmd_tx: UnboundedSender<ShellCommand>,
    /// The app mark as ARGB32 (network byte order), ready for `IconPixmap`.
    argb: Vec<u8>,
}

impl ksni::Tray for MoodwaveTray {
    fn id(&self) -> String {
        "Moodwave".into()
    }
    fn title(&self) -> String {
        "Moodwave".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![ksni::Icon {
            width: TRAY_ICON_PX,
            height: TRAY_ICON_PX,
            data: self.argb.clone(),
        }]
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        // Unbounded channel: never blocks the ksni dispatch (the ksni docs
        // are explicit that activate callbacks must not block); Err only
        // when the render loop is gone.
        let _ = self.cmd_tx.send(ShellCommand::ShowWindow);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: "Open Moodwave".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.cmd_tx.send(ShellCommand::ShowWindow);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Close Moodwave".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.cmd_tx.send(ShellCommand::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Tray pixmap size (hosts render 22–48 px; 32 covers all of them).
const TRAY_ICON_PX: i32 = 32;

/// Decode the embedded app mark and convert it to the ARGB32 (network byte
/// order) pixmap the StatusNotifierItem spec requires. Returns empty on a
/// decode failure — the icon then simply does not render (the menu still
/// works; never a fabricated icon).
fn tray_argb() -> Vec<u8> {
    let Ok(img) = image::load_from_memory(TRAY_ICON_PNG) else {
        eprintln!("tray: app icon decode failed");
        return Vec::new();
    };
    let img = img.resize_to_fill(
        TRAY_ICON_PX as u32,
        TRAY_ICON_PX as u32,
        image::imageops::FilterType::Lanczos3,
    );
    let rgba = img.to_rgba8();
    let mut data = Vec::with_capacity((TRAY_ICON_PX * TRAY_ICON_PX * 4) as usize);
    for p in rgba.pixels() {
        // SNI IconPixmap: ARGB32, network (big-endian) byte order.
        data.extend_from_slice(&[p[3], p[0], p[1], p[2]]);
    }
    data
}

// ---- The D-Bus thread ----------------------------------------------------

/// Handle to the D-Bus thread (MPRIS + tray).
pub struct DBusHandle {
    join: Option<JoinHandle<()>>,
}

impl DBusHandle {
    /// Wait for the thread to exit (it stops right after the job channel
    /// closes, releasing the bus name and the tray). Idempotent: the handle
    /// is taken.
    pub fn join(&mut self) {
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
    }
}

/// Spawn the D-Bus thread. `tray` = the close-to-tray option's current state.
pub fn spawn(
    cmd_tx: UnboundedSender<ShellCommand>,
    job_rx: UnboundedReceiver<ShellJob>,
    data_dir: PathBuf,
    tray: bool,
) -> DBusHandle {
    match std::thread::Builder::new()
        .name("moodwave-dbus".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    eprintln!("mpris/tray: runtime unavailable: {e} — surfaces disabled");
                    return;
                }
            };
            rt.block_on(run(cmd_tx, job_rx, data_dir, tray));
        }) {
        Ok(h) => DBusHandle { join: Some(h) },
        Err(e) => {
            eprintln!("mpris/tray: thread unavailable: {e} — surfaces disabled");
            DBusHandle { join: None }
        }
    }
}

async fn run(
    cmd_tx: UnboundedSender<ShellCommand>,
    mut job_rx: UnboundedReceiver<ShellJob>,
    data_dir: PathBuf,
    tray: bool,
) {
    // The session bus: without one there is nothing to register against —
    // report it once and stay out of the way (the app keeps working).
    let builder = match zbus::connection::Builder::session() {
        Ok(b) => b,
        Err(e) => {
            eprintln!(
                "mpris/tray: session bus unavailable ({e}) — media session and tray disabled"
            );
            return;
        }
    };
    let conn = match builder.build().await {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "mpris/tray: session bus unavailable ({e}) — media session and tray disabled"
            );
            return;
        }
    };

    let shared = Arc::new(MprisShared {
        cmd_tx: cmd_tx.clone(),
        state: Mutex::new(MprisState {
            status: "Stopped".into(),
            ..Default::default()
        }),
    });
    // Both interfaces live on the one MPRIS path (the object server keys
    // interfaces by name per node).
    if let Err(e) = conn
        .object_server()
        .at(MPRIS_PATH, MprisRoot(Arc::clone(&shared)))
        .await
    {
        eprintln!("mpris: root interface registration failed: {e}");
    }
    if let Err(e) = conn
        .object_server()
        .at(MPRIS_PATH, MprisPlayer(Arc::clone(&shared)))
        .await
    {
        eprintln!("mpris: player interface registration failed: {e}");
    }
    if let Err(e) = conn.request_name(MPRIS_NAME).await {
        // Without the well-known name no MPRIS client can find the player;
        // stay honest rather than serve a session nobody can reach.
        eprintln!("mpris: bus name {MPRIS_NAME} unavailable: {e} — media session disabled");
        return;
    }

    let mut tray_handle = if tray {
        spawn_tray(&cmd_tx).await
    } else {
        None
    };

    loop {
        match job_rx.recv().await {
            Some(ShellJob::Update(u)) => apply_update(&shared, &conn, &data_dir, u).await,
            Some(ShellJob::Tray(on)) => match (on, tray_handle.take()) {
                (true, None) => tray_handle = spawn_tray(&cmd_tx).await,
                (false, Some(h)) => {
                    h.shutdown().await;
                }
                _ => {}
            },
            // The render loop is gone (real quit or shutdown): release the
            // tray and the bus name, then exit.
            None => break,
        }
    }
    if let Some(h) = tray_handle {
        h.shutdown().await;
    }
    // `conn` drops here: the bus name is released and the object server
    // disappears from the session bus.
}

async fn spawn_tray(cmd_tx: &UnboundedSender<ShellCommand>) -> Option<ksni::Handle<MoodwaveTray>> {
    use ksni::TrayMethods;
    let tray = MoodwaveTray {
        cmd_tx: cmd_tx.clone(),
        argb: tray_argb(),
    };
    match tray.spawn().await {
        Ok(h) => Some(h),
        Err(e) => {
            // No tray host (WSLg, a bare X session) — the menu simply has
            // nowhere to appear; the close-to-tray window hiding still works.
            eprintln!("tray: StatusNotifierItem unavailable ({e}) — no tray icon");
            None
        }
    }
}

/// Apply one state update: store it, then emit the MPRIS signals clients
/// watch (`Metadata`, `PlaybackStatus`, `Seeked`) + the generic
/// `PropertiesChanged` for the status. A failed emit never blocks playback.
/// Signal bodies are bare values (no one-element tuples): D-Bus encodes a
/// single argument identically either way, and every type here implements
/// `Type` (hence `DynamicType` via the blanket impl) + `Serialize`.
async fn apply_update(
    shared: &MprisShared,
    conn: &zbus::Connection,
    data_dir: &Path,
    u: MediaUpdate,
) {
    match u {
        MediaUpdate::Track(t) => {
            let meta = build_metadata(&t, data_dir);
            shared.state().metadata = meta.clone();
            let _ = conn
                .emit_signal(
                    None::<zbus::names::BusName<'_>>,
                    MPRIS_PATH,
                    PLAYER_IFACE,
                    "Metadata",
                    &meta,
                )
                .await;
        }
        MediaUpdate::Clear => {
            let empty: MetaMap = HashMap::new();
            shared.state().metadata = empty.clone();
            let _ = conn
                .emit_signal(
                    None::<zbus::names::BusName<'_>>,
                    MPRIS_PATH,
                    PLAYER_IFACE,
                    "Metadata",
                    &empty,
                )
                .await;
        }
        MediaUpdate::Transport(s) => {
            let status = match s {
                super::TransportState::Playing => "Playing",
                super::TransportState::Paused => "Paused",
                super::TransportState::Stopped => "Stopped",
            };
            shared.state().status = status.to_string();
            let _ = conn
                .emit_signal(
                    None::<zbus::names::BusName<'_>>,
                    MPRIS_PATH,
                    PLAYER_IFACE,
                    "PlaybackStatus",
                    &status,
                )
                .await;
            // The generic D-Bus property-change signal, for clients that
            // watch Properties instead of the MPRIS signals.
            let mut changed: HashMap<&str, Value<'static>> = HashMap::new();
            changed.insert("PlaybackStatus", Value::Str(status.into()));
            let _ = conn
                .emit_signal(
                    None::<zbus::names::BusName<'_>>,
                    MPRIS_PATH,
                    "org.freedesktop.DBus.Properties",
                    "PropertiesChanged",
                    &(PLAYER_IFACE, changed, Vec::<&str>::new()),
                )
                .await;
        }
        MediaUpdate::PositionMs(ms) => {
            shared.state().position_us = ms.saturating_mul(1000);
        }
        MediaUpdate::Seeked(ms) => {
            let us = ms.saturating_mul(1000);
            shared.state().position_us = us;
            let _ = conn
                .emit_signal(
                    None::<zbus::names::BusName<'_>>,
                    MPRIS_PATH,
                    PLAYER_IFACE,
                    "Seeked",
                    &(us.min(i64::MAX as u64) as i64),
                )
                .await;
        }
    }
}

/// Build the MPRIS metadata map for a track (spec keys: `mpris:trackid`
/// (object path), `mpris:artUrl` (string), `mpris:length` (µs, int64 per
/// the spec), `Title`, `Artist`, `Album`).
fn build_metadata(t: &super::TrackInfo, data_dir: &Path) -> MetaMap {
    let mut m: MetaMap = HashMap::new();
    if let Ok(path) = ObjectPath::try_from(format!("/org/mpris/MediaPlayer2/Track/{}", t.id)) {
        m.insert("mpris:trackid".into(), Value::ObjectPath(path));
    }
    if let Some(art) = t.art.as_deref() {
        if let Some(uri) = write_art_file(data_dir, t.id, art) {
            m.insert("mpris:artUrl".into(), Value::from(uri));
        }
    }
    // Owned strings: `Str` (a cheap str) boxes them, so the map is 'static
    // and outlives the `TrackInfo` reference.
    m.insert("Title".into(), Value::from(t.title.clone()));
    m.insert("Artist".into(), Value::from(t.artist.clone()));
    m.insert("Album".into(), Value::from(t.album.clone()));
    m.insert(
        "mpris:length".into(),
        Value::I64(t.duration_ms.saturating_mul(1000).min(i64::MAX as u64) as i64),
    );
    m
}

/// Cache the track's album art under `<data dir>/media-art/<id>.<ext>` and
/// return its `file://` URI (MPRIS clients read art from URIs). Only the
/// current track's file is kept. `None` when the bytes are neither JPEG nor
/// PNG (the formats ID3/FLAC art carries) or the write fails — the metadata
/// then simply has no `artUrl`.
fn write_art_file(data_dir: &Path, id: u64, art: &[u8]) -> Option<String> {
    let ext = if art.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if art.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        "png"
    } else {
        return None;
    };
    let dir = data_dir.join("media-art");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{id}.{ext}"));
    std::fs::write(&path, art).ok()?;
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            if e.path() != path {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Some(file_uri(&path))
}

/// A `file://` URI for a local path (percent-encoded per RFC 8089's unreserved
/// set; the data dir is ours, so the encoding is belt-and-braces).
fn file_uri(path: &Path) -> String {
    let s = path.to_string_lossy();
    let mut out = String::from("file://");
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The metadata map carries the spec keys with the right value types
    /// (track id = object path, length = µs, strings), and the art URL is
    /// only present when the bytes are a recognizable image format.
    #[test]
    fn metadata_maps_the_spec_keys() {
        let dir = std::env::temp_dir().join(format!("mw-poc-mpris-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let t = super::super::TrackInfo {
            id: 7,
            title: "T".into(),
            artist: "A".into(),
            album: "B".into(),
            duration_ms: 210_000,
            art: Some(std::sync::Arc::from(&b"\xff\xd8\xff fake jpeg"[..])),
        };
        let m = build_metadata(&t, &dir);
        assert!(matches!(
            m.get("mpris:trackid"),
            Some(Value::ObjectPath(p)) if p.as_str() == "/org/mpris/MediaPlayer2/Track/7"
        ));
        // Length is µs, typed int64 per the MPRIS spec.
        assert!(matches!(
            m.get("mpris:length"),
            Some(Value::I64(210_000_000))
        ));
        assert!(matches!(m.get("Title"), Some(Value::Str(_))));
        assert!(matches!(m.get("Artist"), Some(Value::Str(_))));
        assert!(matches!(m.get("Album"), Some(Value::Str(_))));
        let art = m.get("mpris:artUrl").expect("art url");
        match art {
            Value::Str(s) => assert!(s.starts_with("file://"), "{s}"),
            other => panic!("unexpected art value {other:?}"),
        }
        // The cached file exists and is the only one kept.
        let cached = dir.join("media-art");
        let files: Vec<_> = std::fs::read_dir(&cached).unwrap().flatten().collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name().to_string_lossy(), "7.jpg");

        // Non-image art bytes: no artUrl, no file.
        let t2 = super::super::TrackInfo {
            art: Some(std::sync::Arc::from(&b"not an image"[..])),
            ..t
        };
        let m2 = build_metadata(&t2, &dir);
        assert!(!m2.contains_key("mpris:artUrl"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The file URI escapes everything outside the unreserved set (a space
    /// in the data dir must survive the round trip).
    #[test]
    fn file_uri_escapes() {
        let p = Path::new("/tmp/a b/c-d_e.txt");
        let uri = file_uri(p);
        assert!(uri.starts_with("file:///tmp/"), "{uri}");
        assert!(uri.contains("a%20b"), "{uri}");
        assert!(uri.contains("c-d_e.txt"), "{uri}");
    }

    /// The tray pixmap is the app mark decoded to ARGB32: 32×32, four bytes
    /// per pixel, alpha in the first byte (network order).
    #[test]
    fn tray_icon_decodes_to_argb32() {
        let data = tray_argb();
        assert_eq!(data.len(), (TRAY_ICON_PX * TRAY_ICON_PX * 4) as usize);
    }
}
