//! Terminal diagnostics for the Windows GUI-subsystem exe.
//!
//! `main.rs` builds the exe with `#![windows_subsystem = "windows"]`, so
//! double-clicking (Explorer, Start menu, installer shortcut) never opens a
//! CMD window beside the app. The price, per Microsoft's AttachConsole
//! docs: a GUI-subsystem process whose parent has no console to inherit
//! from starts with *no* usable standard handles, so every `eprintln!`
//! diagnostic — engine errors, playback failures, snapshot writes — goes
//! nowhere, including when the exe is started from a cmd/PowerShell prompt.
//!
//! [`attach_parent_console`] buys the terminal back: it attaches the
//! process to the console of whatever launched it and points stdout/stderr
//! at that console's output buffer. Behavior by launch mode:
//!
//! - double-click / shortcut (no parent console): attach fails, the app
//!   stays a console-less GUI — exactly what we want;
//! - `sensme-poc.exe` typed at a cmd/PowerShell prompt: attach succeeds,
//!   `eprintln!` output shows in that terminal;
//! - launches that already choose where output goes — `run_win.bat`'s
//!   `2> logs\last.log`, `cargo run`'s pipes, any `> file` / `| pipe` —
//!   hand the process *valid inherited handles*, which this module leaves
//!   untouched (Microsoft: "the exception … is if the application is
//!   launched with handle inheritance by its parent process").
//!
//! Two deliberate consequences, shared by every GUI tool that does this:
//! the shell does not wait for a GUI-subsystem child, so the prompt comes
//! back before the app's output lands; and while attached, Ctrl+C /
//! Ctrl+Break typed at that prompt are swallowed — the prompt already
//! returned, so the keystroke belongs to the shell, not to an app that was
//! never a foreground job there. Closing the terminal still ends the app
//! (CTRL_CLOSE_EVENT is deliberately unhandled), same as a console build.
//!
//! Must run before the first print: Rust's stdio caches the standard
//! handles on first use. kernel32 is already linked by std (same rationale
//! as `glinfo.rs`), so no new dependency is introduced (AGENTS.md §2).

/// Attach to the launching terminal's console, when there is one to attach
/// to and nothing already redirects our output. See the module docs for the
/// full behavior matrix. No-op on non-Windows (stdio always works there).
pub fn attach_parent_console() {
    #[cfg(windows)]
    windows::attach();
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;

    // winbase.h / wincon.h constants. Raw kernel32 declarations only —
    // std links kernel32, same rationale as `glinfo.rs`, no new dependency.
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF; // (DWORD)-1
    const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF6; // (DWORD)-10
    const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4; // (DWORD)-12
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const OPEN_EXISTING: u32 = 0x0000_0003;
    /// (HANDLE)-1 — CreateFileA's failure value.
    const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;

    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
        fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
        fn SetStdHandle(n_std_handle: u32, h_console: *mut c_void) -> i32;
        fn CreateFileA(
            lp_file_name: *const i8,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *mut c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: *mut c_void,
        ) -> *mut c_void;
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }

    /// True when a standard handle is unusable (NULL or INVALID_HANDLE_VALUE).
    fn is_invalid(h: *mut c_void) -> bool {
        h.is_null() || h == INVALID_HANDLE_VALUE
    }

    /// Swallow Ctrl+C (0) / Ctrl+Break (1) typed at the prompt that launched
    /// us — those keystrokes belong to the shell (the prompt already
    /// returned), and the app was never a foreground job there. Every other
    /// event (console close, logoff, shutdown) returns unhandled: the system
    /// ends the process when its console closes, handler or not, which is
    /// the intended lifetime. Must stay panic-free (the system calls it on
    /// an arbitrary thread).
    unsafe extern "system" fn swallow_shell_interrupts(ctrl_type: u32) -> i32 {
        match ctrl_type {
            0 | 1 => 1, // CTRL_C_EVENT / CTRL_BREAK_EVENT: handled (ignored)
            _ => 0,     // everything else: default behavior
        }
    }

    pub(super) fn attach() {
        // A launcher that already chose where this process writes —
        // `run_win.bat`'s `2> logs\last.log`, `cargo run`'s pipes, any
        // redirection — leaves valid handles behind; that choice stands.
        let out = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        let err = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
        if !is_invalid(out) && !is_invalid(err) {
            return;
        }

        // No usable handles: adopt the parent's console when there is one.
        // Double-click / shortcut (parent = Explorer): no parent console,
        // attach fails, we stay a console-less GUI. (Already attached with
        // usable handles would have returned above; an exotic parent that
        // is attached but handle-less simply fails here — best-effort.)
        if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
            return;
        }

        // The attached console is not reflected in the standard handle
        // table (that was fixed at process creation), so point the missing
        // streams at its output buffer. CONOUT$ fails only when no console
        // is attached at all, which cannot happen after a successful
        // AttachConsole; the handle lives until process exit by design.
        let conout = unsafe {
            CreateFileA(
                c"CONOUT$".as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if is_invalid(conout) {
            return;
        }
        if is_invalid(out) {
            unsafe { SetStdHandle(STD_OUTPUT_HANDLE, conout) };
        }
        if is_invalid(err) {
            unsafe { SetStdHandle(STD_ERROR_HANDLE, conout) };
        }

        // We are on the shell's console now: don't let Ctrl+C / Ctrl+Break
        // typed at its prompt kill the app (see swallow_shell_interrupts).
        unsafe { SetConsoleCtrlHandler(Some(swallow_shell_interrupts), 1) };
    }
}

#[cfg(test)]
mod tests {
    /// The attach path is best-effort diagnostics plumbing: it must never
    /// panic and never corrupt stdio. On Linux/macOS it is a pure no-op;
    /// on Windows under `cargo test` (console-subsystem build with
    /// inherited handles) it returns at the first check.
    #[test]
    fn attach_parent_console_is_safe() {
        super::attach_parent_console();
    }
}
