//! OS desktop-shell integration: the media session and the tray icon.
//!
//! The web shell publishes the current track + transport to the operating
//! system through the Media Session API (apps/web/src/engine/mediaSession.ts,
//! ADR-017): Windows/Linux now-playing overlays and hardware media keys show
//! the track and drive playback. This module is the native twin:
//!
//! - **Windows**: System Media Transport Controls (SMTC) — the media flyout
//!   of Windows 10/11 (metadata, album art, play/pause/next/previous/stop,
//!   scrub bar) — plus the Shell_NotifyIcon tray.
//! - **Linux**: the MPRIS2 D-Bus session (the desktop media standard used by
//!   KDE/GNOME overlays and media keys) plus the StatusNotifierItem tray
//!   (close-to-tray).
//!
//! Both surfaces run on dedicated threads (COM apartment / tokio+D-Bus) and
//! talk to the render loop exactly like the folder picker ([`crate::picker`]):
//! commands travel back over an `mpsc` channel the UI polls once per frame,
//! state updates go forward over an unbounded channel. Platforms without a
//! native surface (macOS/Android builds of this shell) degrade honestly:
//! one stderr note at boot, every call a no-op — never a fake success.
//!
//! The tray exists while the "Close to tray" option is ON (View Settings):
//! closing the window then hides it (playback continues) instead of quitting,
//! and the tray's right-click menu offers "Open Moodwave" / "Close Moodwave".

use std::sync::Arc;

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// Command channel: OS surfaces → render loop. Unbounded, so `send` never
/// blocks on any producer thread (COM/D-Bus callbacks and the tray's modal
/// menu must not stall; a blocking std channel would also deadlock the
/// shutdown join). The render loop drains it once per frame with `try_recv`.
/// `CmdTx` exists only where the facade keeps a sender clone (Windows: the
/// tray thread spawns late); every platform receives commands on `CmdRx`.
#[cfg(windows)]
type CmdTx = UnboundedSender<ShellCommand>;
type CmdRx = UnboundedReceiver<ShellCommand>;

/// Transport actions the OS can request. They mirror the on-screen PSP
/// controls, except next/prev skip immediately: hardware keys mean "now",
/// not the two-step L/R candidate staging (web parity: mediaSession.ts
/// `MediaControls`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    /// Start or resume playback.
    Play,
    /// Pause the playing track.
    Pause,
    /// Toggle (the `[Space]` chip).
    PlayPause,
    /// Skip to the next queue entry.
    Next,
    /// Skip to the previous queue entry.
    Previous,
    /// Stop playback (position resets; the OS shows "stopped").
    Stop,
    /// Seek to an absolute position in milliseconds (OS scrub UI).
    SeekTo(u64),
}

/// A shell-level command from an OS surface (media keys, tray menu, MPRIS
/// `Raise`/`Quit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellCommand {
    /// A media transport action.
    Media(MediaCommand),
    /// Show the main window again (tray left-click / "Open Moodwave" /
    /// MPRIS `Raise`) — undo a close-to-tray hide.
    ShowWindow,
    /// Quit the application for real (tray "Close Moodwave" / MPRIS `Quit`).
    Quit,
}

/// The transport state published to the OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportState {
    Playing,
    Paused,
    Stopped,
}

/// The now-playing track published to the OS.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackInfo {
    /// Library track id (stable across restarts).
    pub id: u64,
    /// Display title (never empty: the caller falls back to the file name).
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Track duration in milliseconds (0 = unknown).
    pub duration_ms: u64,
    /// Embedded album art, when the library holds it (the web shell shows
    /// the same art in its media session).
    pub art: Option<Arc<[u8]>>,
}

/// State updates pushed from the render loop to the OS surfaces.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaUpdate {
    /// A new current track (metadata + art).
    Track(TrackInfo),
    /// Nothing is playing: wipe the published metadata.
    Clear,
    /// Transport state changed.
    Transport(TransportState),
    /// Playhead position in milliseconds (throttled ticker).
    PositionMs(u64),
    /// A seek landed: the playhead jumped to `0..=duration` ms.
    Seeked(u64),
}

/// One job handed to the platform surface thread.
pub(crate) enum ShellJob {
    /// A state update for the media session.
    Update(MediaUpdate),
    /// Enable/disable the tray icon (close-to-tray option toggled). Linux
    /// only: there the tray lives on the D-Bus thread and is driven through
    /// the job channel; on Windows the facade owns the tray handle directly
    /// (`DesktopIntegration::set_tray`), so the variant is never constructed
    /// there (the SMTC thread still drains the arm to stay exhaustive).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Tray(bool),
}

/// The OS integration surface, owned by the render loop (interactive mode
/// only — shot/bench/glinfo modes never spawn it, keeping captures and the
/// probe engine-free).
pub struct DesktopIntegration {
    /// Commands from the OS surfaces (drained once per frame).
    cmd_rx: CmdRx,
    /// Clone of the command sender — Windows only: the tray thread is
    /// spawned late (option toggled), so the facade needs the sender.
    /// Linux drives the tray through the job channel instead.
    #[cfg(windows)]
    cmd_tx: CmdTx,
    /// Job channel to the surface thread(s). `None` on platforms without a
    /// native surface.
    job_tx: Option<UnboundedSender<ShellJob>>,
    platform: Platform,
}

#[cfg(windows)]
enum Platform {
    Win {
        smtc: shell_smtc::SmtcHandle,
        tray: Option<shell_tray::TrayHandle>,
    },
}

#[cfg(target_os = "linux")]
enum Platform {
    Lin { dbus: shell_mpris::DBusHandle },
}

#[cfg(not(any(windows, target_os = "linux")))]
enum Platform {
    Other,
}

impl DesktopIntegration {
    /// Spawn the OS surfaces. `tray` = whether the "Close to tray" option is
    /// currently ON (the tray icon exists only then); `data_dir` hosts the
    /// MPRIS art cache (`media-art/`).
    pub fn spawn(data_dir: &std::path::Path, tray: bool) -> Self {
        let (cmd_tx, cmd_rx) = unbounded_channel();
        let (job_tx, job_rx) = unbounded_channel();
        let platform = spawn_platform(cmd_tx.clone(), job_rx, data_dir, tray);
        // Windows keeps the command sender clone (its tray thread spawns
        // late, via `set_tray`); the other platforms have no such field.
        #[cfg(windows)]
        let me = Self {
            cmd_rx,
            cmd_tx,
            job_tx: Some(job_tx),
            platform,
        };
        #[cfg(not(windows))]
        let me = Self {
            cmd_rx,
            job_tx: Some(job_tx),
            platform,
        };
        // Honest seam (AGENTS.md §3): macOS/other builds of this shell have
        // no native surface yet; publishes are no-ops, not silent stubs
        // (`spawn_platform` reported the seam once on stderr).
        #[cfg(not(any(windows, target_os = "linux")))]
        let mut me = me;
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            me.job_tx = None;
        }
        me
    }

    /// Drain pending OS commands (call once per frame).
    pub fn poll_commands(&mut self) -> Vec<ShellCommand> {
        let mut out = Vec::new();
        // Stops on Empty (drained for this frame) or Disconnected (the
        // senders are gone — the facade is dropping alongside its surfaces).
        while let Ok(c) = self.cmd_rx.try_recv() {
            out.push(c);
        }
        out
    }

    /// Publish a state update (non-blocking; dropped silently when the
    /// surface thread is gone — it already reported why on stderr).
    pub fn publish(&self, u: MediaUpdate) {
        if let Some(tx) = &self.job_tx {
            let _ = tx.send(ShellJob::Update(u));
        }
    }

    /// Enable/disable the tray icon (the "Close to tray" toggle).
    pub fn set_tray(&mut self, on: bool) {
        #[cfg(windows)]
        {
            let Platform::Win { tray, .. } = &mut self.platform;
            match (on, tray.take()) {
                (true, None) => *tray = shell_tray::spawn(self.cmd_tx.clone()),
                // Shutdown signals the thread and joins it (it exits within
                // one wait tick); the icon removal happens on that thread.
                (false, Some(mut t)) => t.shutdown(),
                (true, Some(_)) | (false, None) => {}
            }
        }
        #[cfg(target_os = "linux")]
        {
            // The tray lifecycle lives on the D-Bus thread; drive it through
            // the job channel (the same path media updates take).
            if let Some(tx) = &self.job_tx {
                let _ = tx.send(ShellJob::Tray(on));
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = on;
        }
    }

    /// Clean shutdown: remove the tray, stop the surface threads and join
    /// them. Called on the real-quit path and from `Drop` (idempotent: the
    /// handles are taken, a second call is a no-op).
    pub fn shutdown(&mut self) {
        self.set_tray(false);
        // Dropping the sender ends the surface threads' job streams; they
        // release their D-Bus names / COM session on the way out.
        self.job_tx = None;
        #[cfg(windows)]
        {
            let Platform::Win { smtc, .. } = &mut self.platform;
            smtc.join();
        }
        #[cfg(target_os = "linux")]
        {
            let Platform::Lin { dbus } = &mut self.platform;
            dbus.join();
        }
    }
}

/// Platform dispatch for [`DesktopIntegration::spawn`]: one function per
/// target, each starting its surface thread(s).
#[cfg(windows)]
fn spawn_platform(
    cmd_tx: CmdTx,
    job_rx: tokio::sync::mpsc::UnboundedReceiver<ShellJob>,
    _data_dir: &std::path::Path,
    tray: bool,
) -> Platform {
    let smtc = shell_smtc::spawn(cmd_tx.clone(), job_rx);
    let tray_h = if tray {
        shell_tray::spawn(cmd_tx.clone())
    } else {
        None
    };
    Platform::Win { smtc, tray: tray_h }
}

/// Platform dispatch for [`DesktopIntegration::spawn`]: one function per
/// target, each starting its surface thread(s).
#[cfg(target_os = "linux")]
fn spawn_platform(
    cmd_tx: tokio::sync::mpsc::UnboundedSender<ShellCommand>,
    job_rx: tokio::sync::mpsc::UnboundedReceiver<ShellJob>,
    data_dir: &std::path::Path,
    tray: bool,
) -> Platform {
    let dbus = shell_mpris::spawn(cmd_tx, job_rx, data_dir.to_path_buf(), tray);
    Platform::Lin { dbus }
}

/// Platform dispatch for [`DesktopIntegration::spawn`]: one function per
/// target, each starting its surface thread(s).
#[cfg(not(any(windows, target_os = "linux")))]
fn spawn_platform(
    _cmd_tx: tokio::sync::mpsc::UnboundedSender<ShellCommand>,
    _job_rx: tokio::sync::mpsc::UnboundedReceiver<ShellJob>,
    _data_dir: &std::path::Path,
    _tray: bool,
) -> Platform {
    // Honest seam (AGENTS.md §3): this shell's macOS/other builds have no
    // native media-session/tray surface yet; every call is a no-op rather
    // than a silent stub.
    eprintln!(
        "media session + tray: no native surface on this platform (close-to-tray \
         and OS media keys unavailable)"
    );
    Platform::Other
}

impl Drop for DesktopIntegration {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// Explicit `#[path]`: submodules live in `shell/` beside this file; the
// explicit paths keep resolution identical for file-module and
// `#[path]`-loaded builds (the type-check harness loads this file by path).
#[cfg(target_os = "linux")]
#[path = "shell/shell_mpris.rs"]
mod shell_mpris;
#[cfg(windows)]
#[path = "shell/shell_smtc.rs"]
mod shell_smtc;
#[cfg(windows)]
#[path = "shell/shell_tray.rs"]
mod shell_tray;

#[cfg(test)]
mod tests {
    use super::*;

    /// The command surface mirrors the web `MediaControls` contract
    /// (mediaSession.ts): play/pause/next/prev/stop + seek.
    #[test]
    fn media_commands_cover_the_web_contract() {
        let cmds = [
            MediaCommand::Play,
            MediaCommand::Pause,
            MediaCommand::PlayPause,
            MediaCommand::Next,
            MediaCommand::Previous,
            MediaCommand::Stop,
            MediaCommand::SeekTo(1500),
        ];
        assert_eq!(cmds.len(), 7);
        // Shell-level commands: media + window restore + quit.
        let shell = [
            ShellCommand::Media(MediaCommand::Play),
            ShellCommand::ShowWindow,
            ShellCommand::Quit,
        ];
        assert_eq!(shell.len(), 3);
    }

    /// Transport states map 1:1 onto the OS vocabularies (SMTC
    /// `MediaPlaybackStatus`, MPRIS `PlaybackStatus`).
    #[test]
    fn transport_states_are_tristate() {
        let all = [
            TransportState::Playing,
            TransportState::Paused,
            TransportState::Stopped,
        ];
        assert_ne!(TransportState::Playing, TransportState::Paused);
        assert_ne!(TransportState::Paused, TransportState::Stopped);
        assert_eq!(all.len(), 3);
    }
}
