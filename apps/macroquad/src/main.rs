//! SensMe scene — Macroquad proof of concept (Phase 6: channel
//! selection + resizable window).
//!
//! Two screens, mirroring the reference app (App.tsx):
//! - **Now-playing**: arrow keys navigate (two-step pending: `→`/`←`
//!   stage a candidate, Enter/Space confirms, Esc cancels), left click
//!   on a card stages/confirms, `S` writes `snapshot.json`. Esc (the
//!   `[Esc] Change Channels` chip) opens the channel grid.
//! - **Channel selection**: ←/→ move one column, ↑/↓ move within the
//!   column (clamped, no wraparound), Enter selects the channel
//!   (crossfades the backdrop, returns to now-playing), Esc returns to
//!   now-playing; wheel rotates the globe; clicking a tile moves the
//!   selection, clicking the selected tile enters it; the caption
//!   chips `[Esc] Back  [Enter] Select` are real buttons (hover +
//!   pressed states).
//!
//! Phase 6 letterbox architecture: the logical screen is always
//! 480×272; the window is resizable and the scene is blitted
//! scaled/centered (letterbox/pillarbox). Mouse coordinates are mapped
//! through `viewport::fit` before hit-testing.
//!
//! Deterministic shot mode for the comparison gate:
//!   cargo run -- --shot <state> --png <path> [--json <path>]
//! np states: idle | nav25 | nav50 | nav100 | pending | final
//! channel states: ch_idle | ch_nav25 | ch_nav50 | ch_nav100 | ch_row |
//!   ch_enter | ch_exit | ch_press | ch_hover
//! crossfade gate: xfade25 | xfade50 | xfade75 (pinned mid-fade frames)
//! Water time is pinned (`SHOT_WATER_T`) so shots are reproducible.
//! `--size WxH` captures the full window including letterbox bars.

// Windows GUI subsystem (no-op on Linux/macOS): without this the exe links
// as a console app and Windows opens a CMD window alongside the macroquad
// window on every launch (double-click, Start menu, installer shortcut).
// The shell is pure GUI — nothing reads stdin — so the console is never
// needed. Terminal diagnostics are restored by `console.rs` when the exe
// is started from a cmd/PowerShell prompt; launches with no parent console
// stay console-less and the `eprintln!` diagnostics below silently no-op
// (Rust's print macros ignore write errors; verified). Shot mode is
// unaffected either way (it writes files, not stdout).
#![windows_subsystem = "windows"]

mod appcore;
mod camera;
mod channels;
mod console;
mod glinfo;
mod jingle;
mod marquee;
mod npview;
mod options;
mod placeholder;
mod render;
mod scene;
mod shaders;
mod slotmodel;
mod snapshot;
mod splash;
mod tokens;
mod tween;
mod viewport;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use macroquad::miniquad::conf::{AppleGfxApi, LinuxBackend, Platform as PlatformConf};
use macroquad::prelude::*;

use appcore::{AppCore, ArtworkMap, EngineStatus, QueueEntry, N_CHANNELS};
use channels::{tod_for_hour, ChannelState, Entry, Phase};
use npview::NpView;
use options::{Action, OptionsState, Page, SettingKey, Settings as MenuSettings};
use render::Renderer;
use scene::Scene;
use tokens::{motion, CANVAS_H, CANVAS_W};

// OS desktop-shell integration (media session + tray + close-to-tray window
// state). The platform window helpers are target-gated inside appcore.
use appcore::{DesktopIntegration, MediaCommand, MediaUpdate, ShellCommand, TransportState};

/// Whether this session can actually hide-to-tray: the Windows tray and the
/// X11 path can; a Wayland session cannot (no protocol exists for an external
/// client to unmap another client's surface, and the shell's Wayland backend
/// destroys the surface on close), nor can any other platform yet. The
/// toggle persists regardless; the effect is platform-honest.
fn close_to_tray_supported() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        // `SENSME_POC_WAYLAND=1` selects miniquad's Wayland backend (see
        // window_conf); the default is X11 (WSLg's XWayland included).
        std::env::var_os("SENSME_POC_WAYLAND").is_none()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

/// Close-to-tray window state (render thread only): whether the window is
/// hidden, plus the platform handle cache (the macroquad window / its X11
/// window, found by title on first use).
struct WindowState {
    hidden: bool,
    #[cfg(target_os = "linux")]
    x11: Option<appcore::x11win::X11Window>,
    #[cfg(windows)]
    hwnd: Option<windows::Win32::Foundation::HWND>,
}

impl WindowState {
    fn new() -> Self {
        WindowState {
            hidden: false,
            #[cfg(target_os = "linux")]
            x11: None,
            #[cfg(windows)]
            hwnd: None,
        }
    }

    /// Hide the window (close-to-tray): playback and the render loop keep
    /// running; the tray offers the way back.
    fn hide(&mut self) {
        #[cfg(target_os = "linux")]
        {
            if self.x11.is_none() {
                self.x11 = appcore::x11win::X11Window::find(appcore::WINDOW_TITLE);
            }
            if let Some(w) = &self.x11 {
                w.hide();
            }
        }
        #[cfg(windows)]
        {
            if self.hwnd.is_none() {
                self.hwnd = appcore::win_hwnd::main_hwnd();
            }
            if let Some(h) = self.hwnd {
                appcore::win_hwnd::hide(h);
            }
        }
    }

    /// Show the window again (tray restore / option turned off while hidden).
    fn show(&mut self) {
        #[cfg(target_os = "linux")]
        {
            if self.x11.is_none() {
                self.x11 = appcore::x11win::X11Window::find(appcore::WINDOW_TITLE);
            }
            if let Some(w) = &self.x11 {
                w.show();
            }
        }
        #[cfg(windows)]
        {
            if self.hwnd.is_none() {
                self.hwnd = appcore::win_hwnd::main_hwnd();
            }
            if let Some(h) = self.hwnd {
                appcore::win_hwnd::show(h);
            }
        }
    }
}

const QUEUE_LEN: usize = 6;
const ASPECT: f32 = CANVAS_W / CANVAS_H;
/// Pinned water time for deterministic shots (seconds).
const SHOT_WATER_T: f32 = 12.0;
/// Pinned clock hour for deterministic shots: 12 → Daytime, matching
/// the `bg_day.png` backdrop baked at startup.
const POC_HOUR: usize = 12;

/// Detection half of the AppImage asset-root switch (pure — unit-tested;
/// the side-effecting [`enter_appimage_asset_root`] runs it at startup).
///
/// The shell resolves `assets/` relative to the process CWD — the layout
/// the Windows installer's shortcut relies on (`installer/moodwave.iss`
/// sets WorkingDir to the install folder). An AppImage mounts read-only
/// at `$APPDIR` and is launched from wherever the user happens to be, so
/// the bundled asset root (`<root>/usr/share/moodwave`, see
/// `installer/appimage/build_appimage.sh`) must become the CWD instead.
///
/// Candidates, in priority order:
/// 1. `APPDIR` — the AppImage runtime's export for the payload (mounted
///    AppImage launches, including `AppRun`).
/// 2. `current_exe()` — `<root>/usr/bin/<exe>` with assets at
///    `<root>/usr/share/moodwave`: covers `--appimage-extract-and-run`
///    (where `APPDIR` may be unset) and same-layout plain installs.
///
/// A candidate only counts when its `assets/bg_day.png` marker exists, so
/// a stale `APPDIR` left over from another AppImage can never hijack the
/// CWD. Every other layout — a `cargo run` from `apps/macroquad`, a bare
/// `target/release` binary — resolves to `None` and is a no-op.
fn appimage_asset_root(appdir: Option<&std::ffi::OsStr>, exe: Option<&Path>) -> Option<PathBuf> {
    let marker = Path::new("assets").join("bg_day.png");
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(appdir) = appdir {
        candidates.push(Path::new(appdir).join("usr/share/moodwave"));
    }
    if let Some(exe) = exe {
        // <root>/usr/bin/<exe> → <root>
        if let Some(root) = exe
            .parent()
            .and_then(|bin| bin.parent())
            .and_then(|usr| usr.parent())
        {
            candidates.push(root.join("usr/share/moodwave"));
        }
    }
    candidates
        .into_iter()
        .find(|root| root.join(&marker).is_file())
}

/// Side-effecting half of [`appimage_asset_root`]: enters the detected
/// root before the first relative path is touched. Called at the very top
/// of `main`, while the process is still single-threaded (the engine
/// worker spawns later, in `AppCore::new`). A `cd` failure is reported on
/// stderr and otherwise ignored — the asset loads carry their own honest
/// `expect`s (`render.rs`), which then surface the real problem.
fn enter_appimage_asset_root() {
    let Some(root) = appimage_asset_root(
        std::env::var_os("APPDIR").as_deref(),
        std::env::current_exe().ok().as_deref(),
    ) else {
        return;
    };
    if let Err(e) = std::env::set_current_dir(&root) {
        eprintln!(
            "appimage: could not enter asset root {}: {e}",
            root.display()
        );
    }
}

/// Resolve user-supplied path args (`--music`, and `--shot`'s `--png`/
/// `--json`) against the launch CWD *before* [`enter_appimage_asset_root`]
/// moves the CWD: after the switch, a relative path would resolve inside
/// the (read-only) AppImage mount instead of next to where the user ran
/// the app. Absolute paths pass through unchanged; a dev run never moves
/// the CWD, so its behavior is identical either way.
fn absolutize_path_args(mut args: Vec<String>) -> Vec<String> {
    const FLAGS: [&str; 3] = ["--music", "--png", "--json"];
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut i = 0;
    while i < args.len() {
        if FLAGS.contains(&args[i].as_str()) {
            if let Some(next) = args.get_mut(i + 1) {
                let p = Path::new(next);
                if !p.is_absolute() {
                    *next = cwd.join(p).to_string_lossy().into_owned();
                }
            }
        }
        i += 1;
    }
    args
}

fn window_conf() -> Conf {
    // Fullscreen by default: the shell is mostly used full-screen, and the
    // small 480×272 window read as "low resolution". Deterministic modes
    // (--shot/--bench/--glinfo) keep the small window so captures stay
    // reproducible. F11 toggles fullscreen at runtime.
    let args: Vec<String> = std::env::args().collect();
    let deterministic = args
        .iter()
        .any(|a| a == "--shot" || a == "--bench" || a == "--glinfo");
    // Single instance, checked HERE — before any window exists: the
    // macroquad wrapper calls conf before opening the display, so a
    // duplicate foregrounds the running window (shown if it was hidden to
    // tray) and exits with no window of its own (no black flash). The
    // check used to live in the body, which the wrapper reaches only after
    // the window was already shown. Deterministic capture modes are
    // exempt: parallel --shot runs must not collide over the lock.
    if !deterministic
        && appcore::single_instance::acquire() == appcore::single_instance::InstanceCheck::Existing
    {
        eprintln!("moodwave: another instance is running — foregrounded it");
        std::process::exit(0);
    }
    Conf {
        window_title: appcore::WINDOW_TITLE.to_string(),
        window_width: CANVAS_W as i32,
        window_height: CANVAS_H as i32,
        // Phase 6: resizable window; the 480×272 logical scene is
        // letterboxed to fit (viewport::fit + scene RT + blit).
        window_resizable: true,
        high_dpi: false,
        fullscreen: !deterministic,
        // Phase 3 finding: miniquad defaults to `AppleGfxApi::OpenGl` on
        // Apple targets ("for legacy reasons"), so the Metal path — the
        // mandatory future macOS target — must be requested explicitly.
        // On non-Apple platforms this field is ignored (Linux uses GLX
        // with EGL fallback, per miniquad's default).
        platform: PlatformConf {
            apple_gfx_api: AppleGfxApi::Metal,
            // Phase 4: WSLg's XWayland runs without glamor/DRI3, so X11
            // clients get llvmpipe; the hardware GL path (Mesa d3d12 →
            // /dev/dxg → RTX 5070) is only served to Wayland clients.
            // `SENSME_POC_WAYLAND=1` selects miniquad's Wayland backend
            // for hardware-rendering validation; the default stays X11
            // (the Phase 2/3 behavior).
            linux_backend: if std::env::var_os("SENSME_POC_WAYLAND").is_some() {
                LinuxBackend::WaylandOnly
            } else {
                LinuxBackend::default()
            },
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Which screen is showing (App.tsx `screen` state: `boot` while the
/// engine loads the library, `empty` for a library without tracks, then
/// `carousel` / `nowplaying`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    /// Startup splash (UI_SPEC §10): Moodwave opening (hue-cycling wave
    /// backdrop + brand mark + jingle) covering the engine load.
    Splash,
    /// Web `boot`: backdrop + water + clock + the now-playing caption
    /// set while the engine loads (App.tsx initial state).
    Boot,
    NowPlaying,
    Channels,
    /// Web `empty`: empty-library card + the single Import chip
    /// (App.tsx `screen === "empty"`).
    Empty,
}

/// Which engine operation is running (App.tsx `UpdateState.kind`; the
/// web's third kind `metadata` has no PoC engine counterpart — Options
/// has no metadata lookup in the PoC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdateKind {
    Scan,
    Rebuild,
}

/// Engine update state (App.tsx `UpdateState`): drives the first-run
/// progress card (empty screen + scan) or the corner indicator
/// (`.update-icon` + `.status`). `skipped`/`degraded` are omitted — the
/// PoC engine worker does not report them (the web shows those lines
/// only when nonzero).
#[derive(Debug, Clone, Copy)]
struct UpdateState {
    active: bool,
    done: usize,
    total: usize,
    errors: usize,
    kind: UpdateKind,
    /// Card fade-in start (`menuOpenMs` ease-out; the web animates the
    /// card on mount). Negative ⇒ saturated (shots).
    t0: f64,
}

impl UpdateState {
    const fn idle() -> Self {
        UpdateState {
            active: false,
            done: 0,
            total: 0,
            errors: 0,
            kind: UpdateKind::Scan,
            t0: f64::NEG_INFINITY,
        }
    }

    /// The web `.status` wording (App.tsx `update.kind` branches); the
    /// skipped/degraded parentheticals stay omitted (engine gap).
    fn status_text(&self) -> String {
        let base = match self.kind {
            UpdateKind::Scan => "Updating channels…",
            UpdateKind::Rebuild => "Rebuilding channels…",
        };
        let mut s = format!("{base} {}/{}", self.done, self.total);
        if self.errors > 0 {
            s.push_str(&format!(" ({} failed)", self.errors));
        }
        s
    }
}

/// Boot-library load phase (web boot effect): the boot screen resolves
/// once the initial scan lifecycle finished (or there was no scan to
/// run), so the first `Ready` before a scan starts never lands early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BootPhase {
    /// Worker up, no scan observed yet.
    Loading,
    /// Scan/analyze observed.
    Scanning,
    /// Initial lifecycle finished (Ready after Scanning, or Ready with
    /// no scan configured).
    Done,
}

/// Backdrop crossfade state (`motion.channelSwitch` 320 ms, UI_SPEC §1:
/// the backdrop changes only when a channel is entered).
#[derive(Debug, Clone, Copy)]
struct BackdropFade {
    from: Entry,
    to: Entry,
    t0: f64,
}

/// App state: the two screens, the options menu, settings and the
/// shared simulation clock.
struct App {
    scene: Scene,
    ch: ChannelState,
    screen: Screen,
    sim_t: f64,
    /// Caption-chip group under the pointer / pressed (0 = Back,
    /// 1 = Select).
    hover_chip: Option<usize>,
    pressed_chip: Option<usize>,
    backdrop: Entry,
    fade: Option<BackdropFade>,
    /// Options menu (△/O): state machine in `options.rs`.
    options: OptionsState,
    /// Menu-editable settings (production `Settings` mirror).
    settings: MenuSettings,
    /// Now-playing screen furniture state (Phase 8): text block,
    /// play/favourite toggles, caption state machine (`npview.rs`).
    npv: NpView,
    /// Phase 9: the active Now-Playing queue (real channel-filtered library in
    /// interactive mode; the deterministic fallback queue in shot mode) and the
    /// current track's real channel membership (None → fabricated shot dots).
    queue: Vec<QueueEntry>,
    /// The carousel entry the current queue was built from — drives the
    /// no-art placeholder's hue pair + glyph (web `entryHues`). Shuffle is
    /// the deterministic default (shot/bench mode has no engine context).
    queue_entry: Entry,
    membership: Option<[bool; N_CHANNELS]>,
    /// Engine update state (App.tsx `UpdateState`): first-run progress
    /// card on the empty screen, corner indicator elsewhere (None-ness
    /// replaced by `active`; shot mode never boots the engine).
    update: UpdateState,
    /// `core.errors_seen` at update start (the delta is the live
    /// failure count while the update runs).
    update_err_base: usize,
    /// Boot-library load phase (web boot effect gate).
    boot_phase: BootPhase,
    /// Interactive mode: the wall clock drives the clock furniture and
    /// the grid's time-of-day slot; false in shot/bench/glinfo modes so
    /// captures stay deterministic.
    live: bool,
    /// The hour the grid was composed with (live mode re-composes when
    /// the wall clock crosses an hour, like the web shell's 5 s tick).
    hour: usize,
    /// Pending native folder picker (import action): the dialog thread's
    /// result channel, polled once per frame; `None` = no dialog open.
    pick: Option<Receiver<Option<std::path::PathBuf>>>,
    /// Track id awaiting engine eviction (its file was missing at a play
    /// attempt): once the worker's refreshed snapshot no longer holds the
    /// row, the queue continues with the next track ("play next").
    evict_pending: Option<u64>,
    /// The empty card's centered Import button was pressed (released
    /// inside it → the import action, same as the caption chip).
    pressed_empty_btn: bool,
    /// Startup splash (UI_SPEC §10): sim time at which the fade-out
    /// began (`None` while holding), the user-skip flag, and the
    /// play-the-jingle-once guard.
    splash_fadeout: Option<f64>,
    splash_skip: bool,
    jingle_started: bool,
}

/// Map a backdrop entry to its `tokens::CHANNEL_HUES` dot index
/// (None for entries outside the 12+1 hue table: Favourites, Shuffle,
/// Newly).
pub(crate) fn hue_index(e: Entry) -> Option<usize> {
    let name = match e {
        Entry::Energetic => "energetic",
        Entry::Relax => "relax",
        Entry::Upbeat => "upbeat",
        Entry::Mellow => "mellow",
        Entry::Lounge => "lounge",
        Entry::Emotional => "emotional",
        Entry::Dance => "dance",
        Entry::Extreme => "extreme",
        Entry::Morning => "morning",
        Entry::Daytime => "daytime",
        Entry::Evening => "evening",
        Entry::Night => "night",
        Entry::Midnight => "midnight",
        _ => return None,
    };
    tokens::CHANNEL_HUES.iter().position(|(n, _)| *n == name)
}

/// The clock furniture string (App.tsx R-2: `HH:MM` local time).
/// Interactive mode reads the wall clock (the web shell ticks every 5 s;
/// a per-frame read is equivalent and exact at minute rollover). Shot /
/// bench / glinfo modes keep the pinned hour (`POC_HOUR` → "12:00") so
/// captures stay reproducible.
fn clock_text(live: bool) -> String {
    if live {
        let (h, m) = local_hour_min();
        return format!("{h:02}:{m:02}");
    }
    format!("{POC_HOUR:02}:00")
}

/// Current local hour (0–23) and minute (0–59), std-only: `localtime_r`
/// via libc on Unix; `GetLocalTime` via kernel32 on Windows (same
/// extern-entries pattern as `glinfo.rs`). No new dependency (AGENTS.md
/// §2: unnecessary dependencies are banned).
fn local_hour_min() -> (usize, usize) {
    #[cfg(unix)]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe {
            libc::localtime_r(&secs, &mut tm);
        }
        (tm.tm_hour.max(0) as usize, tm.tm_min.max(0) as usize)
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct SystemTimeW {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        extern "system" {
            fn GetLocalTime(lp_system_time: *mut SystemTimeW);
        }
        let mut st = SystemTimeW::default();
        unsafe { GetLocalTime(&mut st) };
        (st.hour as usize, st.minute as usize)
    }
    #[cfg(not(any(unix, windows)))]
    {
        (POC_HOUR, 0)
    }
}

impl App {
    /// `live` = interactive mode (real wall clock + boot-on-now-playing
    /// parity with the web shell); false keeps every capture deterministic.
    fn new(live: bool) -> Self {
        // The grid composes its time-of-day slot from the clock hour:
        // real hour in interactive mode, pinned `POC_HOUR` in shots.
        let hour = if live { local_hour_min().0 } else { POC_HOUR };
        let mut app = App {
            scene: Scene::new(QUEUE_LEN, ASPECT),
            ch: ChannelState::new(false, hour),
            // Interactive mode opens on the startup splash (UI_SPEC
            // §10), which covers the engine load and lands on the
            // now-playing / empty screen once ready; shot/bench keep
            // the grid (deterministic captures).
            screen: if live {
                Screen::Splash
            } else {
                Screen::Channels
            },
            sim_t: 0.0,
            hover_chip: None,
            pressed_chip: None,
            backdrop: tod_for_hour(hour),
            live,
            hour,
            fade: None,
            options: OptionsState::default(),
            settings: MenuSettings::default(),
            npv: NpView::new(0.0),
            queue: appcore::fallback_queue(),
            queue_entry: Entry::Shuffle,
            membership: None,
            update: UpdateState::idle(),
            update_err_base: 0,
            boot_phase: BootPhase::Loading,
            pick: None,
            evict_pending: None,
            pressed_empty_btn: false,
            splash_fadeout: None,
            splash_skip: false,
            jingle_started: false,
        };
        if live {
            // The transport starts stopped (web player state); the boot
            // landing flips it when playback actually starts.
            app.npv.playing = false;
        }
        app
    }

    /// Enter a channel (App.tsx `enterChannel`): grid exits, backdrop
    /// crossfades to the channel's photo, now-playing un-dims. Phase 9: the
    /// Now-Playing queue is rebuilt from the real classified library.
    fn enter_channel(&mut self, core: &mut AppCore) {
        if self.ch.phase == Phase::Exiting {
            return;
        }
        if let Some(e) = self.ch.select(self.sim_t) {
            core.set_channel(e);
            self.queue = core.now_playing.clone();
            self.queue_entry = core.current_channel.unwrap_or(Entry::Shuffle);
            if self.queue.is_empty() {
                // Honest empty-channel path (Phase 9): the real library has
                // no tracks for this entry — never fabricate a queue. The
                // grid re-opens; the counts gate normally prevents this.
                self.ch.abort();
                core.current_channel = None;
                return;
            }
            self.scene.reset(self.queue.len(), self.sim_t);
            self.sync_membership();
            // Item 1: prefetch the live card window's art so the first
            // draw never waits on the worker.
            prefetch_artwork(self, core);
            // PSP: entering a channel starts playback of its first track
            // ("music playback directly from channel selection"). The
            // transport state only flips on real start; a missing file
            // evicts the track and the refreshed snapshot continues with
            // the next one.
            self.try_start_playback(core);
            self.fade = Some(BackdropFade {
                from: self.backdrop,
                to: e,
                t0: self.sim_t,
            });
            self.backdrop = e;
        }
    }

    /// Web boot landing (App.tsx boot effect): the time-of-day channel
    /// when populated, else the first populated grid entry; enter it
    /// directly (no grid exit — the boot screen was never a grid), with
    /// the fadeUp entry animation and autoplay.
    fn boot_land(&mut self, core: &mut AppCore) {
        // Empty library (web parity: the App.tsx boot effect lands on the
        // empty screen when there are no records): never fabricate a queue
        // or a card — show the empty-library card and the single Import
        // chip. (Without this branch `scene.reset(0)` clamps the length to
        // 1 and manufactures a card with seed artwork.)
        if core.snapshot.tracks.is_empty() {
            self.queue = Vec::new();
            self.membership = None;
            core.current_channel = None;
            self.scene.clear_cards();
            self.screen = Screen::Empty;
            return;
        }
        let counts = core.counts();
        let populated = |e: Entry| counts.get(&e).copied().unwrap_or(0) > 0;
        let tod = tod_for_hour(self.hour);
        let mut entry = if populated(tod) {
            tod
        } else {
            self.ch
                .grid
                .iter()
                .map(|c| c.entry)
                .find(|e| populated(*e))
                .unwrap_or(tod)
        };
        core.set_channel(entry);
        // Guard: never land on an empty queue. If the chosen channel holds
        // no classified tracks (all-false membership), fall back to Shuffle
        // — every track, non-empty whenever the library has any.
        if core.now_playing.is_empty() && entry != Entry::Shuffle {
            entry = Entry::Shuffle;
            core.set_channel(entry);
        }
        self.queue = core.now_playing.clone();
        self.queue_entry = core.current_channel.unwrap_or(Entry::Shuffle);
        self.scene.reset(self.queue.len(), self.sim_t);
        self.sync_membership();
        // Item 1: prefetch the live card window's art so the first draw
        // never waits on the worker.
        prefetch_artwork(self, core);
        // PSP: the boot opens already playing (autoplay policy may
        // block it — START retries, same as the web). A missing first
        // file evicts and the refreshed snapshot continues with the next.
        self.try_start_playback(core);
        // Automation seam: the landing decision on stderr (run_win.bat
        // captures it) — channel, queue size and transport outcome.
        eprintln!(
            "boot_land: entry={entry:?} queue={} playing={}",
            self.queue.len(),
            self.npv.playing
        );
        // Backdrop: the boot photo is the time-of-day entry; landing on
        // a different populated entry crossfades (web Scene key change).
        if entry != self.backdrop {
            self.fade = Some(BackdropFade {
                from: self.backdrop,
                to: entry,
                t0: self.sim_t,
            });
            self.backdrop = entry;
        }
        self.npv.enter(self.sim_t);
        self.screen = Screen::NowPlaying;
    }

    /// `[Space] Import Music…` on the empty screen (App.tsx `doImport`):
    /// opens the native OS folder picker — the desktop twin of the web
    /// shell's `showDirectoryPicker` (`appcore/picker.rs`). The picked
    /// folder becomes the library binding (persisted); the engine then
    /// scans + analyzes it storing LOCATION REFERENCES (never copies), so
    /// playback loads the music on demand from its original place. With the
    /// dialog already up or an update running, the action is a no-op.
    fn start_import(&mut self, core: &mut AppCore) {
        if self.update.active || self.pick.is_some() {
            // Automation seam: why a start was swallowed.
            eprintln!(
                "import: ignored (update_active={} picker_open={})",
                self.update.active,
                self.pick.is_some()
            );
            return;
        }
        // Automation seam: the picker path opens.
        eprintln!("import: opening the folder picker");
        let initial = if core.settings.music_dir.is_empty() {
            None
        } else {
            Some(Path::new(&core.settings.music_dir))
        };
        self.pick = Some(appcore::spawn_pick_folder(initial));
    }

    /// The picker returned a folder: bind the library to it (persisted,
    /// survives restart like `--music`), then run the same scan + analyze
    /// lifecycle as the boot scan. Audio is referenced, never copied.
    fn import_picked_dir(&mut self, core: &mut AppCore, dir: &Path) {
        core.set_music_dir(dir);
        self.update = UpdateState {
            active: true,
            kind: UpdateKind::Scan,
            t0: self.sim_t,
            ..UpdateState::idle()
        };
        self.update_err_base = core.errors_seen;
        core.request_scan();
    }

    /// Start playback of the current queue entry, loading the music on
    /// demand from its stored location (the library holds references, never
    /// copies). A file that is gone evicts the track from the library; the
    /// refreshed snapshot then continues the queue with the next track.
    fn try_start_playback(&mut self, core: &mut AppCore) {
        let (id, path, gain) = match current_entry(self) {
            Some(t) if !t.path.is_empty() => {
                (t.id, t.path.clone(), normalizer_gain_for(t, &self.settings))
            }
            // Empty path: the shot-mode fallback queue (no real file).
            _ => return,
        };
        if file_missing(&path) {
            self.evict_missing(core, id, &path);
            return;
        }
        match core.playback.play(&path, gain) {
            Ok(()) => self.npv.playing = true,
            Err(e) => {
                eprintln!("playback: {e}");
                self.npv.playing = false;
            }
        }
    }

    /// Evict a track whose file is missing: stop the sink, ask the engine
    /// worker to delete the library rows, and remember the id — the worker
    /// republishes the snapshot and the main loop continues the queue with
    /// the next track. Never a dangling reference, never a silent skip.
    fn evict_missing(&mut self, core: &mut AppCore, id: u64, path: &str) {
        core.playback.stop();
        self.npv.playing = false;
        self.evict_pending = Some(id);
        eprintln!("library: file missing, track removed from library: {path}");
        core.request_remove_track(id);
    }

    /// Keep the dot-grid membership in sync with the displayed queue
    /// position: the staged candidate when there is one, else the confirmed
    /// track (web parity: NowPlaying receives `pos={pending ?? queuePos}`).
    fn sync_membership(&mut self) {
        let pos = self.scene.pending.unwrap_or(self.scene.pos);
        self.membership = self
            .queue
            .get(pos % self.queue.len().max(1))
            .map(|t| t.channels);
    }

    /// Advance the backdrop crossfade (CPU blend of baked crops).
    fn update_backdrop(&mut self, renderer: &mut Renderer) {
        if let Some(f) = self.fade {
            let p = ((self.sim_t - f.t0) / motion::CHANNEL_SWITCH_MS).clamp(0.0, 1.0);
            renderer.set_backdrop_mix(f.from, f.to, p as f32);
            if p >= 1.0 {
                self.fade = None;
            }
        }
    }

    /// Resolve a finished grid-exit transition (grid hidden, screen
    /// becomes now-playing).
    fn settle(&mut self) {
        if self.screen == Screen::Channels
            && self.ch.phase == Phase::Exiting
            && self.ch.transition_done(self.sim_t)
        {
            self.screen = Screen::NowPlaying;
            // Screen entry: furniture fadeUp + full caption (Phase 8).
            self.npv.enter(self.sim_t);
        }
    }

    /// Advance the confirmed position to the next track (auto-advance on
    /// natural end of playback). `false` at the end of the queue — the
    /// caller then stops the transport: end of queue stops, does not loop
    /// (web `nextIn`, App.tsx).
    fn advance_to_next(&mut self) -> bool {
        if self.scene.pos + 1 >= self.scene.len {
            return false;
        }
        // Stage + confirm in one step: the advance must not inherit an
        // already-staged candidate (that would skip a track).
        self.scene.pending = Some(self.scene.pos + 1);
        self.scene.confirm(self.sim_t);
        true
    }

    /// Immediate backward skip (media `previoustrack`; web parity: App.tsx
    /// `prev` → `playAt(prev)` — the two-step L/R staging is the on-screen
    /// UX only). `false` at the queue head: the caller leaves the transport
    /// alone (web parity — no loop, no stop).
    fn advance_to_prev(&mut self) -> bool {
        if self.scene.pos == 0 {
            return false;
        }
        // Stage + confirm in one step (same reason as `advance_to_next`).
        self.scene.pending = Some(self.scene.pos - 1);
        self.scene.confirm(self.sim_t);
        true
    }

    /// Engine status → web `UpdateState` (App.tsx) + the boot-phase gate.
    /// Scanning/Analyzing open the first-run card (empty screen) or the
    /// corner indicator (elsewhere); Error events fold into the failure
    /// counter via the engine's cumulative count. When an update finishes,
    /// tracks that landed from the empty screen continue to now-playing
    /// (web `doImport` completion; the web keeps `npEntry` null — an empty
    /// queue until a channel is entered — mirrored here: the furniture and
    /// card stack stay empty).
    fn sync_engine_status(&mut self, core: &mut AppCore) {
        match core.status {
            EngineStatus::Scanning | EngineStatus::Analyzing { .. } => {
                if self.boot_phase == BootPhase::Loading {
                    self.boot_phase = BootPhase::Scanning;
                }
                if !self.update.active {
                    self.update.active = true;
                    self.update.t0 = self.sim_t;
                    self.update.errors = 0;
                    self.update_err_base = core.errors_seen;
                }
                if let EngineStatus::Analyzing { done, total, .. } = core.status {
                    self.update.done = done;
                    self.update.total = total;
                }
            }
            EngineStatus::Error(_) => {}
            EngineStatus::Idle | EngineStatus::Ready => {
                if self.boot_phase == BootPhase::Scanning {
                    self.boot_phase = BootPhase::Done;
                }
                if self.update.active {
                    self.update.active = false;
                    self.update.errors = 0;
                    // Automation seam: the update-completion decision on
                    // stderr (run_win.bat captures it).
                    eprintln!(
                        "update done: screen={:?} tracks={} counts={}",
                        self.screen,
                        core.snapshot.tracks.len(),
                        core.counts().values().sum::<usize>()
                    );
                    if self.screen == Screen::Empty && core.counts().values().sum::<usize>() > 0 {
                        // PSP-first landing (product decision over the web
                        // shell, which keeps `npEntry` null here): the fresh
                        // library opens on the channel of the moment
                        // (time-of-day, else the first populated entry) and
                        // starts playing — the same landing as boot.
                        self.boot_land(core);
                    }
                }
            }
        }
        if self.update.active {
            self.update.errors = core.errors_seen.saturating_sub(self.update_err_base);
        }
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    // Windows only (no-op elsewhere): adopt the launching terminal's
    // console so the `eprintln!` diagnostics show when this GUI-subsystem
    // exe is started from a cmd/PowerShell prompt; double-click launches
    // stay console-less and redirected launches keep their inherited
    // handles. Must precede the first print — std caches stdio handles on
    // first use. See src/console.rs.
    console::attach_parent_console();

    // Resolve user-supplied paths against the launch CWD *before* the
    // AppImage switch below moves it (see absolutize_path_args).
    let args = absolutize_path_args(std::env::args().collect());

    // AppImage: switch into the bundled asset root (`$APPDIR/usr/share/
    // moodwave`) before any relative path is touched — the shell loads
    // `assets/` from the CWD (see installer/moodwave.iss on Windows). No-op
    // outside the AppImage layout; must precede `Renderer::new` below, the
    // first asset consumer.
    enter_appimage_asset_root();

    let mut renderer = Renderer::new(ASPECT).await;

    if let Some(idx) = args.iter().position(|a| a == "--shot") {
        run_shot(&args, idx, &mut renderer).await;
        return;
    }
    if args.iter().any(|a| a == "--glinfo") {
        // glGetString only returns meaningful data after the first
        // swap-buffer (miniquad native/gl.rs note), so render a couple
        // of frames first. No engine in this mode: an empty artwork map
        // (every card draws its placeholder).
        let no_art = ArtworkMap::new();
        let mut app = App::new(false);
        for _ in 0..2 {
            app.sim_t += 16.7;
            draw_frame(&mut app, &mut renderer, &no_art);
            next_frame().await;
        }
        glinfo::print_gl_strings();
        return;
    }
    if args.iter().any(|a| a == "--bench") {
        let no_art = ArtworkMap::new();
        let mut app = App::new(false);
        // `--bench np` benches the now-playing screen (Phase 8 furniture);
        // plain `--bench` benches the boot screen (channels grid).
        if let Some(i) = args.iter().position(|a| a == "--bench") {
            if args.get(i + 1).map(String::as_str) == Some("np") {
                app.screen = Screen::NowPlaying;
            }
        }
        let frames = 240u32;
        let start = get_time();
        let mut frame_times: Vec<f64> = Vec::with_capacity(frames as usize);
        let mut prev = start;
        for i in 0..frames {
            app.sim_t = (i as f64) * 16.7;
            app.scene.update(app.sim_t);
            draw_frame(&mut app, &mut renderer, &no_art);
            next_frame().await;
            let now = get_time();
            frame_times.push(now - prev);
            prev = now;
        }
        let dt = get_time() - start;
        // Phase 5: report percentiles, not just the mean, so hardware
        // runs can be characterized (median/p95/p99). Frame 1 includes
        // warm-up (first swap); it is kept in the sample and the
        // methodology is documented in the report.
        frame_times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let pct = |q: f64| -> f64 {
            let idx = ((frames as f64 - 1.0) * q).round() as usize;
            frame_times[idx.min(frame_times.len() - 1)] * 1000.0
        };
        eprintln!(
            "bench: {frames} frames in {dt:.3}s = {:.2} ms/frame \
             (median {:.2} p95 {:.2} p99 {:.2})",
            dt * 1000.0 / frames as f64,
            pct(0.50),
            pct(0.95),
            pct(0.99),
        );
        return;
    }

    // Phase 9: interactive mode boots the application integration layer —
    // the engine worker (library scan/analyze/classify), persisted settings,
    // and the isolated playback component. Shot/bench/glinfo modes never
    // reach this point: their output stays deterministic and engine-free.
    //
    // (The single-instance check lives in `window_conf` — it runs before
    // any window exists; see there.)
    let cli_music = args
        .iter()
        .position(|a| a == "--music")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let mut core = AppCore::new(appcore::default_data_dir(), cli_music);

    let mut app = App::new(true);
    // Persisted settings drive the initial UI state (survives restart).
    app.settings.show_clock = core.settings.show_clock;
    app.settings.show_captions = core.settings.show_captions;
    app.settings.dynamic_normalizer = core.settings.dynamic_normalizer;
    app.settings.all_day_channels = core.settings.all_day_channels;
    app.settings.close_to_tray = core.settings.close_to_tray;
    if core.settings.all_day_channels {
        app.ch = ChannelState::new(true, app.hour);
    }
    // OS desktop surfaces (web parity: the Media Session API of
    // apps/web/src/engine/mediaSession.ts): the media session always runs
    // in interactive mode; the tray icon exists only while close-to-tray is
    // ON and the session supports hiding windows.
    let tray_supported = app.settings.close_to_tray && close_to_tray_supported();
    let mut desktop = DesktopIntegration::spawn(core.data_dir(), tray_supported);
    if tray_supported {
        // Arm the close interception once (macroquad's prevent_quit is
        // one-way): window closes hide to tray instead of quitting.
        prevent_quit();
    }
    let mut win = WindowState::new();
    let mut media_sync = MediaSync::default();
    // Web-parity boot: the backdrop starts on the time-of-day photo (the
    // web shell's boot screen), not the pinned Daytime bake.
    if app.backdrop != Entry::Daytime {
        renderer.set_backdrop_entry(app.backdrop).await;
    }
    let mut last_size = (0u32, 0u32);
    let mut boot_shot_done = false;
    // F11 toggle state: the window launches fullscreen (window_conf), so
    // the toggle starts "on" (macroquad 0.4 has no is_fullscreen query).
    let mut fullscreen_on = true;
    let mut fullscreen_requested = false;
    let mut last_fit: Option<viewport::Fit> = None;
    let mut last_resize_t = f64::NEG_INFINITY;
    let mut last_np_pos = 0usize;
    // Artwork-prefetch change guard (item 1): mirrors the last_fit-style
    // guards — the live card window is re-prefetched only when the scene
    // position or the staged candidate moves.
    let mut last_win_key = (usize::MAX, None);
    loop {
        // Window close: macroquad drops this future; `AppCore::drop` is the
        // shutdown hook (worker joined, playback stopped, DB finalized).
        let frame_ms = get_frame_time() as f64 * 1000.0;
        // Keep splash visuals and its independently playing jingle on the
        // same elapsed-time clock. If fullscreen or shader setup stalls a
        // frame, the next frame catches up instead of appearing frozen.
        app.sim_t += frame_ms;
        // Native folder picker (import action): poll the dialog thread
        // without blocking; exactly one result arrives, then the channel
        // disconnects. The dialog never blocks the render loop.
        let pick_result = app.pick.as_ref().map(|rx| rx.try_recv()).transpose();
        match pick_result {
            Ok(Some(Some(dir))) => {
                app.pick = None;
                app.import_picked_dir(&mut core, &dir);
            }
            Ok(Some(None)) => {
                // Closed without a selection (cancelled — or, on Linux, no
                // working portal/zenity backend; rfd logs that to stderr
                // itself). Stay where we are; never a fabricated import.
                app.pick = None;
            }
            Ok(None) => {} // no dialog open
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                app.pick = None;
                eprintln!("import: folder picker stopped without a result");
            }
        }
        // Engine events: drain non-blocking; a new snapshot refreshes the
        // grid counts and the active channel's queue (Phase 9).
        if core.poll() {
            app.ch.set_counts(core.counts());
            // A pending missing-file eviction completed: the worker deleted
            // the rows and published the refreshed snapshot. Rebuild the
            // queue through the engine's builder (the generic refresh below
            // would keep the pre-eviction queue) — the library stores
            // references, so a vanished track is removed, never left
            // dangling.
            let eviction_done = app
                .evict_pending
                .is_some_and(|id| !core.snapshot.tracks.iter().any(|t| t.id == id));
            if eviction_done {
                app.evict_pending = None;
                if let Some(entry) = core.current_channel {
                    core.set_channel(entry);
                }
            }
            if core.current_channel.is_some() {
                app.queue = core.now_playing.clone();
                app.queue_entry = core.current_channel.unwrap_or(Entry::Shuffle);
                if app.queue.is_empty() {
                    // The open channel's queue emptied (external deletes;
                    // the menu wipe lands on Empty directly): honest
                    // behavior is the grid when other tracks remain, the
                    // empty-library screen when the library is gone —
                    // never a fabricated queue.
                    core.playback.stop();
                    app.npv.playing = false;
                    core.current_channel = None;
                    app.membership = None;
                    app.ch.abort();
                    app.scene.clear_cards();
                    app.screen = if core.counts().values().sum::<usize>() == 0 {
                        Screen::Empty
                    } else {
                        Screen::Channels
                    };
                } else if eviction_done {
                    // Keep the position: after the row removal the same
                    // index holds the NEXT track ("play next"). Eviction
                    // only happens at a play attempt, so the transport
                    // intent is "playing" — start it.
                    app.scene.rebind(app.queue.len(), app.sim_t);
                    app.sync_membership();
                    app.npv.sync_pos(app.scene.pos, app.sim_t);
                    last_np_pos = app.scene.pos;
                    app.try_start_playback(&mut core);
                } else {
                    app.scene.reset(app.queue.len(), app.sim_t);
                    app.sync_membership();
                }
            }
            // Item 1: the queue just changed (snapshot refresh / eviction
            // rebuild) — re-prefetch the live card window's art.
            prefetch_artwork(&app, &mut core);
        }
        // Engine status → web UpdateState (App.tsx) + the boot-phase gate;
        // completion lands the fresh library from the empty screen on
        // now-playing.
        app.sync_engine_status(&mut core);
        // OS shell commands (media keys, tray menu, MPRIS Raise/Quit):
        // drain non-blocking, exactly like the folder-picker result.
        for cmd in desktop.poll_commands() {
            apply_shell_command(&mut app, &mut core, &mut desktop, &mut win, cmd);
        }
        // Window close request (X button / Alt+F4). With close-to-tray ON
        // the window hides and playback continues; otherwise this is the
        // real quit. `is_quit_requested` is a per-frame edge (macroquad
        // clears it every frame), so this fires exactly once per request.
        if is_quit_requested() {
            if app.settings.close_to_tray && close_to_tray_supported() {
                win.hide();
                win.hidden = true;
                // Automation seam: the hide decision (probes read stderr).
                eprintln!("tray: window hidden to tray (playback continues)");
            } else {
                quit_app(&mut desktop);
            }
        }
        // Media session sync (web parity: the Media Session publisher):
        // diff-based track/state updates + the throttled playhead ticker.
        for u in media_updates(&app, &core, &mut media_sync, app.sim_t) {
            desktop.publish(u);
        }
        // Playback ended naturally: advance to the next track and keep
        // playing (web parity: `ended` → playAt(next)); at the end of the
        // queue the transport stops — it does not loop. The track-change
        // block below starts the new current track while `playing` is on.
        if app.npv.playing && core.playback.finished() {
            core.playback.stop();
            if !app.advance_to_next() {
                app.npv.playing = false;
            }
        }
        // Advance the Now-Playing tweens every frame (the interactive
        // resolution/animation bug fix: without this, staging and
        // confirm transitions never animate).
        app.scene.update(app.sim_t);
        // Web parity (App.tsx clock tick, 5 s): the wall clock drives the
        // clock furniture every frame; when the hour rolls over, the open
        // grid re-composes its time-of-day slot (selection kept when the
        // entry survives).
        if app.live {
            let h = local_hour_min().0;
            if h != app.hour {
                app.hour = h;
                if app.screen == Screen::Channels && app.ch.phase == Phase::On {
                    let sel_entry = app.ch.selected_entry();
                    app.ch = ChannelState::new(app.settings.all_day_channels, h);
                    if let Some(i) = app.ch.grid.iter().position(|c| c.entry == sel_entry) {
                        app.ch.set_selection(i, app.sim_t);
                    }
                }
            }
        }
        // X11 applies fullscreen only at runtime (miniquad ignores
        // `Conf::fullscreen` there), so request it once after the first
        // frame in interactive mode; Wayland/macOS honor the conf flag
        // and treat this call as a no-op.
        if app.live && !fullscreen_requested {
            fullscreen_requested = true;
            set_fullscreen(true);
        }
        // Startup splash (UI_SPEC §10): covers the engine load; the
        // jingle plays once on the first splash frame; the splash
        // resolves to the landing screen (boot_land) once the engine is
        // ready AND the hold elapsed (or the user skipped after the
        // min-time guard), with a fade-out in between.
        if app.live && app.screen == Screen::Splash {
            if !app.jingle_started {
                app.jingle_started = true;
                if let Err(e) = core.playback.play_jingle() {
                    eprintln!("startup sound unavailable: {e}");
                }
            }
            if let Err(e) = core.playback.update_jingle() {
                eprintln!("startup sound unavailable: {e}");
            }
            let ready = matches!(core.status, EngineStatus::Ready | EngineStatus::Idle)
                && (!core.scan_requested || app.boot_phase == BootPhase::Done);
            if app.splash_fadeout.is_none()
                && splash::should_resolve(app.sim_t, ready, app.splash_skip)
            {
                app.splash_fadeout = Some(app.sim_t);
            }
            if let Some(t0) = app.splash_fadeout {
                if app.sim_t - t0 >= tokens::splash::FADE_OUT_MS {
                    app.boot_land(&mut core);
                }
            }
        }
        // Web parity (App.tsx boot effect): the boot screen resolves
        // once the initial library load finished — land on Now-Playing
        // of the time-of-day channel when populated (else the first
        // populated grid entry), or on the empty-library screen when
        // the library has no tracks. The phase gate keeps the worker's
        // first `Ready` (which precedes the boot scan) from resolving
        // early.
        if app.live
            && app.screen == Screen::Boot
            && matches!(core.status, EngineStatus::Ready | EngineStatus::Idle)
            && (!core.scan_requested || app.boot_phase == BootPhase::Done)
        {
            app.boot_land(&mut core);
        }
        // Window resize: the blit mapping and scene-RT resolution follow;
        // the logical scene never re-bakes (Phase 6 letterbox
        // architecture).
        let size = (screen_width() as u32, screen_height() as u32);
        if size != last_size && size.0 > 0 && size.1 > 0 {
            last_size = size;
            renderer.resize(size.0, size.1);
            last_resize_t = app.sim_t;
        }
        // Backdrop re-bake (photo textures follow the RT resolution):
        // debounced 300 ms after the last resize event so dragging the
        // window doesn't re-decode 16 JPEGs per frame.
        if renderer.has_pending_bake() && app.sim_t - last_resize_t > 300.0 {
            renderer.apply_pending_bake().await;
        }

        // Pointer → logical px (letterbox-aware).
        let fit = viewport::fit(renderer.width, renderer.height);
        if Some(fit) != last_fit {
            last_fit = Some(fit);
            // Automation seam: the Windows input probe reads the letterbox
            // rect from stderr to convert logical snapshot rects to client
            // pixels after resizing the window.
            eprintln!(
                "viewport fit x={} y={} w={} h={}",
                fit.x, fit.y, fit.w, fit.h
            );
        }
        let (mx, my) = mouse_position();
        let (lx, ly) = viewport::window_to_logical(fit, mx, my);
        let in_scene = viewport::in_viewport(fit, mx, my);

        // Caption-chip press state (styles.css `.cap-btn:active`).
        // Suppressed while the menu owns the screen (App.tsx:
        // `captionSegs = []` when menuOpen, and the menu swallows all
        // other actions).
        let menu_open = app.options.open;
        // Chip rects follow the screen: the grid shows Back/Select, the
        // now-playing screen its own caption set (Phase 8).
        let grid_rects = renderer.chip_rects();
        let np_chips = app.npv.chips(app.sim_t);
        let import_chips = npview::NpView::import_chips();
        let np_rects = renderer.np_chip_rects(&np_chips);
        let import_rects = renderer.np_chip_rects(&import_chips);
        let empty_btn_rect = renderer.empty_btn_rect();
        // Snapshot the screen (Copy): the closure must not borrow `app`,
        // because the release handler below calls `app.start_import(&mut …)`
        // before the closure's next use.
        let screen = app.screen;
        let chip_at = |lx: f32, ly: f32| -> Option<usize> {
            if !in_scene || menu_open {
                return None;
            }
            let rects: &[(f32, f32, f32, f32)] = match screen {
                Screen::Channels => &grid_rects,
                Screen::Empty => &import_rects,
                Screen::NowPlaying | Screen::Boot => &np_rects,
                Screen::Splash => &[],
            };
            rects
                .iter()
                .position(|&(x, y, w, h)| lx >= x && lx < x + w && ly >= y && ly < y + h)
        };
        app.hover_chip = chip_at(lx, ly);
        if is_mouse_button_pressed(MouseButton::Left) {
            app.pressed_chip = chip_at(lx, ly);
            app.pressed_empty_btn =
                app.screen == Screen::Empty && in_scene && in_rect(empty_btn_rect, lx, ly);
            // Automation seam: press-side chip hit (dead-click diagnosis).
            eprintln!(
                "mouse: pressed chip={:?} empty_btn={} screen={:?} in_scene={} at=({lx:.1},{ly:.1})",
                app.pressed_chip, app.pressed_empty_btn, app.screen, in_scene
            );
        }
        if is_mouse_button_released(MouseButton::Left) {
            // The empty card's centered Import button: the same action as
            // the caption chip and the Space key (web `.empty` button).
            if std::mem::take(&mut app.pressed_empty_btn)
                && app.screen == Screen::Empty
                && in_scene
                && in_rect(empty_btn_rect, lx, ly)
            {
                eprintln!("chip: empty-card import button clicked");
                app.start_import(&mut core);
            }
            let released = chip_at(lx, ly);
            if let Some(p) = app.pressed_chip.take() {
                if released == Some(p) {
                    match app.screen {
                        Screen::Channels => match p {
                            0 => press_chip_back(&mut app),
                            1 => press_chip_select(&mut app, &mut core),
                            _ => {}
                        },
                        Screen::Empty => {
                            if p == 0 {
                                // Automation seam: the empty screen's chip
                                // click path (diagnosis of dead clicks).
                                eprintln!("chip: import clicked");
                                app.start_import(&mut core);
                            }
                        }
                        // Boot shows the NP caption set (web
                        // `captionsFor("boot")`): the same handler, with
                        // playback no-ops while the queue is empty.
                        Screen::NowPlaying | Screen::Boot => press_np_chip(&mut app, &mut core, p),
                        Screen::Splash => {
                            // A click skips the splash (min-time guard
                            // lives in the update loop).
                            app.splash_skip = true;
                        }
                    }
                }
            }
        }

        // Automation seam: menu state + hit rects on stderr (consumed
        // by tools/input_probe_win.ps1, Phase 7).
        if is_key_pressed(KeyCode::M) {
            let (panel, rows) = renderer.menu_rects(&app.options, &app.settings, app.sim_t);
            let rows_s: Vec<String> = rows
                .iter()
                .map(|r| format!("{:.1},{:.1},{:.1},{:.1}", r.0, r.1, r.2, r.3))
                .collect();
            eprintln!(
                "menu open={} page={} sel={} clock={} captions={} allday={} normalizer={} \
                 panel={:.1},{:.1},{:.1},{:.1} rows=[{}]",
                app.options.open,
                page_name(app.options.page),
                app.options.sel,
                app.settings.show_clock,
                app.settings.show_captions,
                app.settings.all_day_channels,
                app.settings.dynamic_normalizer,
                panel.0,
                panel.1,
                panel.2,
                panel.3,
                rows_s.join(";")
            );
        }

        // Automation seam: S writes the screen snapshot (works with the
        // menu open too — the Windows probe reads it mid-menu).
        if is_key_pressed(KeyCode::S) {
            // Phase 9 seam: real per-entry track counts on EVERY screen
            // (the probes bootstrap from the boot screen, where no card
            // snapshot exists yet; parsed by both input probes).
            let mut counts: Vec<(String, usize)> = core
                .counts()
                .iter()
                .map(|(e, n)| (e.bg_key().to_string(), *n))
                .collect();
            counts.sort();
            let parts: Vec<String> = counts.iter().map(|(k, n)| format!("{k}={n}")).collect();
            eprintln!("counts [{}]", parts.join(";"));
            match app.screen {
                // No card/grid snapshot exists on the boot or empty
                // screens — the seam stays silent there.
                Screen::Boot | Screen::Empty | Screen::Splash => {}
                Screen::NowPlaying => {
                    let json = snapshot::snapshot_json(
                        &app.scene,
                        &renderer.card_cam,
                        app.sim_t,
                        CANVAS_W,
                        CANVAS_H,
                    );
                    if let Err(e) = std::fs::write("snapshot.json", json) {
                        eprintln!("snapshot.json: {e}");
                    }
                }
                Screen::Channels => {
                    let json = snapshot::channels_snapshot_json(
                        &app.ch,
                        &renderer.grid_cam,
                        app.sim_t,
                        CANVAS_W,
                        CANVAS_H,
                    );
                    if let Err(e) = std::fs::write("snapshot.json", json) {
                        eprintln!("snapshot.json: {e}");
                    }
                }
            }
        }

        if menu_open {
            handle_menu_input(
                &mut app,
                &mut core,
                &mut desktop,
                &mut win,
                &renderer,
                lx,
                ly,
                in_scene,
            );
        } else {
            // △/O opens the menu (App.tsx: `runAction("menu")` from any
            // screen; production has no O-toggle — Esc/✕ closes).
            // F11: fullscreen toggle (default on launch; F11 so it never
            // collides with the `[Esc] Change Channels` binding).
            if is_key_pressed(KeyCode::F11) {
                fullscreen_on = !fullscreen_on;
                set_fullscreen(fullscreen_on);
            }
            if is_key_pressed(KeyCode::O) && app.screen != Screen::Splash {
                app.options.open(app.sim_t);
            }
            match app.screen {
                Screen::Splash => {
                    // Confirm/back inputs skip the splash (the
                    // MIN_SKIP_MS guard lives in the update loop); the
                    // menu and other per-screen bindings stay dormant
                    // until it ends.
                    if is_key_pressed(KeyCode::Space)
                        || is_key_pressed(KeyCode::Enter)
                        || is_key_pressed(KeyCode::Escape)
                    {
                        app.splash_skip = true;
                    }
                }
                Screen::Boot => {
                    // Web: Esc from boot opens the channel grid; the NP
                    // chip set is shown but playback has no queue yet.
                    if is_key_pressed(KeyCode::Escape) {
                        app.ch.open(app.sim_t);
                        app.screen = Screen::Channels;
                    }
                    if is_key_pressed(KeyCode::C) {
                        // `[C] Add Music` — same import action as the boot
                        // caption chip and the NowPlaying binding (web
                        // parity: App.tsx "c"/"C" → runAction("add") has
                        // no screen gate). Swallowed while the boot scan
                        // runs (`start_import`'s guard).
                        app.start_import(&mut core);
                    }
                }
                Screen::Empty => {
                    // Web: `[Space] Import Music…` (and C/Add) start the
                    // import; Esc does nothing on this screen.
                    if is_key_pressed(KeyCode::Space) || is_key_pressed(KeyCode::C) {
                        app.start_import(&mut core);
                    }
                }
                Screen::NowPlaying => {
                    if is_key_pressed(KeyCode::Right) {
                        app.scene.next(app.sim_t);
                        app.npv.note_action(app.sim_t);
                    }
                    if is_key_pressed(KeyCode::Left) {
                        app.scene.prev(app.sim_t);
                        app.npv.note_action(app.sim_t);
                    }
                    if is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::Space) {
                        if app.scene.pending.is_some() {
                            app.scene.confirm(app.sim_t);
                        } else if is_key_pressed(KeyCode::Space) {
                            // `[Space] Pause/Play` (PSP START): real playback
                            // through the isolated component (Phase 9 Tier 2).
                            toggle_np_playback(&mut app, &mut core);
                        }
                        app.npv.note_action(app.sim_t);
                    }
                    if is_key_pressed(KeyCode::F) {
                        // `[F] Add to Favourites` (PSP stick-up): persisted
                        // against the app-level favourites set (Phase 9).
                        toggle_np_favourite(&mut app, &mut core);
                    }
                    if is_key_pressed(KeyCode::C) {
                        // `[C] Add Music` — the same import action as the
                        // caption chip (`press_np_chip`'s Add Music branch):
                        // native folder picker, then scan + analyze (web
                        // parity: App.tsx "c"/"C" → runAction("add") →
                        // doImport). Swallowed while an update runs or the
                        // picker is already open (`start_import`'s guard).
                        app.start_import(&mut core);
                    }
                    if is_key_pressed(KeyCode::Escape) {
                        if app.scene.pending.is_some() {
                            app.scene.cancel(app.sim_t);
                            app.npv.note_action(app.sim_t);
                        } else {
                            // `[Esc] Change Channels` → open the grid.
                            app.ch.open(app.sim_t);
                            app.screen = Screen::Channels;
                        }
                    }
                    if is_mouse_button_released(MouseButton::Left)
                        && app.pressed_chip.is_none()
                        && in_scene
                    {
                        if let Some(idx) = renderer.hit_test_np(&app.scene, lx, ly) {
                            app.scene.click(idx, app.sim_t);
                            app.npv.note_action(app.sim_t);
                        }
                    }
                    // Automation seam: furniture state on stderr (Space/F
                    // toggles; consumed by tools/input_probe_win.ps1,
                    // Phase 8). Also emitted on S so the probe can read
                    // the idle caption-collapse state without an action.
                    if is_key_pressed(KeyCode::Space)
                        || is_key_pressed(KeyCode::F)
                        || is_key_pressed(KeyCode::S)
                    {
                        let chips: Vec<String> = app
                            .npv
                            .chips(app.sim_t)
                            .iter()
                            .map(|c| format!("{} {}", c.key, c.desc))
                            .collect();
                        let rects: Vec<String> = renderer
                            .np_chip_rects(&app.npv.chips(app.sim_t))
                            .iter()
                            .map(|(x, y, w, h)| format!("{:.1},{:.1},{:.1},{:.1}", x, y, w, h))
                            .collect();
                        eprintln!(
                            "np playing={} favourite={} caption={} track=[{}] chips=[{}] rects=[{}]",
                            app.npv.playing,
                            app.npv.favourite,
                            if app.npv.pending {
                                "pending"
                            } else {
                                "full"
                            },
                            // Phase 9: the real queue entry (empty title in
                            // shot mode's fallback queue — no library there).
                            current_entry(&app)
                                .map(|t| {
                                    format!(
                                        "id={} title={} artist={} album={} ms={}",
                                        t.id, t.title, t.artist, t.album, t.duration_ms
                                    )
                                })
                                .unwrap_or_default(),
                            chips.join("; "),
                            rects.join("; ")
                        );
                    }
                    if is_key_pressed(KeyCode::S) {
                        let json = snapshot::snapshot_json(
                            &app.scene,
                            &renderer.card_cam,
                            app.sim_t,
                            CANVAS_W,
                            CANVAS_H,
                        );
                        if let Err(e) = std::fs::write("snapshot.json", json) {
                            eprintln!("snapshot.json: {e}");
                        }
                    }
                }
                Screen::Channels => {
                    if is_key_pressed(KeyCode::Right) {
                        app.ch.move_col(1, app.sim_t);
                    }
                    if is_key_pressed(KeyCode::Left) {
                        app.ch.move_col(-1, app.sim_t);
                    }
                    if is_key_pressed(KeyCode::Up) {
                        app.ch.move_row(1, app.sim_t);
                    }
                    if is_key_pressed(KeyCode::Down) {
                        app.ch.move_row(0, app.sim_t);
                    }
                    if is_key_pressed(KeyCode::Enter) {
                        app.enter_channel(&mut core);
                    }
                    if is_key_pressed(KeyCode::Escape) && app.ch.phase != Phase::Exiting {
                        app.ch.back(app.sim_t);
                    }
                    // Wheel: one column step per notch (App.tsx wheel
                    // handler; STEP_PX 50 is handled by the browser, the
                    // PoC fires per event).
                    let (_hx, vy) = mouse_wheel();
                    if vy < 0.0 {
                        app.ch.move_col(1, app.sim_t);
                    } else if vy > 0.0 {
                        app.ch.move_col(-1, app.sim_t);
                    }
                    // Tile click: unselected tile → move selection;
                    // selected tile → enter; empty tiles ignored
                    // (App.tsx onClick).
                    if is_mouse_button_released(MouseButton::Left)
                        && app.pressed_chip.is_none()
                        && in_scene
                    {
                        let hit = renderer.hit_test_grid(&app.ch, app.sim_t, lx, ly);
                        if let Some(i) = hit {
                            if i != app.ch.sel {
                                app.ch.set_selection(i, app.sim_t);
                            } else {
                                app.enter_channel(&mut core);
                            }
                        }
                    }
                    // S: channel snapshot (same automation seam as the NP
                    // snapshot; consumed by tools/input_probe_win.ps1).
                    if is_key_pressed(KeyCode::S) {
                        let json = snapshot::channels_snapshot_json(
                            &app.ch,
                            &renderer.grid_cam,
                            app.sim_t,
                            CANVAS_W,
                            CANVAS_H,
                        );
                        if let Err(e) = std::fs::write("snapshot.json", json) {
                            eprintln!("snapshot.json: {e}");
                        }
                    }
                }
            }
        }

        // Furniture tracks the queue position (text-block fadeUp replay
        // on track change, Phase 8): the staged candidate when there is
        // one — web parity, NowPlaying receives `pos={pending ?? queuePos}`
        // — so metadata/marquee/dots follow the pre-selected track. The
        // favourite toggle mirrors the persisted favourites set for the
        // current (confirmed) track (Phase 9).
        let np_pos = app.scene.pending.unwrap_or(app.scene.pos);
        // Item 1: the window moved (navigation, auto-advance, eviction
        // rebind) — re-prefetch its art so the first draw of a newly
        // visible card never waits on the worker.
        let win_key = (app.scene.pos, app.scene.pending);
        if win_key != last_win_key {
            last_win_key = win_key;
            prefetch_artwork(&app, &mut core);
        }
        app.npv.sync_pos(np_pos, app.sim_t);
        // Caption set follows the staged candidate (web parity: a pending
        // card swaps in the Confirm/Cancel/Prev/Next caption set).
        app.npv.pending = app.scene.pending.is_some();
        let fav = current_entry(&app).map(|t| core.is_favourite(t.id));
        if let Some(f) = fav {
            app.npv.favourite = f;
        }
        // PSP: playback follows the selected track while the transport is
        // on (confirming a pending card switches the playing track). A
        // missing file evicts and the next track takes over.
        if app.scene.pos != last_np_pos {
            last_np_pos = app.scene.pos;
            if app.npv.playing {
                app.try_start_playback(&mut core);
            }
        }
        app.settle();
        app.update_backdrop(&mut renderer);
        draw_frame(&mut app, &mut renderer, &core.artwork);
        // Automation seam: SENSME_POC_BOOT_SHOT=/path.png exports the
        // rendered window once the now-playing screen is up (boot-parity
        // verification). Capture AFTER the blit, before the swap clears
        // the back buffer — the same read point the shot mode uses.
        if !boot_shot_done
            && app.sim_t > 4000.0
            && app.screen == Screen::NowPlaying
            && std::env::var_os("SENSME_POC_BOOT_SHOT").is_some()
        {
            boot_shot_done = true;
            if let Some(p) = std::env::var_os("SENSME_POC_BOOT_SHOT") {
                let image = get_screen_data();
                // macroquad 0.4's export_png returns (); failures surface
                // as a missing file.
                image.export_png(p.to_string_lossy().as_ref());
            }
        }
        next_frame().await;
    }
}

/// Chip button actions (controls.ts carousel: Esc Back, Enter Select).
fn press_chip_back(app: &mut App) {
    match app.screen {
        Screen::Channels if app.ch.phase != Phase::Exiting => app.ch.back(app.sim_t),
        // Boot shows the NP chip set: its Esc chip opens the grid
        // (web `runAction("back")` from boot).
        Screen::Boot => {
            app.ch.open(app.sim_t);
            app.screen = Screen::Channels;
        }
        Screen::NowPlaying => {
            app.ch.open(app.sim_t);
            app.screen = Screen::Channels;
        }
        // Empty: the web back action is a no-op on this screen.
        Screen::Empty => {}
        Screen::Channels => {}
        // Splash: no back action (any input already skips it).
        Screen::Splash => {}
    }
}

fn press_chip_select(app: &mut App, core: &mut AppCore) {
    match app.screen {
        Screen::Channels => app.enter_channel(core),
        Screen::NowPlaying => app.scene.confirm(app.sim_t),
        // No selection exists on the boot/empty screens (web: the
        // select action is a no-op there).
        Screen::Boot | Screen::Empty => {}
        // Splash: no selection (input skips it).
        Screen::Splash => {}
    }
}

/// The current Now-Playing queue entry (the real library track, or the
/// fallback entry in shot mode).
fn current_entry(app: &App) -> Option<&QueueEntry> {
    app.queue.get(app.scene.pos % app.queue.len().max(1))
}

/// The Dynamic Normalizer playback gain for `t` (ADR-018; web parity
/// `App.tsx` `normalizerGainFor`): the track's stored gain when the Sound
/// Settings toggle is ON, unity otherwise or when the record predates the
/// feature (no stored gain → never fabricate one).
fn normalizer_gain_for(t: &QueueEntry, settings: &MenuSettings) -> f32 {
    if settings.dynamic_normalizer {
        t.normalizer_gain.unwrap_or(1.0)
    } else {
        1.0
    }
}

// ---- OS media session (web parity: apps/web/src/engine/mediaSession.ts) ---

/// Diff state of the media-session publisher: only facts that CHANGED are
/// sent to the OS surfaces (SMTC / MPRIS), so the per-frame sync is cheap
/// and never spams.
#[derive(Default)]
struct MediaSync {
    /// Last published `(track id, has-artwork)` — the art presence is part
    /// of the key: art lands asynchronously after the track starts, and the
    /// OS surface re-publishes when it arrives.
    last_track: Option<(u64, bool)>,
    last_state: Option<TransportState>,
    /// Sim-time (ms) of the last position publish (500 ms ticker).
    last_pos_emit: f64,
}

/// The position ticker interval (ms) — the OS scrub UIs follow along at this
/// cadence (the web shell's `updatePositionState` is called from its player
/// tick; 500 ms keeps D-Bus/COM traffic negligible).
const POS_TICK_MS: f64 = 500.0;

/// Compute the media updates for this frame (pure — unit-tested): the
/// current track (when it changed, art included), the transport state
/// (playing / paused / stopped) and — while playing — the throttled
/// playhead position.
fn media_updates(app: &App, core: &AppCore, sync: &mut MediaSync, now_ms: f64) -> Vec<MediaUpdate> {
    let mut out = Vec::new();
    // The current track (live queue only; an empty path means no real file —
    // shot-mode fallbacks never reach here, but stay honest if they do).
    let track = current_entry(app).filter(|t| !t.path.is_empty());
    let key = track.map(|t| (t.id, core.artwork.contains_key(&t.id)));
    if key != sync.last_track {
        sync.last_track = key;
        match track {
            Some(t) => out.push(MediaUpdate::Track(build_track_info(
                t,
                core.artwork.get(&t.id),
            ))),
            None => out.push(MediaUpdate::Clear),
        }
    }
    // Transport, sink-first: nothing loaded means stopped (end of queue,
    // stop, wipe) — the UI flag alone must never claim "playing" (`NpView`
    // boots in the PSP-style active state before any sink exists). A loaded
    // sink is playing or paused per the transport flag.
    let state = if core.playback.current_path.is_none() {
        TransportState::Stopped
    } else if app.npv.playing {
        TransportState::Playing
    } else {
        TransportState::Paused
    };
    if Some(state) != sync.last_state {
        sync.last_state = Some(state);
        out.push(MediaUpdate::Transport(state));
    }
    // Playhead ticker (throttled): only while actually playing.
    if state == TransportState::Playing && now_ms - sync.last_pos_emit >= POS_TICK_MS {
        sync.last_pos_emit = now_ms;
        if let Some(ms) = core.playback.position_ms() {
            out.push(MediaUpdate::PositionMs(ms));
        }
    }
    out
}

/// Build the OS-facing track info: the web shell's title fallback
/// (`rec.title || rec.name` without extension) and the resident artwork when
/// the worker has delivered it (on-demand art — [`AppCore::artwork`]).
fn build_track_info(t: &QueueEntry, art: Option<&std::sync::Arc<[u8]>>) -> appcore::TrackInfo {
    let title = if t.title.is_empty() {
        Path::new(&t.path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        t.title.clone()
    };
    appcore::TrackInfo {
        id: t.id,
        title,
        artist: t.artist.clone(),
        album: t.album.clone(),
        duration_ms: t.duration_ms,
        art: art.cloned(),
    }
}

/// Apply one command from an OS surface (media keys, tray menu, MPRIS
/// `Raise`/`Quit`). The media actions mirror the on-screen controls exactly:
/// Play resumes the paused sink or starts the current track, Pause stops it,
/// Next/Previous stage the queue step (playback follows through the existing
/// position-change logic), Stop halts, SeekTo moves the playhead.
fn apply_shell_command(
    app: &mut App,
    core: &mut AppCore,
    desktop: &mut DesktopIntegration,
    win: &mut WindowState,
    cmd: ShellCommand,
) {
    match cmd {
        ShellCommand::Media(c) => match c {
            MediaCommand::Play => {
                if !app.npv.playing {
                    start_or_resume(app, core);
                }
            }
            MediaCommand::Pause => {
                if app.npv.playing {
                    core.playback.pause();
                    app.npv.playing = false;
                }
            }
            MediaCommand::PlayPause => toggle_np_playback(app, core),
            MediaCommand::Next => {
                // Hardware next = skip NOW + transport on (web parity:
                // mediaSession `nexttrack` → App.tsx `playAt(next)` —
                // immediate and always plays). The two-step L/R staging is
                // the on-screen UX only. The per-frame track-change block
                // starts the new track once `playing` is on. At the queue
                // end: no-op (web parity — nothing stops).
                if app.advance_to_next() {
                    app.npv.note_action(app.sim_t);
                    app.npv.playing = true;
                }
            }
            MediaCommand::Previous => {
                // Same immediate semantics backward; queue head: no-op.
                if app.advance_to_prev() {
                    app.npv.note_action(app.sim_t);
                    app.npv.playing = true;
                }
            }
            MediaCommand::Stop => {
                core.playback.stop();
                app.npv.playing = false;
            }
            MediaCommand::SeekTo(ms) => {
                if core.playback.try_seek(std::time::Duration::from_millis(ms)) {
                    desktop.publish(MediaUpdate::Seeked(ms));
                }
            }
        },
        ShellCommand::ShowWindow => {
            let was_hidden = win.hidden;
            win.show();
            win.hidden = false;
            if was_hidden {
                // Automation seam: the restore decision (probes read stderr).
                eprintln!("tray: window restored");
            }
        }
        ShellCommand::Quit => quit_app(desktop),
    }
}

/// The real quit (tray "Close Moodwave", MPRIS `Quit`, or a window close
/// while close-to-tray is OFF): tear the OS surfaces down first (they own
/// the tray icon and the media session), then order the window closed —
/// miniquad's loop checks `quit_ordered` every iteration on every platform,
/// and `AppCore::drop` finalizes the engine afterwards.
fn quit_app(desktop: &mut DesktopIntegration) {
    desktop.shutdown();
    macroquad::miniquad::window::order_quit();
}

/// Prefetch the album art for every card the scene draws — the outgoing
/// card, all visible slots, and the next one entering (`Scene::
/// prefetch_indices`, derived from the live (pos, pending) pair and the
/// slot-chain length, clamped to the queue). Every track whose id is
/// neither in `core.artwork` (already arrived) nor in
/// `core.artwork_requested` (in flight) gets an `ArtworkFor` command, so
/// no visible card waits on the worker and navigation loads the entering
/// card's cover on demand. Called wherever the queue changes: channel
/// entry, snapshot refresh, scene pos/pending change. Cheap no-ops once
/// the set is covered (the guard sets absorb the repeats).
fn prefetch_artwork(app: &App, core: &mut AppCore) {
    let len = app.queue.len();
    if len == 0 {
        return;
    }
    for idx in app.scene.prefetch_indices(len) {
        if let Some(q) = app.queue.get(idx) {
            core.request_artwork(q.id);
        }
    }
}

/// Point-in-rect test for the logical-px hit rects (`chip_at`, the empty
/// card's Import button).
fn in_rect(r: (f32, f32, f32, f32), x: f32, y: f32) -> bool {
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

/// True when a stored location reference points at a file that is gone.
/// Only a definitive `NotFound` evicts: a path that merely cannot be
/// stat-ed (permissions, etc.) is left to playback, which reports the real
/// error — never evict on an ambiguous failure (Phase 9 honesty contract).
fn file_missing(path: &str) -> bool {
    matches!(
        std::fs::metadata(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound
    )
}

/// `[Space] Pause/Play` (PSP START) against the real output sink. The UI
/// transport state only flips to playing when playback actually started —
/// a device/decode failure is reported, never papered over (Phase 9). A
/// missing file evicts the track and continues with the next one.
fn toggle_np_playback(app: &mut App, core: &mut AppCore) {
    if app.npv.playing {
        core.playback.pause();
        app.npv.playing = false;
        return;
    }
    start_or_resume(app, core);
}

/// Start — or resume — playback of the current track. Shared by the
/// `[Space]` chip, the OS media Play button (hardware keys / flyout) and
/// the boot landing: a paused sink of the SAME track resumes in place;
/// anything else (a new track, a drained sink) starts fresh.
fn start_or_resume(app: &mut App, core: &mut AppCore) {
    let same = current_entry(app)
        .map(|t| core.playback.current_path.as_deref() == Some(t.path.as_str()))
        .unwrap_or(false);
    // Resume the paused sink (same track, still alive) instead of
    // restarting the track from the beginning.
    if same && !core.playback.finished() {
        core.playback.resume();
        app.npv.playing = true;
        return;
    }
    app.try_start_playback(core);
}

/// `[F] Add to Favourites` (PSP stick-up): toggles the persisted
/// app-level favourites set and syncs the UI toggle to the result.
fn toggle_np_favourite(app: &mut App, core: &mut AppCore) {
    if let Some(t) = current_entry(app) {
        let id = t.id;
        let now = core.toggle_favourite(id);
        app.npv.favourite = now;
        app.npv.note_action(app.sim_t);
    }
}

/// Now-playing caption-chip actions (web parity): the chip set mirrors
/// `controls.ts` — the pending set (Confirm / Cancel / Prev / Next) while a
/// candidate is staged, otherwise the full seven-action set. Indices match
/// `NpView::chips`.
fn press_np_chip(app: &mut App, core: &mut AppCore, i: usize) {
    if app.npv.pending {
        // Pending set: Space Confirm / Esc Cancel / ← Prev / → Next.
        match i {
            0 => app.scene.confirm(app.sim_t),
            1 => {
                app.scene.cancel(app.sim_t);
                app.npv.note_action(app.sim_t);
            }
            2 => {
                app.scene.prev(app.sim_t);
                app.npv.note_action(app.sim_t);
            }
            3 => {
                app.scene.next(app.sim_t);
                app.npv.note_action(app.sim_t);
            }
            _ => {}
        }
        return;
    }
    // Full set: Esc Change Channels / Space Play-Pause / ← Prev / → Next /
    // F Favourite / C Add Music / O Options.
    match i {
        0 => {
            app.ch.open(app.sim_t);
            app.screen = Screen::Channels;
        }
        1 => toggle_np_playback(app, core),
        2 => {
            app.scene.prev(app.sim_t);
            app.npv.note_action(app.sim_t);
        }
        3 => {
            app.scene.next(app.sim_t);
            app.npv.note_action(app.sim_t);
        }
        4 => toggle_np_favourite(app, core),
        // `C` Add Music: the same import action as the empty screen's
        // chip — native folder picker, then scan + analyze (web parity:
        // controls.ts "Add Music" → doImport).
        5 => app.start_import(core),
        6 => app.options.open(app.sim_t),
        _ => {}
    }
}

/// Menu input routing while the menu owns the screen (App.tsx: only
/// `back` reaches the dispatcher; menu items are buttons). Keyboard
/// navigation is a PoC decision (PSP D-pad semantics); Esc/✕ close is
/// production-confirmed. The arg count is what the two screens share:
/// UI state, the engine facade, the OS-shell facade, the window-visibility
/// state, the renderer (hit rects) and the pointer context.
#[allow(clippy::too_many_arguments)]
fn handle_menu_input(
    app: &mut App,
    core: &mut AppCore,
    desktop: &mut DesktopIntegration,
    win: &mut WindowState,
    renderer: &Renderer,
    lx: f32,
    ly: f32,
    in_scene: bool,
) {
    if is_key_pressed(KeyCode::Escape) || is_key_pressed(KeyCode::X) {
        app.options.close();
        return;
    }
    if is_key_pressed(KeyCode::Up) {
        app.options.move_sel(-1, &app.settings);
    }
    if is_key_pressed(KeyCode::Down) {
        app.options.move_sel(1, &app.settings);
    }
    if is_key_pressed(KeyCode::Left) {
        app.options.back(&app.settings);
    }
    if is_key_pressed(KeyCode::Enter) {
        let a = app.options.activate(&app.settings);
        apply_action(app, core, desktop, win, a);
    }
    // Button semantics on release (Options.tsx onClick): row → activate,
    // scrim (outside the panel) → close, panel background → ignore.
    if is_mouse_button_released(MouseButton::Left) && in_scene {
        let (panel, rows) = renderer.menu_rects(&app.options, &app.settings, app.sim_t);
        if let Some(i) = rows
            .iter()
            .position(|&(x, y, w, h)| lx >= x && lx < x + w && ly >= y && ly < y + h)
        {
            let a = app.options.click(i, &app.settings);
            apply_action(app, core, desktop, win, a);
        } else if !(lx >= panel.0
            && lx < panel.0 + panel.2
            && ly >= panel.1
            && ly < panel.1 + panel.3)
        {
            app.options.close();
        }
    }
}

/// Apply a menu action's side effects (page navigation already happened
/// in the state machine). Phase 9: setting toggles persist; the library
/// actions the engine supports are real commands to the worker; the rest
/// stay faithful no-ops. Close-to-tray also drives the OS surfaces (tray
/// icon lifecycle + window visibility).
fn apply_action(
    app: &mut App,
    core: &mut AppCore,
    desktop: &mut DesktopIntegration,
    win: &mut WindowState,
    a: Option<Action>,
) {
    let Some(a) = a else { return };
    match a {
        Action::Toggle(k) => {
            let normalizer_toggled = matches!(k, SettingKey::Normalizer);
            match k {
                SettingKey::Clock => app.settings.show_clock = !app.settings.show_clock,
                SettingKey::Captions => {
                    app.settings.show_captions = !app.settings.show_captions;
                }
                SettingKey::Normalizer => {
                    app.settings.dynamic_normalizer = !app.settings.dynamic_normalizer;
                }
                SettingKey::AllDay => {
                    app.settings.all_day_channels = !app.settings.all_day_channels;
                    // Grid composition follows (App.tsx: `grid = useMemo(
                    // carouselGrid(allDayChannels, hour))`); the selection
                    // index is preserved where the new grid still has it.
                    let sel = app.ch.sel;
                    app.ch = ChannelState::new(app.settings.all_day_channels, POC_HOUR);
                    app.ch.sel = sel.min(app.ch.grid.len() - 1);
                    app.ch.set_counts(core.counts());
                }
                SettingKey::CloseToTray => {
                    app.settings.close_to_tray = !app.settings.close_to_tray;
                }
            }
            core.settings.show_clock = app.settings.show_clock;
            core.settings.show_captions = app.settings.show_captions;
            core.settings.dynamic_normalizer = app.settings.dynamic_normalizer;
            core.settings.all_day_channels = app.settings.all_day_channels;
            core.settings.close_to_tray = app.settings.close_to_tray;
            core.persist_settings();
            // Dynamic Normalizer (ADR-018): the toggle is LIVE — re-apply
            // the gain to the playing track (it glides over the PSP ramp
            // interval; web parity: App.tsx re-runs `player.setGain` on
            // every settings change). With nothing playing the value is
            // simply remembered for the next track.
            if normalizer_toggled {
                let gain = current_entry(app)
                    .map(|t| normalizer_gain_for(t, &app.settings))
                    .unwrap_or(1.0);
                core.playback.set_gain(gain);
            }
            // Close-to-tray: tray icon lifecycle + window visibility.
            if matches!(k, SettingKey::CloseToTray) {
                apply_close_to_tray(app, desktop, win);
            }
        }
        Action::Scan => core.request_scan(),
        Action::Rebuild => {
            // Web doRebuild: the corner indicator + `.status` wording
            // "Rebuilding channels…" (no modal — first-run-only). No
            // music directory ⇒ no rebuild to show.
            if !core.settings.music_dir.is_empty() {
                app.update = UpdateState {
                    active: true,
                    kind: UpdateKind::Rebuild,
                    t0: app.sim_t,
                    ..UpdateState::idle()
                };
                app.update_err_base = core.errors_seen;
                core.request_rebuild();
            }
        }
        Action::DeleteAll => {
            core.request_delete_all();
            core.clear_favourites();
            // Web doWipe: stop playback, clear the queue, land on the
            // empty-library screen — never a fabricated queue.
            core.playback.stop();
            app.npv.playing = false;
            app.queue = Vec::new();
            app.membership = None;
            core.current_channel = None;
            app.ch.abort();
            app.screen = Screen::Empty;
        }
        Action::ClearFavourites => core.clear_favourites(),
        Action::Go(_) | Action::Noop => {}
    }
}

/// Apply the close-to-tray toggle: start/stop the tray icon (platform-
/// honest — a Wayland session cannot hide windows, and other platforms have
/// no surface yet; the option persists either way) and restore the window
/// when the option turns OFF while hidden — otherwise the app would be
/// unreachable (no tray left to bring it back).
fn apply_close_to_tray(app: &App, desktop: &mut DesktopIntegration, win: &mut WindowState) {
    let on = app.settings.close_to_tray;
    let supported = close_to_tray_supported();
    if on && !supported {
        eprintln!(
            "tray: close-to-tray is unavailable on this session (Wayland or an unsupported \
             platform) — closing the window quits the app as usual"
        );
    }
    desktop.set_tray(on && supported);
    if !on && win.hidden {
        win.show();
        win.hidden = false;
    }
    // The macroquad close interception is one-way (prevent_quit): arm it
    // when the option turns ON.
    if on && supported {
        prevent_quit();
    }
}

fn page_name(p: Page) -> &'static str {
    match p {
        Page::Root => "root",
        Page::View => "view",
        Page::Sound => "sound",
        Page::Database => "database",
        Page::Help => "help",
        Page::About => "about",
    }
}

/// Render one frame: scene RT (np → scrim → grid) + letterbox blit.
/// `artwork` is the on-demand art map drained by `AppCore::poll` (the
/// shot/bench/glinfo modes pass an empty map — every card draws its
/// placeholder, as before item 1).
fn draw_frame(app: &mut App, renderer: &mut Renderer, artwork: &ArtworkMap) {
    let fit = viewport::fit(renderer.width, renderer.height);
    let water_t = get_time() as f32;
    let grid_on = app.screen == Screen::Channels;
    let dim = if grid_on {
        app.ch.np_dim(app.sim_t)
    } else {
        0.0
    };
    renderer.begin_scene();
    // Startup splash owns the whole frame (UI_SPEC §10): no NP cards,
    // furniture or chips — the screens must never visually mix.
    // `sim_t` is MILLISECONDS; the splash clock (hue cycle, ribbon
    // phase, crest drift) runs in SECONDS.
    if app.screen == Screen::Splash {
        let t = (app.sim_t / 1000.0) as f32;
        renderer.draw_splash(
            t,
            splash::hue_phase(t),
            splash::fade_alpha(app.sim_t, app.splash_fadeout),
            splash::crest_x(t),
        );
        renderer.blit(fit);
        return;
    }
    // Boot/Empty screens show no card stack (the web unmounts the
    // Now-Playing content with an empty queue): clear the scene cards
    // edge-triggered.
    if matches!(app.screen, Screen::Boot | Screen::Empty) && !app.scene.is_empty() {
        app.scene.clear_cards();
    }
    renderer.draw_np(
        &app.scene,
        &app.queue,
        artwork,
        app.queue_entry,
        water_t,
        dim,
    );
    // Now-playing furniture (Phase 8): text block z 20 + dot grid,
    // drawn above the cards but BELOW the grid scrim (z 30) so the
    // grid-open dim + scrim apply to it (styles.css `.nowplaying.dim`
    // wraps the whole layer).
    if app.screen == Screen::NowPlaying || grid_on {
        renderer.draw_np_furniture(
            &app.npv,
            app.scene.pending.unwrap_or(app.scene.pos),
            &app.queue,
            app.membership,
            hue_index(app.backdrop),
            dim,
            app.sim_t,
        );
    }
    if grid_on {
        renderer.draw_scrim(app.ch.scrim(app.sim_t));
        renderer.draw_grid(
            &app.ch,
            app.sim_t,
            app.hover_chip,
            app.pressed_chip,
            app.settings.show_captions && !app.options.open,
        );
    } else {
        if app.screen == Screen::Empty {
            // Empty-library card (App.tsx `screen === "empty"`): the
            // scene behind stays the time-of-day backdrop + water.
            renderer.draw_empty_card();
        }
        if app.settings.show_captions && !app.options.open {
            // Caption chips per screen (controls.ts `captionsFor`): the
            // empty screen swaps in its single Import chip; boot and
            // now-playing share the NP set. Hidden while the grid or
            // the menu owns the screen (captionSegs=[]).
            let chips: Vec<npview::Chip> = match app.screen {
                Screen::Empty => npview::NpView::import_chips(),
                _ => app.npv.chips(app.sim_t),
            };
            renderer.draw_np_chips(&chips, app.hover_chip, app.pressed_chip);
        }
    }
    // Update UI (App.tsx): the first-run modal (empty screen + scan)
    // gets the scrim + centered card; every later operation is the
    // corner indicator (`.update-icon` + `.status`).
    if app.update.active {
        if app.screen == Screen::Empty && app.update.kind == UpdateKind::Scan {
            let p = render::ease_out(
                ((app.sim_t - app.update.t0) / motion::MENU_OPEN_MS).clamp(0.0, 1.0) as f32,
            );
            renderer.draw_update_card(app.update.done, app.update.total, app.update.errors, p);
        } else {
            renderer.draw_update_indicator(app.sim_t, &app.update.status_text());
        }
    }
    // Furniture layer (styles.css z-order): menu (scrim+panel, z 50)
    // under the clock (z 60); the clock follows `showClock` and is
    // hidden on the empty screen (App.tsx `screen !== "empty"`).
    let clock_s = clock_text(app.live);
    renderer.draw_furniture(
        if app.options.open {
            Some((&app.options, &app.settings))
        } else {
            None
        },
        if app.settings.show_clock && app.screen != Screen::Empty {
            Some(clock_s.as_str())
        } else {
            None
        },
        app.sim_t,
    );
    renderer.blit(fit);
}

/// Deterministic shot: build the state, advance the simulation to the
/// exact time, render one frame, export PNG + JSON, exit.
/// `--size WxH` resizes the window first; the capture then includes the
/// letterbox bars (Phase 6: the logical scene is always 480×272).
async fn run_shot(args: &[String], shot_idx: usize, renderer: &mut Renderer) {
    let state = args.get(shot_idx + 1).cloned().unwrap_or_default();
    let png = args
        .iter()
        .position(|a| a == "--png")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_else(|| format!("shot_{state}.png"));
    let json_path = args
        .iter()
        .position(|a| a == "--json")
        .and_then(|i| args.get(i + 1))
        .cloned();
    // Optional override of the pinned water time (animation checks).
    let water_t = args
        .iter()
        .position(|a| a == "--water-t")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(SHOT_WATER_T);
    // Optional window size (letterbox validation).
    let size = args.iter().position(|a| a == "--size").and_then(|i| {
        args.get(i + 1).and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
        })
    });
    if let Some((w, h)) = size {
        macroquad::miniquad::window::set_window_size(w, h);
        // Let macroquad observe the new framebuffer before drawing.
        next_frame().await;
        next_frame().await;
        renderer.resize(w, h);
        // Deterministic capture: apply the backdrop re-bake synchronously.
        renderer.apply_pending_bake().await;
    }

    let mut app = App::new(false);
    // Shot mode has no engine: an empty artwork map — every card draws
    // its placeholder cover, exactly as before the on-demand art change.
    let no_art = ArtworkMap::new();
    let mut sim_t: f64 = match state.as_str() {
        // ---- now-playing (unchanged from Phase 2–5) ----
        "idle" => {
            app.screen = Screen::NowPlaying;
            0.0
        }
        "nav25" => {
            app.screen = Screen::NowPlaying;
            app.scene.next(0.0);
            130.0 // 25% of 520 ms
        }
        "nav50" => {
            app.screen = Screen::NowPlaying;
            app.scene.next(0.0);
            260.0 // 50%
        }
        "nav100" => {
            app.screen = Screen::NowPlaying;
            app.scene.next(0.0);
            520.0 // 100%
        }
        "pending" => {
            app.screen = Screen::NowPlaying;
            app.scene.next(0.0);
            520.0 // staged candidate, settled
        }
        "final" => {
            app.screen = Screen::NowPlaying;
            app.scene.next(0.0);
            app.scene.confirm(520.0);
            app.scene.next(520.0);
            app.scene.confirm(1040.0);
            1560.0 // pos=2, settled
        }
        // ---- channel grid ----
        "ch_idle" => 0.0,
        "ch_nav25" | "ch_nav50" | "ch_nav100" => {
            app.ch.move_col(1, 1_000.0);
            match state.as_str() {
                "ch_nav25" => 1_105.0, // 105 ms into the 420 ms step
                "ch_nav50" => 1_210.0, // 50%
                _ => 1_420.0,          // settled
            }
        }
        "ch_row" => {
            // R-7: boot lands on the FRONT row, so the row step goes back.
            app.ch.move_row(1, 1_000.0);
            1_210.0 // 50% of the step
        }
        "ch_enter" => {
            app.ch.select(1_000.0);
            1_120.0 // 50% of the 240 ms exit
        }
        "ch_exit" => {
            app.ch.back(1_000.0);
            1_120.0
        }
        "xfade25" | "xfade50" | "xfade75" => {
            // Mid-crossfade fidelity gate (MEMORY_PERF_PLAN item 2):
            // land on Morning without a fade, then pin the 320 ms
            // channel-switch blend at p = 0.25/0.5/0.75 — `t0` places
            // the fade so `update_backdrop` computes that exact p at
            // sim_t = 320. The GPU backdrop mix must reproduce the
            // original CPU blend (scene.ts `crossfade`) within ±1 LSB.
            app.screen = Screen::NowPlaying;
            renderer.set_backdrop_entry(Entry::Morning).await;
            let p = match state.as_str() {
                "xfade25" => 0.25,
                "xfade50" => 0.5,
                _ => 0.75,
            };
            app.fade = Some(BackdropFade {
                from: Entry::Morning,
                to: Entry::Evening,
                t0: motion::CHANNEL_SWITCH_MS * (1.0 - p),
            });
            320.0
        }
        "ch_press" => {
            app.pressed_chip = Some(1);
            0.0
        }
        "ch_hover" => {
            app.hover_chip = Some(0);
            0.0
        }
        // ---- Phase 7: options menu (open animation settled: t0 far in
        // the past so progress saturates at 1) ----
        "ch_menu" => {
            app.options.open(-1_000.0);
            0.0
        }
        "ch_menu_view" => {
            app.options.open(-1_000.0);
            app.options.page = Page::View;
            0.0
        }
        "ch_menu_help" => {
            app.options.open(-1_000.0);
            app.options.page = Page::Help;
            0.0
        }
        "ch_menu_about" => {
            app.options.open(-1_000.0);
            app.options.page = Page::About;
            0.0
        }
        "np_menu" => {
            app.screen = Screen::NowPlaying;
            app.options.open(-1_000.0);
            0.0
        }
        // ---- Phase 8: now-playing furniture (text block, captions) ----
        "np_full" => {
            // Settled NP with the full caption set (entry fresh).
            app.screen = Screen::NowPlaying;
            0.0
        }
        "np_collapsed" => {
            // Web parity: the caption bar never collapses — idle time still
            // shows the full seven-chip set (the old `[O] Options`-only
            // collapse was a PSP-era PoC behavior the web shell dropped).
            app.screen = Screen::NowPlaying;
            3_000.0
        }
        "np_pending" => {
            // A two-step candidate is staged: the pending caption set
            // (Confirm / Cancel / Prev / Next) replaces the full set.
            app.screen = Screen::NowPlaying;
            app.scene.next(0.0);
            520.0 // staged, settled
        }
        "np_pause" => {
            // Space pressed: paused, `[Space] Play` caption variant.
            app.screen = Screen::NowPlaying;
            app.npv.toggle_play(0.0);
            100.0
        }
        "np_fav" => {
            // F pressed: `[F] Unfavourite` caption variant.
            app.screen = Screen::NowPlaying;
            app.npv.toggle_favourite(0.0);
            100.0
        }
        "np_enter" => {
            // 120 ms into the 240 ms entry fadeUp (text block rising).
            app.screen = Screen::NowPlaying;
            app.npv.enter(-120.0);
            0.0
        }
        "np_track2" => {
            // Track change: text block shows queue pos 1.
            app.screen = Screen::NowPlaying;
            app.scene.next(0.0);
            520.0
        }
        "np_dim" => {
            // Grid opened from NP: furniture dimmed under the scrim
            // (demo 64.5–65.75 s; styles.css `.nowplaying.dim`).
            app.screen = Screen::Channels;
            app.ch.open(1_000.0);
            1_420.0 // settled open: dim = 1
        }
        "np_marquee" | "np_marquee_end" => {
            // Marquee gate (UI_SPEC §2): the web gate's long-title META
            // strings (apps/web/scripts/marquee.mjs) — both lines
            // overflow the 44dvw box and scroll. Album is empty, so the
            // second line is artist-only (the web gate has no album
            // tag either; exercises the filter-join path). The phase
            // origin is NpView::new's pre-capture mount (−ENTER_NP_MS);
            // sim_t pins the captured scroll phase (printed to stderr).
            app.screen = Screen::NowPlaying;
            app.queue = vec![QueueEntry {
                id: 100,
                path: String::new(),
                title: "This Extremely Long Track Title Exists Solely To Prove \
                          That The Marquee Scrolls Forever And Ever Amen"
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                artist: "An Artist Name That Is Also Quite Long Indeed So That \
                         Line Overflows Too"
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                album: String::new(),
                duration_ms: 0,
                channels: [false; N_CHANNELS],
                // Shot mode: fabricated track, no stored normalizer gain.
                normalizer_gain: None,
            }];
            match state.as_str() {
                // Mid-scroll phase: title at ~60% of its cycle (offset
                // ≈ 0.60·distance; the stderr print shows the exact
                // phase — D = 1.5 + 0.01·distance, phase = t mod D / D).
                "np_marquee" => 3_690.0,
                // End-pause phase: the hold at full scroll distance
                // (the +8 px breathing room before the loop snaps back).
                _ => 5_935.0,
            }
        }
        // ---- Phase 10 sweep: boot / empty / update screens ----
        // Startup splash mid-hold (UI_SPEC §10; R-8 PPSSPP reference).
        "splash" => {
            app.screen = Screen::Splash;
            1_500.0
        }
        // Same, late in the hue cycle (animation gate: the two splash
        // shots must differ in hue and ribbon phase).
        "splash_hue" => {
            app.screen = Screen::Splash;
            9_000.0
        }
        "boot" => {
            // Web boot screen (App.tsx initial state): backdrop + water
            // + clock + the now-playing caption set while the engine
            // loads the library.
            app.screen = Screen::Boot;
            0.0
        }
        "empty" => {
            // Empty-library card + the single `[Space] Import Music…`
            // chip (App.tsx `screen === "empty"`).
            app.screen = Screen::Empty;
            0.0
        }
        "update_card" => {
            // First-run progress card over the empty screen, mid-scan
            // (3/7 done; t0 saturated ⇒ the fadein is complete).
            app.screen = Screen::Empty;
            app.update = UpdateState {
                active: true,
                kind: UpdateKind::Scan,
                done: 3,
                total: 7,
                errors: 0,
                t0: -1_000.0,
            };
            0.0
        }
        "update_status" => {
            // Subsequent-update corner indicator over now-playing
            // (`.update-icon` + `.status`; not the modal — the modal is
            // first-run-only).
            app.screen = Screen::NowPlaying;
            app.update = UpdateState {
                active: true,
                kind: UpdateKind::Scan,
                done: 3,
                total: 7,
                errors: 0,
                t0: -1_000.0,
            };
            0.0
        }
        other => {
            eprintln!(
                "unknown shot state `{other}` (idle|nav25|nav50|nav100|pending|final| \
                 ch_idle|ch_nav25|ch_nav50|ch_nav100|ch_row|ch_enter|ch_exit|ch_press|ch_hover| \
                 xfade25|xfade50|xfade75| \
                 ch_menu|ch_menu_view|ch_menu_help|ch_menu_about|np_menu| \
                 np_full|np_collapsed|np_pause|np_fav|np_enter|np_track2|np_dim| \
                 np_marquee|np_marquee_end|boot|empty|update_card|update_status)"
            );
            std::process::exit(2);
        }
    };
    // Optional time override (`--t <ms>`): pin any shot state to an
    // arbitrary sim time — the frame-by-frame fidelity loop against the
    // R-8 captures renders the splash at matched timestamps this way.
    if let Some(v) = args
        .iter()
        .position(|a| a == "--t")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse::<f64>().ok())
    {
        sim_t = v;
    }
    app.sim_t = sim_t;
    app.scene.update(sim_t);
    // Caption set follows the staged candidate (matches the interactive loop).
    app.npv.pending = app.scene.pending.is_some();
    app.update_backdrop(renderer);

    // Deterministic water time for shots.
    let fit = viewport::fit(renderer.width, renderer.height);
    let grid_on = app.screen == Screen::Channels;
    let dim = if grid_on { app.ch.np_dim(sim_t) } else { 0.0 };
    renderer.begin_scene();
    if app.screen == Screen::Splash {
        // Startup splash shot (UI_SPEC §10): the same frame the
        // interactive loop draws (sim_t is ms; splash clock is s).
        let t = (sim_t / 1000.0) as f32;
        renderer.draw_splash(
            t,
            splash::hue_phase(t),
            splash::fade_alpha(sim_t, app.splash_fadeout),
            splash::crest_x(t),
        );
        renderer.blit(fit);
    } else {
        if matches!(app.screen, Screen::Boot | Screen::Empty) && !app.scene.is_empty() {
            app.scene.clear_cards();
        }
        renderer.draw_np(
            &app.scene,
            &app.queue,
            &no_art,
            app.queue_entry,
            water_t,
            dim,
        );
        if app.screen == Screen::NowPlaying || grid_on {
            renderer.draw_np_furniture(
                &app.npv,
                app.scene.pending.unwrap_or(app.scene.pos),
                &app.queue,
                app.membership,
                hue_index(app.backdrop),
                dim,
                sim_t,
            );
        }
        if grid_on {
            renderer.draw_scrim(app.ch.scrim(sim_t));
            renderer.draw_grid(
                &app.ch,
                sim_t,
                app.hover_chip,
                app.pressed_chip,
                app.settings.show_captions && !app.options.open,
            );
        } else {
            if app.screen == Screen::Empty {
                renderer.draw_empty_card();
            }
            if app.settings.show_captions && !app.options.open {
                let chips: Vec<npview::Chip> = match app.screen {
                    Screen::Empty => npview::NpView::import_chips(),
                    _ => app.npv.chips(sim_t),
                };
                renderer.draw_np_chips(&chips, app.hover_chip, app.pressed_chip);
            }
        }
        if app.update.active {
            if app.screen == Screen::Empty && app.update.kind == UpdateKind::Scan {
                renderer.draw_update_card(
                    app.update.done,
                    app.update.total,
                    app.update.errors,
                    1.0,
                );
            } else {
                renderer.draw_update_indicator(sim_t, &app.update.status_text());
            }
        }
        let clock_s = clock_text(false);
        renderer.draw_furniture(
            if app.options.open {
                Some((&app.options, &app.settings))
            } else {
                None
            },
            if app.settings.show_clock && app.screen != Screen::Empty {
                Some(clock_s.as_str())
            } else {
                None
            },
            sim_t,
        );
        renderer.blit(fit);
    }

    if state.starts_with("np_marquee") {
        // Debug seam: the exact captured scroll phase — `(offset,
        // distance)` px per line; phase = 0.12 + 0.76·off/dist while
        // scrolling, 1.0-equivalent hold at off == dist.
        let [t, s] = renderer.last_marquee;
        eprintln!(
            "marquee: title {}/{} px, second {}/{} px @ sim_t {}",
            t.0, t.1, s.0, s.1, sim_t
        );
    }

    let image = get_screen_data();
    image.export_png(&png);
    if let Some(path) = json_path {
        let json = if state.starts_with("ch_") {
            snapshot::channels_snapshot_json(&app.ch, &renderer.grid_cam, sim_t, CANVAS_W, CANVAS_H)
        } else {
            snapshot::snapshot_json(&app.scene, &renderer.card_cam, sim_t, CANVAS_W, CANVAS_H)
        };
        if let Err(e) = std::fs::write(&path, json) {
            eprintln!("{path}: {e}");
        }
    }
    eprintln!("shot `{state}` -> {png}");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `.status` wording follows App.tsx's `update.kind` branches
    /// (scan vs rebuild) plus the failure parenthetical; skipped and
    /// degraded stay omitted (the PoC engine reports neither).
    #[test]
    fn update_status_wording_matches_web() {
        let mut u = UpdateState::idle();
        assert_eq!(u.status_text(), "Updating channels… 0/0");
        u.done = 3;
        u.total = 7;
        assert_eq!(u.status_text(), "Updating channels… 3/7");
        u.kind = UpdateKind::Rebuild;
        assert_eq!(u.status_text(), "Rebuilding channels… 3/7");
        u.errors = 2;
        assert_eq!(u.status_text(), "Rebuilding channels… 3/7 (2 failed)");
        // A zero total never divides by zero in the label.
        let z = UpdateState {
            total: 0,
            ..UpdateState::idle()
        };
        assert_eq!(z.status_text(), "Updating channels… 0/0");
    }

    /// The empty screen's caption strip is the single Import chip
    /// (controls.ts `captionsFor("empty")`).
    #[test]
    fn empty_caption_set_is_the_import_chip() {
        let c = NpView::import_chips();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].key, "Space");
        assert_eq!(c[0].desc, "Import Music…");
    }

    /// `[C] Add Music` parity (UI_SPEC §now-playing captions, web
    /// controls.ts desktop table): the strip carries the C chip, and its
    /// action — the same `start_import` the `C` key binding calls — opens
    /// the native folder picker, and is swallowed while an update runs or
    /// the picker is already open. Headless-safe: the picker thread always
    /// reports back exactly one value (`None` without a dialog backend)
    /// and never fabricates a folder (picker.rs honesty contract).
    #[test]
    fn add_music_chip_opens_the_folder_picker() {
        let root = std::env::temp_dir().join(format!("mw-poc-addmusic-{}", std::process::id()));
        let mut core = AppCore::new(root.clone(), None);
        let mut app = App::new(false);
        app.screen = Screen::NowPlaying;

        // The strip the `C` key mirrors: a chip keyed "C", desc "Add Music".
        let chips = app.npv.chips(app.sim_t);
        let i = chips.iter().position(|c| c.key == "C").expect("C chip");
        assert_eq!(chips[i].desc, "Add Music");

        // Click parity: the chip action opens the picker (one receiver).
        press_np_chip(&mut app, &mut core, i);
        assert!(app.pick.is_some(), "Add Music chip did not open the picker");

        // Guard parity (shared with the `C` key via `start_import`): the
        // action is swallowed while an update runs — no picker spawns.
        app.pick = None; // drop the first receiver (the UI drains it live)
        app.update.active = true;
        press_np_chip(&mut app, &mut core, i);
        assert!(
            app.pick.is_none(),
            "import started while an update is active"
        );
        app.update.active = false;

        core.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The hit-rect convention shared by `chip_at` and the empty-card
    /// button: inclusive top-left, exclusive right/bottom edges.
    #[test]
    fn in_rect_is_half_open() {
        let r = (10.0, 20.0, 30.0, 40.0); // x: 10..40, y: 20..60
        assert!(in_rect(r, 10.0, 20.0));
        assert!(in_rect(r, 39.9, 59.9));
        assert!(!in_rect(r, 40.0, 30.0));
        assert!(!in_rect(r, 20.0, 60.0));
        assert!(!in_rect(r, 9.9, 30.0));
        assert!(!in_rect(r, 20.0, 19.9));
    }

    /// Missing-file detection for the eviction flow: a vanished reference is
    /// `missing`, a present file is not, and an ambiguous stat failure (a
    /// directory path that exists) is never treated as missing.
    #[test]
    fn file_missing_detects_only_definite_absence() {
        let dir = std::env::temp_dir().join(format!("mw-poc-filemissing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let gone = dir.join("gone.mp3");
        assert!(file_missing(gone.to_str().unwrap()));
        std::fs::write(&gone, b"x").expect("write file");
        assert!(!file_missing(gone.to_str().unwrap()));
        // The directory itself exists → not missing (even as a "file").
        assert!(!file_missing(dir.to_str().unwrap()));
        std::fs::remove_file(&gone).expect("remove file");
        std::fs::remove_dir(&dir).expect("remove dir");
        assert!(file_missing(gone.to_str().unwrap()));
    }

    /// AppImage asset-root detection (see [`appimage_asset_root`]): both
    /// candidates resolve `<root>/usr/share/moodwave` only when the
    /// `assets/bg_day.png` marker sits there, a valid `APPDIR` wins over a
    /// valid-but-different exe layout, and every non-AppImage layout (stale
    /// `APPDIR`, dev tree, bare binary) resolves to `None`. Pure detection —
    /// the process CWD is never touched, so this is parallel-test safe.
    #[test]
    fn appimage_asset_root_detection() {
        let base = std::env::temp_dir().join(format!("mw-poc-appimage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // Scratch AppDir layout: <root>/usr/share/moodwave/assets/bg_day.png
        // (the marker) + <root>/usr/bin/ (the exe position for candidate 2).
        let mk_root = |name: &str| {
            let root = base.join(name);
            std::fs::create_dir_all(root.join("usr/share/moodwave/assets")).expect("scratch tree");
            std::fs::write(root.join("usr/share/moodwave/assets/bg_day.png"), b"x")
                .expect("marker file");
            std::fs::create_dir_all(root.join("usr/bin")).expect("bin dir");
            root
        };
        let root_a = mk_root("a");
        let root_b = mk_root("b");
        let exe_b = root_b.join("usr/bin/sensme-poc");
        std::fs::write(&exe_b, b"x").expect("fake exe");

        // Candidate 1: the AppImage runtime's APPDIR export.
        assert_eq!(
            appimage_asset_root(Some(root_a.as_os_str()), None),
            Some(root_a.join("usr/share/moodwave"))
        );
        // Candidate 2: the current_exe fallback (extracted AppImage /
        // same-layout install).
        assert_eq!(
            appimage_asset_root(None, Some(exe_b.as_path())),
            Some(root_b.join("usr/share/moodwave"))
        );
        // Priority: a valid APPDIR beats a valid-but-different exe layout.
        assert_eq!(
            appimage_asset_root(Some(root_a.as_os_str()), Some(exe_b.as_path())),
            Some(root_a.join("usr/share/moodwave"))
        );
        // No marker → nothing resolves: stale APPDIR, dev tree, bare exe.
        let stale = base.join("stale");
        assert_eq!(appimage_asset_root(Some(stale.as_os_str()), None), None);
        let dev_exe = Path::new("/home/x/proj/target/release/sensme-poc");
        assert_eq!(appimage_asset_root(None, Some(dev_exe)), None);
        std::fs::remove_dir_all(&base).expect("cleanup");
    }

    /// User-supplied path args are resolved against the launch CWD before
    /// the AppImage switch moves it (see [`absolutize_path_args`]): relative
    /// `--music`/`--png`/`--json` values become absolute, absolute values
    /// pass through, and non-path values (`--shot`'s state name) are never
    /// touched.
    #[test]
    fn path_args_absolutize_against_launch_cwd() {
        let cwd = std::env::current_dir().expect("cwd");
        let args = absolutize_path_args(vec![
            "--music".to_string(),
            "rel/music".to_string(),
            "--shot".to_string(),
            "ch_idle".to_string(),
            "--png".to_string(),
            "out.png".to_string(),
            "--json".to_string(),
            "/abs/x.json".to_string(),
        ]);
        assert_eq!(Path::new(&args[1]), cwd.join("rel/music").as_path());
        // --shot's value is a state name, not a path.
        assert_eq!(args[3], "ch_idle");
        assert_eq!(Path::new(&args[5]), cwd.join("out.png").as_path());
        // Absolute paths pass through unchanged.
        assert_eq!(args[7], "/abs/x.json");
    }

    /// The OS-facing track info: the stored tag title wins; an empty title
    /// falls back to the file name without extension (web parity:
    /// `rec.title || rec.name.replace(/\.[^.]+$/, "")`).
    #[test]
    fn track_info_title_falls_back_to_filename() {
        let t = QueueEntry {
            id: 1,
            path: "/m/song name.mp3".into(),
            title: String::new(),
            artist: "A".into(),
            album: String::new(),
            duration_ms: 0,
            channels: [false; N_CHANNELS],
            normalizer_gain: None,
        };
        assert_eq!(build_track_info(&t, None).title, "song name");
        let mut t2 = t.clone();
        t2.title = "Real Title".into();
        assert_eq!(build_track_info(&t2, None).title, "Real Title");
    }

    /// Media-session sync (web parity: the Media Session publisher): only
    /// CHANGED facts are emitted — the initial Stopped state, Track +
    /// Playing on start, the re-publish when artwork lands, the Paused and
    /// Stopped transitions, and Clear when the queue empties.
    #[test]
    fn media_sync_emits_only_changed_facts() {
        let dir = std::env::temp_dir().join(format!("mw-poc-mediasync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut core = AppCore::new(dir.clone(), None);
        // Wait for the worker's initial snapshot (same pattern as the other
        // AppCore tests; the engine never touches the fake queue below).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < deadline && !core.poll() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut app = App::new(false);
        // A real-shaped queue entry (fake path — playback never starts).
        app.queue = vec![QueueEntry {
            id: 42,
            path: "/m/42.mp3".into(),
            title: "T42".into(),
            artist: "A".into(),
            album: "B".into(),
            duration_ms: 1000,
            channels: [false; N_CHANNELS],
            normalizer_gain: None,
        }];
        app.scene.reset(1, 0.0);
        let mut sync = MediaSync::default();

        // Frame 1: track present, nothing playing → Track + Stopped.
        let ups = media_updates(&app, &core, &mut sync, 0.0);
        assert!(ups
            .iter()
            .any(|u| matches!(u, MediaUpdate::Track(t) if t.id == 42 && t.title == "T42")));
        assert!(ups.contains(&MediaUpdate::Transport(TransportState::Stopped)));
        // Frame 2: nothing changed → silence.
        assert!(media_updates(&app, &core, &mut sync, 100.0).is_empty());

        // Artwork lands → Track re-published, now with art.
        core.artwork
            .insert(42, std::sync::Arc::from(&b"\xff\xd8\xff fake"[..]));
        let ups = media_updates(&app, &core, &mut sync, 200.0);
        assert!(ups
            .iter()
            .any(|u| matches!(u, MediaUpdate::Track(t) if t.id == 42 && t.art.is_some())));

        // Start playing (the state machine reads the UI flag + loaded path;
        // the sink itself is not real in tests).
        app.npv.playing = true;
        core.playback.current_path = Some("/m/42.mp3".into());
        let ups = media_updates(&app, &core, &mut sync, 300.0);
        assert!(ups.contains(&MediaUpdate::Transport(TransportState::Playing)));

        // Pause → Paused (the path stays loaded while paused).
        app.npv.playing = false;
        let ups = media_updates(&app, &core, &mut sync, 400.0);
        assert!(ups.contains(&MediaUpdate::Transport(TransportState::Paused)));

        // Stop → Stopped (the path clears).
        core.playback.current_path = None;
        let ups = media_updates(&app, &core, &mut sync, 500.0);
        assert!(ups.contains(&MediaUpdate::Transport(TransportState::Stopped)));

        // Queue emptied (wipe / eviction) → Clear.
        app.queue.clear();
        let ups = media_updates(&app, &core, &mut sync, 600.0);
        assert!(ups.contains(&MediaUpdate::Clear));

        core.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Web parity (App.tsx boot effect): a library with no tracks lands on
    /// the empty screen — never on now-playing with a fabricated queue (the
    /// `scene.reset(0)` length clamp would otherwise manufacture a card with
    /// seed artwork). Headless: `App::new`/`boot_land` are pure state.
    #[test]
    fn boot_with_empty_library_lands_on_empty_screen() {
        let root = std::env::temp_dir().join(format!("mw-poc-bootempty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut core = AppCore::new(root.clone(), None);
        // Wait for the worker's initial (empty) snapshot publish.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < deadline {
            if core.poll() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut app = App::new(true);
        app.boot_land(&mut core);
        assert_eq!(app.screen, Screen::Empty);
        assert!(app.queue.is_empty());
        assert!(app.membership.is_none());
        assert!(core.current_channel.is_none());
        core.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Import completion (web `doImport` completion, App.tsx): from the
    /// empty screen, bind + scan + analyze a folder; when the worker reports
    /// Ready the app must leave the empty screen for now-playing (empty
    /// queue — parity keeps `npEntry` null until a channel is entered).
    #[test]
    fn import_completion_leaves_empty_screen_for_now_playing() {
        let root = std::env::temp_dir().join(format!("mw-poc-importdone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let music = root.join("music");
        std::fs::create_dir_all(&music).expect("music dir");
        // Shared repo fixtures (same source the engine crates' tests use:
        // `fixtures/formats` at the workspace root).
        let src = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/formats");
        for f in ["tone.mp3", "tone.flac", "tone.ogg", "tone.m4a", "tone.wav"] {
            std::fs::copy(format!("{src}/{f}"), music.join(f)).expect("copy fixture");
        }
        let mut core = AppCore::new(root.join("data"), None);
        let mut app = App::new(true);
        // Boot with the empty library → the empty screen (boot_land).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < deadline && !core.poll() {}
        assert!(core.snapshot.tracks.is_empty());
        app.boot_land(&mut core);
        assert_eq!(app.screen, Screen::Empty);

        // The picker returned this folder: `import_picked_dir`'s body.
        core.set_music_dir(&music);
        app.update = UpdateState {
            active: true,
            kind: UpdateKind::Scan,
            t0: app.sim_t,
            ..UpdateState::idle()
        };
        app.update_err_base = core.errors_seen;
        core.request_scan();

        // Drive the frame loop's engine-status sync until the worker is
        // done (bounded; the fixtures analyze in ~1 s).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while std::time::Instant::now() < deadline {
            core.poll();
            app.sync_engine_status(&mut core);
            if matches!(core.status, EngineStatus::Ready) && !app.update.active {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            !app.update.active,
            "update never completed: status {:?}",
            core.status
        );
        assert!(
            core.counts().values().sum::<usize>() > 0,
            "library empty after scan: {:?}",
            core.snapshot.tracks
        );
        assert_eq!(
            app.screen,
            Screen::NowPlaying,
            "import did not leave the empty screen (status {:?})",
            core.status
        );
        // PSP-first landing: the channel of the moment opens with its
        // tracks (boot_land), so the queue is no longer empty.
        assert!(core.current_channel.is_some());
        assert!(!app.queue.is_empty());
        core.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Auto-advance on natural end of playback (web `nextIn`): the
    /// confirmed position moves to the next track; at the end of the queue
    /// it reports "no" — the caller stops the transport (no loop). A
    /// pre-staged candidate must neither be inherited nor skipped.
    #[test]
    fn advance_to_next_moves_and_stops_at_queue_end() {
        let mut app = App::new(false);
        app.scene.reset(3, 0.0);
        app.scene.next(0.0);
        app.scene.next(0.0); // stage 2 without confirming
        assert_eq!(app.scene.pending, Some(2));
        assert!(app.advance_to_next());
        assert_eq!(app.scene.pos, 1); // pos+1, not the staged 2
        assert!(app.scene.pending.is_none());
        assert!(app.advance_to_next());
        assert_eq!(app.scene.pos, 2);
        assert!(!app.advance_to_next()); // end of queue: stop, no loop
        assert_eq!(app.scene.pos, 2);
    }

    /// Media `previoustrack`: immediate backward skip (web parity: App.tsx
    /// `prev` → `playAt(prev)`). A staged on-screen candidate must not leak
    /// into the media skip (same one-step guarantee as `advance_to_next`),
    /// and the queue head is a no-op — the transport stays untouched.
    #[test]
    fn advance_to_prev_skips_back_and_stops_at_queue_head() {
        let mut app = App::new(false);
        app.scene.reset(3, 0.0);
        assert!(app.advance_to_next());
        assert_eq!(app.scene.pos, 1);
        app.scene.prev(0.0); // stage a candidate on-screen
        assert!(app.advance_to_prev());
        assert_eq!(app.scene.pos, 0);
        assert!(app.scene.pending.is_none());
        assert!(!app.advance_to_prev()); // queue head: no-op
        assert_eq!(app.scene.pos, 0);
    }

    /// The dot-grid membership follows the staged candidate (web parity:
    /// NowPlaying receives `pos={pending ?? queuePos}`).
    #[test]
    fn membership_follows_the_staged_candidate() {
        let mut app = App::new(false);
        app.queue = (0..3)
            .map(|i: usize| QueueEntry {
                id: i as u64,
                path: String::new(),
                title: format!("T{i}"),
                artist: String::new(),
                album: String::new(),
                duration_ms: 0,
                channels: {
                    let mut c = [false; N_CHANNELS];
                    c[i] = true;
                    c
                },
                normalizer_gain: None,
            })
            .collect();
        app.scene.reset(3, 0.0);
        app.sync_membership();
        assert!(app.membership.is_some_and(|m| m[0]));
        app.scene.next(0.0); // stage track 1
        app.sync_membership();
        assert!(app.membership.is_some_and(|m| m[1]));
        app.scene.confirm(0.0);
        app.sync_membership();
        assert!(app.membership.is_some_and(|m| m[1]));
    }
}
