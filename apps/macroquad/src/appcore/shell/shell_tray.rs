//! Windows tray icon: Shell_NotifyIcon + the close-to-tray context menu.
//!
//! The tray exists while the "Close to tray" option is ON (View Settings):
//! closing the window then hides it (playback continues) instead of quitting,
//! and right-clicking the icon offers **Open Moodwave** / **Close Moodwave**.
//! Left-click (or double-click) restores the window.
//!
//! Thread model: the icon belongs to a window, and the menu is a modal
//! block — neither may run on the render loop. A dedicated thread owns a
//! hidden owner window, registers the icon (`NIM_ADD` + `NIM_SETVERSION`,
//! version-4 opt-in: the Windows 11 XAML taskbar only delivers mouse
//! callbacks to version-4 icons — a legacy registration renders the icon
//! but its right-click never reaches the app; v4 packs the event into
//! LOWORD(lParam) with the icon id in HIWORD, so the raw lParam must be
//! unpacked before matching) and pumps messages
//! (`MsgWaitForMultipleObjectsEx` + `PeekMessageW` drain, the same pump the
//! SMTC thread uses). The icon is the app's own mark, loaded from the exe's
//! embedded resource (ID 1 — `build.rs` embeds `installer/app.ico`, the Moodwave
//! web mark) via `LoadImageW`; nothing new ships.
//!
//! Delivery gotcha (Win11, found the hard way): the XAML taskbar delivers
//! tray callbacks with `SendMessage` (synchronous), which dispatches
//! straight in the window proc and never enters the thread queue — a pump
//! that only drains `PeekMessageW` sees nothing and the clicks vanish.
//! `tray_wndproc` therefore re-injects every tray callback onto the
//! thread queue (`PostThreadMessageW`), where the pump picks it up like
//! any posted message. Registered callbacks also survive only inside
//! `WM_USER..=0x7FFF` on that shell (hence `WM_USER + 1`, not `WM_APP`),
//! and an elevated process needs `ChangeWindowMessageFilterEx` to let the
//! shell's messages through UIPI.
//!
//! Commands (restore / quit) travel to the render loop as [`ShellCommand`]s
//! over the shared channel; shutdown sets a flag the pump checks each tick
//! and removes the icon (`NIM_DELETE`) on the way out.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use tokio::sync::mpsc::UnboundedSender;

use super::ShellCommand;

/// Menu item ids returned by `TrackPopupMenu`.
const ID_OPEN: i32 = 101;
const ID_CLOSE: i32 = 102;

/// The tray callback message (`WM_USER + 1`); Shell_NotifyIcon callback
/// messages must be in the `WM_USER..=0x7FFF` range.
const TRAY_CALLBACK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_USER + 1;

static TRAY_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static CALLBACK_FORWARD_FAILED: AtomicBool = AtomicBool::new(false);

/// Keyboard activation of the icon (SPACE/ENTER while it has focus). Not
/// exported by the `windows` 0.54 bindings; this is the MSDN constant.
const NIN_KEYSELECT: u32 = 1025;

/// Handle to the tray thread.
pub struct TrayHandle {
    quit: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl TrayHandle {
    /// Signal the thread, wait for it to remove the icon and exit.
    /// Idempotent: the handle is taken.
    pub fn shutdown(&mut self) {
        self.quit.store(true, Ordering::SeqCst);
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
    }
}

/// Spawn the tray thread; `None` when the thread could not be spawned
/// (reported on stderr — the option simply stays without an icon).
pub fn spawn(cmd_tx: UnboundedSender<ShellCommand>) -> Option<TrayHandle> {
    let quit = Arc::new(AtomicBool::new(false));
    let h = std::thread::Builder::new()
        .name("moodwave-tray".into())
        .spawn({
            let quit = Arc::clone(&quit);
            move || run(cmd_tx, quit)
        });
    match h {
        Ok(join) => Some(TrayHandle {
            quit,
            join: Some(join),
        }),
        Err(e) => {
            eprintln!("tray: thread unavailable: {e}");
            None
        }
    }
}

/// Window procedure of the tray's owner window.
unsafe extern "system" fn tray_wndproc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    if msg == TRAY_CALLBACK {
        let thread_id = TRAY_THREAD_ID.load(Ordering::Acquire);
        if thread_id != 0
            && windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                thread_id, msg, wparam, lparam,
            )
            .is_err()
        {
            CALLBACK_FORWARD_FAILED.store(true, Ordering::Release);
        }
        return windows::Win32::Foundation::LRESULT(0);
    }
    windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn run(cmd_tx: UnboundedSender<ShellCommand>, quit: Arc<AtomicBool>) {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconGetRect, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP,
        NIM_ADD, NIM_DELETE, NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER,
        NOTIFYICON_VERSION_4, NOTIFY_ICON_DATA_FLAGS,
    };

    CALLBACK_FORWARD_FAILED.store(false, Ordering::Release);
    use windows::Win32::UI::WindowsAndMessaging::{
        ChangeWindowMessageFilterEx, CreateWindowExW, DestroyWindow, DispatchMessageW, LoadImageW,
        MsgWaitForMultipleObjectsEx, PeekMessageW, RegisterClassExW, TranslateMessage, HICON,
        HMENU, IMAGE_FLAGS, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, MSGFLT_ALLOW,
        MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CONTEXTMENU,
        WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSEXW,
    };

    unsafe {
        let hinst: HMODULE = match GetModuleHandleW(PCWSTR::null()) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("tray: GetModuleHandleW failed: {e}");
                return;
            }
        };
        let class_name = w!("MoodwaveTray");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: Default::default(),
            lpfnWndProc: Some(tray_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: windows::Win32::Foundation::HINSTANCE(hinst.0),
            hIcon: Default::default(),
            hCursor: Default::default(),
            hbrBackground: Default::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: class_name,
            hIconSm: Default::default(),
        };
        if RegisterClassExW(&wc) == 0 {
            eprintln!("tray: window class registration failed");
            return;
        }
        // Hidden owner window: the icon hangs off it, the menu is owned by
        // it. Never shown.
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
            windows::Win32::Foundation::HINSTANCE(hinst.0),
            None,
        );
        if hwnd.0 == 0 {
            eprintln!("tray: owner window creation failed");
            return;
        }
        // The pump lives on this thread; the window proc forwards shell
        // callbacks (which may arrive via SendMessage and never enter the
        // queue) onto this thread's queue via the stored id.
        TRAY_THREAD_ID.store(GetCurrentThreadId(), Ordering::Release);

        // Explorer sends tray callbacks from a lower-integrity process. If
        // Moodwave is running elevated, UIPI otherwise blocks this custom
        // message while still allowing the icon itself to appear.
        if let Err(e) = ChangeWindowMessageFilterEx(hwnd, TRAY_CALLBACK, MSGFLT_ALLOW, None) {
            eprintln!("tray: callback message filter setup failed: {e}");
            let _ = DestroyWindow(hwnd);
            return;
        }

        // The app icon, from the exe's embedded resource (ID 1 — the same
        // `installer/app.ico` the Explorer icon uses).
        let icon = match LoadImageW(
            windows::Win32::Foundation::HINSTANCE(hinst.0),
            PCWSTR(1 as *const u16), // MAKEINTRESOURCEW(1)
            IMAGE_ICON,
            0,
            0,
            IMAGE_FLAGS(LR_DEFAULTSIZE.0 | LR_SHARED.0),
        ) {
            Ok(h) => HICON(h.0),
            Err(e) => {
                eprintln!("tray: icon load failed: {e}");
                HICON::default()
            }
        };

        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        // Version-4 opt-in: the Windows 11 (XAML) taskbar only delivers
        // mouse callbacks to version-4 icons — a legacy (uVersion 0)
        // registration renders the icon but its right-click never reaches
        // the app (the dead tray menu). NIF_SHOWTIP is part of the opt-in
        // (version 4 hides the tooltip otherwise).
        nid.uFlags = NOTIFY_ICON_DATA_FLAGS(NIF_MESSAGE.0 | NIF_ICON.0 | NIF_TIP.0 | NIF_SHOWTIP.0);
        nid.uCallbackMessage = TRAY_CALLBACK;
        nid.hIcon = icon;
        // `uVersion` is unioned with `uTimeout` in the real struct — the
        // windows-rs binding exposes it through the anonymous union.
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        for (i, u) in "Moodwave"
            .encode_utf16()
            .chain(std::iter::once(0u16))
            .enumerate()
            .take(128)
        {
            nid.szTip[i] = u;
        }
        if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
            eprintln!("tray: icon registration failed");
            let _ = DestroyWindow(hwnd);
            return;
        }
        // MSDN: NIM_SETVERSION must follow every NIM_ADD — it is what
        // actually switches the shell to the version-4 callback behaviour
        // (without it the uVersion field is ignored).
        if !Shell_NotifyIconW(NIM_SETVERSION, &nid).as_bool() {
            eprintln!("tray: version-4 opt-in rejected (legacy callbacks)");
        } else {
            eprintln!("tray: version-4 opt-in accepted");
        }
        // Liveness probe: is OUR icon actually placed in the tray? An
        // orphan left by a killed instance (Task Manager skips the
        // NIM_DELETE) looks identical to the user but never receives any
        // click — GetRect only answers for icons owned by a live process,
        // so this separates "broken menu" from "clicked a dead icon".
        let ident = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: hwnd,
            uID: nid.uID,
            guidItem: Default::default(),
        };
        match Shell_NotifyIconGetRect(&ident) {
            Ok(r) => {
                eprintln!(
                    "tray: icon live in tray at ({},{})-({},{})",
                    r.left, r.top, r.right, r.bottom
                );
            }
            Err(e) => {
                eprintln!(
                    "tray: icon NOT live in tray ({e}) — any visible Moodwave icon is an orphan"
                );
            }
        }
        // Diagnostics (visible when launched from a terminal — console.rs
        // attaches): the tray seam traces every callback so a dead menu can
        // be localised without a debugger.
        eprintln!("tray: icon added, awaiting callbacks on 0x{TRAY_CALLBACK:X}");

        // Pump until shutdown.
        let mut other_seen = 0u32;
        while !quit.load(Ordering::SeqCst) {
            if CALLBACK_FORWARD_FAILED.swap(false, Ordering::AcqRel) {
                eprintln!("tray: failed to forward callback to message pump");
            }
            MsgWaitForMultipleObjectsEx(None, 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut msg = std::mem::zeroed();
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == TRAY_CALLBACK {
                    // Version 4 packs the event into LOWORD(lParam) and the
                    // icon id into HIWORD — matching the raw lParam against
                    // WM_* constants silently drops every event (the id bits
                    // never match). Unpack before matching.
                    let lparam = msg.lParam.0 as u32;
                    let event = lparam & 0xFFFF;
                    eprintln!("tray: callback lParam=0x{lparam:X} event=0x{event:X}");
                    match event {
                        // Version-4 activation (left click / keyboard
                        // activate) arrives as NIN_SELECT / NIN_KEYSELECT;
                        // the legacy shell sends WM_LBUTTONUP/DBLCLK.
                        NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                            // Unbounded channel: never blocks; Err only when
                            // the render loop is already gone.
                            let _ = cmd_tx.send(ShellCommand::ShowWindow);
                        }
                        // Version-4 right-click sends BOTH WM_RBUTTONUP and
                        // WM_CONTEXTMENU for one gesture (legacy:
                        // WM_RBUTTONUP only). Show the menu on the first and
                        // drain the twin, or the second re-opens the menu
                        // the moment it closes.
                        WM_RBUTTONUP | WM_CONTEXTMENU => {
                            show_menu(hwnd, &cmd_tx);
                            let mut twin = std::mem::zeroed();
                            while PeekMessageW(
                                &mut twin,
                                HWND::default(),
                                TRAY_CALLBACK,
                                TRAY_CALLBACK,
                                PM_REMOVE,
                            )
                            .as_bool()
                            {}
                        }
                        _ => {}
                    }
                    continue;
                }
                // Canary: the first ten non-callback messages prove the pump
                // is alive and which window receives them. When tray clicks
                // go missing, hover traffic (WM_MOUSEMOVE 0x200 events
                // arrive as callbacks under v4) separates "the shell routes
                // to this window but the click is lost" from "nothing routes
                // here — the visible icon is not ours".
                if other_seen < 10 {
                    other_seen += 1;
                    eprintln!(
                        "tray: pump msg=0x{:X} hwnd=0x{:X}",
                        msg.message, msg.hwnd.0 as usize
                    );
                }
                TranslateMessage(&msg as *const _);
                DispatchMessageW(&msg as *const _);
            }
        }

        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        let _ = DestroyWindow(hwnd);
        TRAY_THREAD_ID.store(0, Ordering::Release);
    }
}

/// The right-click menu: **Open Moodwave** restores the window, **Close
/// Moodwave** quits the app for real. `TPM_RETURNCMD` returns the selected
/// item directly, so dispatch does not depend on modal-loop `WM_COMMAND`
/// delivery.
fn show_menu(hwnd: windows::Win32::Foundation::HWND, cmd_tx: &UnboundedSender<ShellCommand>) {
    use windows::core::w;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, SetForegroundWindow,
        TrackPopupMenu, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    };
    unsafe {
        let menu = match CreatePopupMenu() {
            Ok(m) => m,
            Err(e) => {
                eprintln!("tray: menu creation failed: {e}");
                return;
            }
        };
        if AppendMenuW(menu, MF_STRING, ID_OPEN as usize, w!("Open Moodwave")).is_err() {
            eprintln!("tray: menu append 'Open Moodwave' failed");
            let _ = DestroyMenu(menu);
            return;
        }
        if AppendMenuW(menu, MF_STRING, ID_CLOSE as usize, w!("Close Moodwave")).is_err() {
            eprintln!("tray: menu append 'Close Moodwave' failed");
            let _ = DestroyMenu(menu);
            return;
        }
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            // The classic tray-menu recipe: take foreground first, or the
            // menu is cancelled instantly by the focus change (most visible
            // when the icon lives in the Windows 11 overflow flyout).
            let _ = SetForegroundWindow(hwnd);
            let sel = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                None,
            )
            .0;
            eprintln!("tray: menu selected={sel}");
            // MSDN: hand focus back to the notification area once the
            // icon's UI operation is complete — after a menu dismissal the
            // taskbar otherwise keeps focus parked on the (hidden) owner.
            use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIM_SETFOCUS, NOTIFYICONDATAW};
            let mut focus = NOTIFYICONDATAW::default();
            focus.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            focus.hWnd = hwnd;
            focus.uID = 1;
            let _ = Shell_NotifyIconW(NIM_SETFOCUS, &focus);
            match sel {
                ID_OPEN => {
                    let _ = cmd_tx.send(ShellCommand::ShowWindow);
                }
                ID_CLOSE => {
                    let _ = cmd_tx.send(ShellCommand::Quit);
                }
                _ => {}
            }
        } else {
            eprintln!("tray: menu skipped — GetCursorPos failed");
        }
        let _ = DestroyMenu(menu);
    }
}
