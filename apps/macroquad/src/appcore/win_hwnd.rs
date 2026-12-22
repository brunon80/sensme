//! Main-window discovery + hide/show (Windows close-to-tray).
//!
//! macroquad/miniquad owns the render window and exposes no hide API, so
//! the close-to-tray path finds the window the same way the Linux helper
//! does — by its exact title ([`crate::appcore::WINDOW_TITLE`], the single
//! source of truth shared with `window_conf`) — and shows/hides it through
//! `ShowWindow`. The tray and SMTC threads' own windows are never shown and
//! carry different titles, so the match is unambiguous.
//!
//! All calls run on the render thread (the window's owning thread), which
//! is what `ShowWindow`/`SetForegroundWindow` require.

use std::sync::OnceLock;

use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, SetForegroundWindow, ShowWindow, SW_HIDE,
    SW_RESTORE,
};

/// The title to match (UTF-16, NO trailing null), resolved once. The
/// comparison decodes both sides with `from_utf16_lossy`; a stored NUL would
/// make every match fail (the shipped bug that made X/Alt+F4 a no-op).
static EXPECTED_TITLE: OnceLock<Vec<u16>> = OnceLock::new();

/// `EnumWindows` callback: the first window whose title is exactly the
/// app's. Visibility is deliberately NOT filtered: the window is looked up
/// both to hide it (visible) and to show it again (hidden to tray) — a
/// visible-only match could never restore. The title is unique to the main
/// window (the SMTC/tray pump windows carry "Moodwave"), so the match stays
/// unambiguous. Stopping early (FALSE) is the standard short-cut.
unsafe extern "system" fn find_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let out = lparam.0 as *mut Option<HWND>;
    let len = GetWindowTextLengthW(hwnd);
    if len > 0 {
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(hwnd, &mut buf);
        if n > 0 {
            let title = String::from_utf16_lossy(&buf[..n as usize]);
            let expected = EXPECTED_TITLE
                .get()
                .map(|v| String::from_utf16_lossy(v))
                .unwrap_or_default();
            if title == expected {
                if !out.is_null() {
                    *out = Some(hwnd);
                }
                return BOOL(0); // stop enumerating
            }
        }
    }
    BOOL(1) // continue
}

/// The app's main window (visible or hidden to tray), or `None` when it is
/// not found (no window yet in this desktop session).
pub fn main_hwnd() -> Option<HWND> {
    EXPECTED_TITLE.get_or_init(|| crate::appcore::WINDOW_TITLE.encode_utf16().collect());
    let mut found: Option<HWND> = None;
    let _ = unsafe {
        EnumWindows(
            Some(find_cb),
            LPARAM(&mut found as *mut Option<HWND> as isize),
        )
    };
    found
}

/// Hide the window (close-to-tray): it leaves the screen and the taskbar;
/// playback and the render loop keep running.
pub fn hide(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

/// Show the window again and bring it to the front (tray restore).
pub fn show(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Bring the window to the front, restoring it from minimized — the single
/// -instance path: the second launch foregrounds the running one (works on
/// hidden windows too, unlike a minimized-only restore).
pub fn foreground(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
}
