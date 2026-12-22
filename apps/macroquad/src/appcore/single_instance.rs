//! Single instance: the second launch foregrounds the running one instead
//! of opening a duplicate.
//!
//! Two instances mean two audio sinks fighting over the output device, two
//! media sessions on one bus name (Linux: the second `request_name` fails;
//! Windows: two SMTC sessions + two tray icons) and two settings writers —
//! none of which the user asked for. The check runs BEFORE the engine/audio
//! boot, so a duplicate never decodes a single sample:
//!
//! - **Windows**: a named mutex (`MoodwaveSingleInstance`) — held for the
//!   process lifetime (the handle is leaked on purpose) and released by
//!   the OS on crash or kill, so a dead instance never blocks a relaunch.
//! - **Linux**: `flock(LOCK_EX | LOCK_NB)` on `<data dir>/instance.lock` —
//!   the fd is kept open for the process lifetime and released on exit or
//!   crash. Per-data-dir, so the input probe's scratch `MOODWAVE_DATA_DIR`
//!   is unaffected.
//!
//! On `Existing` the running window is brought to the front — shown if it
//! was hidden to tray — and the caller exits. Platforms without a window
//! surface cannot be checked against; they boot (honest no-op).

#[cfg(target_os = "linux")]
use std::path::Path;

/// Outcome of the single-instance check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceCheck {
    /// This process is the only instance — boot normally.
    First,
    /// Another instance holds the lock; its window has been foregrounded
    /// (shown if hidden to tray). The caller exits.
    Existing,
}

/// Bring the running instance's window to the front, showing it if it is
/// hidden (close-to-tray) or minimized.
fn foreground_existing() {
    #[cfg(windows)]
    {
        if let Some(h) = crate::appcore::win_hwnd::main_hwnd() {
            crate::appcore::win_hwnd::foreground(h);
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(w) = crate::appcore::x11win::X11Window::find(crate::appcore::WINDOW_TITLE) {
            w.show();
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        // No window surface on this platform yet — nothing to foreground.
    }
}

/// Acquire the single-instance lock. On [`InstanceCheck::Existing`] the
/// running window has already been foregrounded; the caller exits.
pub fn acquire() -> InstanceCheck {
    #[cfg(windows)]
    {
        use windows::core::w;
        use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows::Win32::System::Threading::CreateMutexW;

        // The handle is leaked on purpose: the mutex must live as long as
        // the process (and die with it). A failed create (not "already
        // exists") boots anyway — refusing to start over a mutex quirk is
        // worse than a rare duplicate.
        let _held = unsafe { CreateMutexW(None, false, w!("MoodwaveSingleInstance")) };
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            foreground_existing();
            return InstanceCheck::Existing;
        }
        InstanceCheck::First
    }
    #[cfg(target_os = "linux")]
    {
        let path = crate::appcore::default_data_dir().join("instance.lock");
        match flock_path(&path) {
            Ok(Some(held)) => {
                // Keep the fd for the process lifetime (the lock dies with
                // the process, crash included).
                std::mem::forget(held);
                InstanceCheck::First
            }
            Ok(None) => {
                foreground_existing();
                InstanceCheck::Existing
            }
            // Unreadable data dir / fs quirk: boot honestly rather than
            // refusing to start over a permissions artifact.
            Err(e) => {
                eprintln!("single instance: lock unavailable ({e}) — continuing");
                InstanceCheck::First
            }
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        InstanceCheck::First
    }
}

/// `flock` on `path`. `Ok(Some(file))` = locked (keep the file open for the
/// lock's lifetime); `Ok(None)` = another holder; `Err` = I/O problem.
#[cfg(target_os = "linux")]
fn flock_path(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    use std::os::unix::io::AsRawFd;

    // The lock file's content is meaningless (the lock lives in the fd);
    // `truncate(false)` keeps every start from rewriting it.
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(Some(file));
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(None)
    } else {
        Err(err)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// The flock contract: first open locks, a second open on the same file
    /// sees the holder, releasing frees it again. (Same-process, different
    /// fd — flock locks per open file description, so this mirrors two
    /// processes exactly.)
    #[test]
    fn flock_locks_and_detects_existing_holder() {
        let dir = std::env::temp_dir().join(format!("mw-poc-single-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("instance.lock");

        let held = flock_path(&path).unwrap().expect("first lock");
        assert!(flock_path(&path).unwrap().is_none(), "second holder");
        drop(held);
        assert!(flock_path(&path).unwrap().is_some(), "released");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
