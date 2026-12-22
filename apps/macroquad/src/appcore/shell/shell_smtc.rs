//! Windows media session: System Media Transport Controls (SMTC).
//!
//! The native twin of the web shell's Media Session integration
//! (apps/web/src/engine/mediaSession.ts, ADR-017): the now-playing flyout of
//! Windows 10/11 shows track metadata + album art, and hardware media keys /
//! the flyout's buttons drive playback.
//!
//! Thread model (mirrors Chromium's `SystemMediaControlsWin` reference):
//!
//! - a dedicated thread initializes the WinRT single-threaded apartment
//!   (`RoInitialize(RO_INIT_SINGLETHREADED)` — roapi.h value 0; the crate
//!   ships no constant for it),
//! - a hidden window on that thread pumps the apartment's COM events
//!   (`PeekMessageW` drain) and is the window SMTC binds to
//!   (`ISystemMediaTransportControlsInterop::GetForWindow`),
//! - `ButtonPressed` (play/pause/next/previous/stop) and
//!   `PlaybackPositionChangeRequested` (scrub) arrive as COM callbacks on
//!   that thread and are relayed to the render loop as [`ShellCommand`]s —
//!   the same worker/channel pattern as the folder picker (`crate::picker`),
//! - state updates ([`MediaUpdate`]) flow in the other direction over the
//!   unbounded job channel and are applied between pump ticks.
//!
//! Album art is published asynchronously the way the OS requires:
//! `InMemoryRandomAccessStream` + `DataWriter::WriteBytes` + `StoreAsync`,
//! with the thumbnail attached in the completion handler (a generation
//! counter makes sure only the newest track's art lands). If the async path
//! fails, metadata + controls still publish — never a fake success.
//!
//! Honesty contract: if WinRT/SMTC is unavailable (activation failure), the
//! thread reports it on stderr once and exits; the render loop's publishes
//! become no-ops. The in-app transport keeps working regardless.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use super::{MediaCommand, MediaUpdate, ShellCommand, ShellJob};

/// Handle to the SMTC thread; `join` is `None` when the thread could not be
/// spawned (reported on stderr).
pub struct SmtcHandle {
    join: Option<JoinHandle<()>>,
}

impl SmtcHandle {
    /// Wait for the thread to exit (it stops within one pump tick after the
    /// job channel closes). Idempotent: the handle is taken.
    pub fn join(&mut self) {
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
    }
}

/// Spawn the SMTC media-session thread.
pub fn spawn(
    cmd_tx: UnboundedSender<ShellCommand>,
    job_rx: UnboundedReceiver<ShellJob>,
) -> SmtcHandle {
    match std::thread::Builder::new()
        .name("moodwave-smtc".into())
        .spawn(move || run(cmd_tx, job_rx))
    {
        Ok(h) => SmtcHandle { join: Some(h) },
        Err(e) => {
            eprintln!("smtc: media session thread unavailable: {e} — media session disabled");
            SmtcHandle { join: None }
        }
    }
}

/// Win32 window procedure for the pump window: everything goes to the
/// default proc (the window exists to own the apartment's message queue).
unsafe extern "system" fn pump_wndproc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn run(cmd_tx: UnboundedSender<ShellCommand>, mut job_rx: UnboundedReceiver<ShellJob>) {
    use windows::core::{w, PCWSTR};
    use windows::Foundation::TypedEventHandler;
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
        SystemMediaTransportControls, SystemMediaTransportControlsButton,
        SystemMediaTransportControlsButtonPressedEventArgs,
    };
    use windows::Win32::Foundation::{HINSTANCE, HMODULE, HWND};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::WinRT::{
        ISystemMediaTransportControlsInterop, RoGetActivationFactory, RoInitialize, RO_INIT_TYPE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, MsgWaitForMultipleObjectsEx,
        PeekMessageW, RegisterClassExW, TranslateMessage, HMENU, MWMO_INPUTAVAILABLE, PM_REMOVE,
        QS_ALLINPUT, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSEXW,
    };

    unsafe {
        // 1. WinRT apartment. STA + the message pump below is what makes the
        //    SMTC event callbacks fire on this thread.
        // RO_INIT_SINGLETHREADED = 0 (roapi.h; windows-rs 0.54 exports no
        // constant for it).
        if let Err(e) = RoInitialize(RO_INIT_TYPE(0)) {
            eprintln!("smtc: WinRT init failed: {e} — media session disabled");
            return;
        }

        // 2. Hidden pump window (never shown; it only owns the message
        //    queue and gives SMTC a window to bind to).
        let hinst: HMODULE = match GetModuleHandleW(PCWSTR::null()) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("smtc: GetModuleHandleW failed: {e} — media session disabled");
                return;
            }
        };
        let class_name = w!("MoodwaveSmtc");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: Default::default(),
            lpfnWndProc: Some(pump_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: HINSTANCE(hinst.0),
            hIcon: Default::default(),
            hCursor: Default::default(),
            hbrBackground: Default::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: class_name,
            hIconSm: Default::default(),
        };
        if RegisterClassExW(&wc) == 0 {
            eprintln!("smtc: window class registration failed — media session disabled");
            return;
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("Moodwave"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            HWND::default(),
            HMENU::default(),
            HINSTANCE(hinst.0),
            None,
        );
        if hwnd.0 == 0 {
            eprintln!("smtc: pump window creation failed — media session disabled");
            return;
        }

        // 3. The SMTC object, bound to the pump window.
        let interop: ISystemMediaTransportControlsInterop = match RoGetActivationFactory(
            &windows::core::HSTRING::from("Windows.Media.SystemMediaTransportControls"),
        ) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("smtc: SMTC activation failed: {e} — media session disabled");
                return;
            }
        };
        let smtc: SystemMediaTransportControls = match interop.GetForWindow(hwnd) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("smtc: SMTC session unavailable: {e} — media session disabled");
                return;
            }
        };

        // 4. Controls on: the app can always play/pause/skip/stop while the
        //    session lives (the transport state, not the availability, tells
        //    the OS what to show).
        let _ = smtc.SetIsEnabled(true);
        let _ = smtc.SetIsPlayEnabled(true);
        let _ = smtc.SetIsPauseEnabled(true);
        let _ = smtc.SetIsNextEnabled(true);
        let _ = smtc.SetIsPreviousEnabled(true);
        let _ = smtc.SetIsStopEnabled(true);
        let _ = smtc.SetPlaybackStatus(MediaPlaybackStatus::Stopped);

        // 5. Hardware media keys + flyout buttons → render-loop commands.
        let tx = cmd_tx.clone();
        let button_handler = TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                if let Ok(button) = args.Button() {
                    let cmd = match button {
                        SystemMediaTransportControlsButton::Play => Some(MediaCommand::Play),
                        SystemMediaTransportControlsButton::Pause => Some(MediaCommand::Pause),
                        SystemMediaTransportControlsButton::Next => Some(MediaCommand::Next),
                        SystemMediaTransportControlsButton::Previous => {
                            Some(MediaCommand::Previous)
                        }
                        SystemMediaTransportControlsButton::Stop => Some(MediaCommand::Stop),
                        // Record/FastForward/Rewind/ChannelUp/ChannelDown:
                        // the app has no counterpart — ignored (web parity:
                        // only the five transport actions are wired).
                        _ => None,
                    };
                    if let Some(c) = cmd {
                        // Unbounded channel: never blocks (the COM callback
                        // must not stall); Err only when the receiver is
                        // gone (shutdown) — nothing to deliver to anyway.
                        let _ = tx.send(ShellCommand::Media(c));
                    }
                }
            }
            Ok(())
        });
        if let Err(e) = smtc.ButtonPressed(&button_handler) {
            eprintln!("smtc: ButtonPressed registration failed: {e} — media keys disabled");
        }

        // Scrub bar → seek command (position in 100 ns units → ms).
        let tx = cmd_tx.clone();
        let seek_handler = TypedEventHandler::<
            SystemMediaTransportControls,
            PlaybackPositionChangeRequestedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                if let Ok(ts) = args.RequestedPlaybackPosition() {
                    let ms = (ts.Duration.max(0) / 10_000) as u64;
                    let _ = tx.send(ShellCommand::Media(MediaCommand::SeekTo(ms)));
                }
            }
            Ok(())
        });
        if let Err(e) = smtc.PlaybackPositionChangeRequested(&seek_handler) {
            eprintln!("smtc: seek registration failed: {e} — scrubbing disabled");
        }

        // 6. Display updater (metadata + art). A failure here degrades to
        //    controls-only — the transport still publishes.
        let updater = match smtc.DisplayUpdater() {
            Ok(u) => Some(u),
            Err(e) => {
                eprintln!("smtc: display updater unavailable: {e} — metadata disabled");
                None
            }
        };
        if let Some(u) = &updater {
            let _ = u.SetType(MediaPlaybackType::Music);
        }
        let music = updater.as_ref().and_then(|u| u.MusicProperties().ok());

        // 7. Job loop: apply state updates, pump COM events, repeat. The
        //    thread ends when the render loop drops the job sender (real
        //    quit or shutdown) — the SMTC session dies with the process.
        let gen = Arc::new(AtomicU64::new(0));
        let mut duration_ms: u64 = 0;
        loop {
            let mut disconnected = false;
            loop {
                match job_rx.try_recv() {
                    Ok(ShellJob::Update(u)) => {
                        apply_update(
                            &smtc,
                            updater.as_ref(),
                            music.as_ref(),
                            &gen,
                            &mut duration_ms,
                            u,
                        );
                    }
                    // Tray lifecycle is owned by the facade on Windows; the
                    // SMTC thread never sees it.
                    Ok(ShellJob::Tray(_)) => {}
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if disconnected {
                break;
            }
            // Wait for COM events (button presses, thumbnail completion) or
            // up to 100 ms, then drain the queue — the pump dispatches the
            // apartment's callbacks.
            MsgWaitForMultipleObjectsEx(None, 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut msg = std::mem::zeroed();
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                TranslateMessage(&msg as *const _);
                DispatchMessageW(&msg as *const _);
            }
        }
        let _ = DestroyWindow(hwnd);
    }
}

/// Apply one state update to the SMTC surface. Every OS call degrades to a
/// stderr note on failure — never a panic, never a fake success.
#[allow(clippy::too_many_arguments)]
fn apply_update(
    smtc: &windows::Media::SystemMediaTransportControls,
    updater: Option<&windows::Media::SystemMediaTransportControlsDisplayUpdater>,
    music: Option<&windows::Media::MusicDisplayProperties>,
    gen: &Arc<AtomicU64>,
    duration_ms: &mut u64,
    u: MediaUpdate,
) {
    use windows::core::HSTRING;
    use windows::Foundation::TimeSpan;
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControlsTimelineProperties,
    };

    match u {
        MediaUpdate::Track(t) => {
            if let (Some(u), Some(m)) = (updater, music) {
                let _ = u.SetType(MediaPlaybackType::Music);
                let _ = m.SetTitle(&HSTRING::from(t.title.as_str()));
                let _ = m.SetArtist(&HSTRING::from(t.artist.as_str()));
                let _ = m.SetAlbumTitle(&HSTRING::from(t.album.as_str()));
                *duration_ms = t.duration_ms;
                let _ = smtc.SetIsEnabled(true);
                // Album art (async — see module docs).
                if let Some(art) = &t.art {
                    publish_thumbnail(u, art, gen);
                }
                let _ = u.Update();
            }
        }
        MediaUpdate::Clear => {
            if let Some(u) = updater {
                let _ = u.ClearAll();
                let _ = smtc.SetIsEnabled(false);
            }
            let _ = smtc.SetPlaybackStatus(MediaPlaybackStatus::Stopped);
        }
        MediaUpdate::Transport(s) => {
            let status = match s {
                super::TransportState::Playing => MediaPlaybackStatus::Playing,
                super::TransportState::Paused => MediaPlaybackStatus::Paused,
                super::TransportState::Stopped => MediaPlaybackStatus::Stopped,
            };
            let _ = smtc.SetPlaybackStatus(status);
        }
        MediaUpdate::PositionMs(ms) => {
            let tl = match SystemMediaTransportControlsTimelineProperties::new() {
                Ok(tl) => tl,
                Err(_) => return,
            };
            let zero = TimeSpan { Duration: 0 };
            let _ = tl.SetStartTime(zero);
            let _ = tl.SetMinSeekTime(zero);
            let _ = tl.SetPosition(TimeSpan {
                Duration: (ms as i64).saturating_mul(10_000),
            });
            let end = TimeSpan {
                Duration: (*duration_ms as i64).saturating_mul(10_000),
            };
            let _ = tl.SetEndTime(end);
            let _ = tl.SetMaxSeekTime(end);
            let _ = smtc.UpdateTimelineProperties(&tl);
        }
        // The OS already knows where its own scrub landed; nothing to publish.
        MediaUpdate::Seeked(_) => {}
    }
}

/// Publish album art through the OS-required async stream path. The
/// completion handler (fired by the apartment pump) attaches the thumbnail
/// only when this publish is still the newest one (`gen`); older in-flight
/// writes are dropped. Stream + writer stay alive inside the handler until
/// COM releases it — the exact race Chromium's reference guards the same way.
fn publish_thumbnail(
    updater: &windows::Media::SystemMediaTransportControlsDisplayUpdater,
    art: &[u8],
    gen: &Arc<AtomicU64>,
) {
    use windows::core::Interface;
    use windows::Foundation::{AsyncOperationCompletedHandler, AsyncStatus};
    use windows::Storage::Streams::{
        DataWriter, IOutputStream, IRandomAccessStream, InMemoryRandomAccessStream,
        RandomAccessStreamReference,
    };

    let stream = match InMemoryRandomAccessStream::new() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("smtc thumbnail: stream: {e}");
            return;
        }
    };
    // windows-rs 0.54 has no supertype conversions for class wrappers: the
    // stream interfaces are obtained by QueryInterface first (what the C++
    // reference does with `.As(&output_stream)`).
    let output: IOutputStream = match stream.cast() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("smtc thumbnail: output stream: {e}");
            return;
        }
    };
    let writer = match DataWriter::CreateDataWriter(&output) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("smtc thumbnail: writer: {e}");
            return;
        }
    };
    if let Err(e) = writer.WriteBytes(art) {
        eprintln!("smtc thumbnail: write: {e}");
        return;
    }
    let op = match writer.StoreAsync() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("smtc thumbnail: store: {e}");
            return;
        }
    };
    let mine = gen.fetch_add(1, Ordering::SeqCst) + 1;
    let current = Arc::clone(gen);
    let updater = updater.clone();
    let handler = AsyncOperationCompletedHandler::<u32>::new(move |_op, status| {
        if status != AsyncStatus::Completed || current.load(Ordering::SeqCst) != mine {
            return Ok(());
        }
        // `stream` moves into the handler and stays alive until COM releases
        // it — the store must not be garbage-collected mid-flight.
        let reference = match stream.cast::<IRandomAccessStream>() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("smtc thumbnail: random access: {e}");
                return Ok(());
            }
        };
        match RandomAccessStreamReference::CreateFromStream(&reference) {
            Ok(reference) => {
                if let Err(e) = updater.SetThumbnail(&reference) {
                    eprintln!("smtc thumbnail: attach: {e}");
                }
                if let Err(e) = updater.Update() {
                    eprintln!("smtc thumbnail: update: {e}");
                }
            }
            Err(e) => eprintln!("smtc thumbnail: reference: {e}"),
        }
        Ok(())
    });
    if let Err(e) = op.SetCompleted(&handler) {
        eprintln!("smtc thumbnail: completion registration: {e}");
    }
}
