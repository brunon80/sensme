//! X11 window hide/show for close-to-tray (Linux).
//!
//! macroquad/miniquad owns the render window's X connection and exposes no
//! hide API, so this module speaks Xlib directly over a `dlopen`ed
//! `libX11.so.6` — the same runtime-loading pattern miniquad itself uses for
//! its X11 backend (and the validation probe uses from Python): no new
//! link-time dependency, no C in the analysis path.
//!
//! The app window is found by its exact title (`_NET_WM_NAME`, falling back
//! to `WM_NAME` — miniquad sets only the former; the probe's
//! `find_window` does the same walk). Hiding unmaps the window (playback
//! keeps running — the audio path is independent of the window); showing
//! maps + raises + re-focuses it.
//!
//! Wayland sessions are deliberately NOT handled: there is no protocol for
//! an external client to unmap another client's surface, and the shell's
//! Wayland backend destroys the surface on close — the caller keeps the
//! close-to-tray interception off there (honest seam, reported on stderr).
//!
//! All calls happen on the render thread; the `Display` connection is opened
//! once and kept for the process lifetime.

use std::sync::OnceLock;

use libc::{c_char, c_int, c_long, c_ulong, c_void};

/// Xlib function pointers, resolved once via `dlopen`/`dlsym`. The raw
/// pointers are process-wide by design: resolution happens exactly once
/// (`OnceLock`), afterwards the struct is only read, and the X connection
/// lives on the render thread (see [`X11Window`]).
struct LibX11 {
    // The dlopen handle: kept (and deliberately never `dlclose`d) so the
    // library — and therefore the function pointers below — stays loaded for
    // the process lifetime. Nothing reads it back; that is the point.
    #[allow(dead_code)]
    lib: *mut c_void,
    xopen_display: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    xclose_display: unsafe extern "C" fn(*mut c_void) -> c_int,
    xdefault_screen: unsafe extern "C" fn(*mut c_void) -> c_int,
    xroot_window: unsafe extern "C" fn(*mut c_void, c_int) -> c_ulong,
    xquery_tree: unsafe extern "C" fn(
        *mut c_void,
        c_ulong,
        *mut c_ulong,
        *mut c_ulong,
        *mut *mut c_ulong,
        *mut c_ulong,
    ) -> c_int,
    xintern_atom: unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_ulong,
    xget_window_property: unsafe extern "C" fn(
        *mut c_void,
        c_ulong,
        c_ulong,
        c_long,
        c_long,
        c_int,
        c_ulong,
        *mut c_ulong,
        *mut c_int,
        *mut c_ulong,
        *mut c_ulong,
        *mut *mut c_void,
    ) -> c_int,
    xfree: unsafe extern "C" fn(*mut c_void),
    xunmap_window: unsafe extern "C" fn(*mut c_void, c_ulong),
    xmap_window: unsafe extern "C" fn(*mut c_void, c_ulong),
    xraise_window: unsafe extern "C" fn(*mut c_void, c_ulong),
    xset_input_focus: unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_ulong),
    xflush: unsafe extern "C" fn(*mut c_void),
}

// Resolved once, then read-only (see the struct docs): the raw pointers are
// safe to share under that discipline.
unsafe impl Send for LibX11 {}
unsafe impl Sync for LibX11 {}

/// `dlopen` + resolve, once per process. `None` when libX11 is unavailable
/// (the caller reports the seam and leaves close-to-tray inert).
fn libx11() -> Option<&'static LibX11> {
    static LIB: OnceLock<Option<LibX11>> = OnceLock::new();
    LIB.get_or_init(|| {
        unsafe {
            // Same library miniquad's X11 backend loads at runtime.
            let lib = libc::dlopen(c"libX11.so.6".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
            if lib.is_null() {
                return None;
            }
            macro_rules! sym {
                ($name:literal) => {
                    libc::dlsym(lib, concat!($name, "\0").as_ptr() as *const c_char)
                };
            }
            let xopen_display = sym!("XOpenDisplay") as *const ();
            let xclose_display = sym!("XCloseDisplay") as *const ();
            let xdefault_screen = sym!("XDefaultScreen") as *const ();
            let xroot_window = sym!("XRootWindow") as *const ();
            let xquery_tree = sym!("XQueryTree") as *const ();
            let xintern_atom = sym!("XInternAtom") as *const ();
            let xget_window_property = sym!("XGetWindowProperty") as *const ();
            let xfree = sym!("XFree") as *const ();
            let xunmap_window = sym!("XUnmapWindow") as *const ();
            let xmap_window = sym!("XMapWindow") as *const ();
            let xraise_window = sym!("XRaiseWindow") as *const ();
            let xset_input_focus = sym!("XSetInputFocus") as *const ();
            let xflush = sym!("XFlush") as *const ();
            if xopen_display.is_null()
                || xclose_display.is_null()
                || xdefault_screen.is_null()
                || xroot_window.is_null()
                || xquery_tree.is_null()
                || xintern_atom.is_null()
                || xget_window_property.is_null()
                || xfree.is_null()
                || xunmap_window.is_null()
                || xmap_window.is_null()
                || xraise_window.is_null()
                || xset_input_focus.is_null()
                || xflush.is_null()
            {
                libc::dlclose(lib);
                return None;
            }
            Some(LibX11 {
                lib,
                xopen_display: std::mem::transmute_copy(&xopen_display),
                xclose_display: std::mem::transmute_copy(&xclose_display),
                xdefault_screen: std::mem::transmute_copy(&xdefault_screen),
                xroot_window: std::mem::transmute_copy(&xroot_window),
                xquery_tree: std::mem::transmute_copy(&xquery_tree),
                xintern_atom: std::mem::transmute_copy(&xintern_atom),
                xget_window_property: std::mem::transmute_copy(&xget_window_property),
                xfree: std::mem::transmute_copy(&xfree),
                xunmap_window: std::mem::transmute_copy(&xunmap_window),
                xmap_window: std::mem::transmute_copy(&xmap_window),
                xraise_window: std::mem::transmute_copy(&xraise_window),
                xset_input_focus: std::mem::transmute_copy(&xset_input_focus),
                xflush: std::mem::transmute_copy(&xflush),
            })
        }
    })
    .as_ref()
}

/// The app's X11 window: one `Display` connection, kept for the process
/// lifetime (used only from the render thread — `Send`/`Sync` are asserted
/// for the type, the discipline lives in the caller).
pub struct X11Window {
    lib: &'static LibX11,
    dpy: *mut c_void,
    win: c_ulong,
}

// The connection is never shared across threads by the caller (render loop
// only); the marker types exist because the raw pointers are not `Send`.
unsafe impl Send for X11Window {}
unsafe impl Sync for X11Window {}

impl X11Window {
    /// Find the app window by exact title (tree walk, depth-capped like the
    /// validation probe) and open a connection to it.
    pub fn find(title: &str) -> Option<X11Window> {
        let lib = libx11()?;
        unsafe {
            let dpy = (lib.xopen_display)(std::ptr::null());
            if dpy.is_null() {
                return None;
            }
            let screen = (lib.xdefault_screen)(dpy);
            let root = (lib.xroot_window)(dpy, screen);
            let win = find_by_title(lib, dpy, root, title, 0)?;
            Some(X11Window { lib, dpy, win })
        }
    }

    /// Hide the window (unmap). Playback is unaffected — audio runs on
    /// cpal's thread, independent of the window.
    pub fn hide(&self) {
        unsafe {
            (self.lib.xunmap_window)(self.dpy, self.win);
            (self.lib.xflush)(self.dpy);
        }
    }

    /// Show the window again (map + raise + focus).
    pub fn show(&self) {
        unsafe {
            (self.lib.xmap_window)(self.dpy, self.win);
            (self.lib.xraise_window)(self.dpy, self.win);
            // RevertToParent = 2; CurrentTime = 0.
            (self.lib.xset_input_focus)(self.dpy, self.win, 2, 0);
            (self.lib.xflush)(self.dpy);
        }
    }
}

impl Drop for X11Window {
    fn drop(&mut self) {
        unsafe {
            (self.lib.xclose_display)(self.dpy);
        }
    }
}

/// Recursive tree walk for the exact title (depth cap mirrors the probe's
/// `find_window`: decorations/menus nest shallowly).
unsafe fn find_by_title(
    lib: &LibX11,
    dpy: *mut c_void,
    root: c_ulong,
    title: &str,
    depth: u32,
) -> Option<c_ulong> {
    if depth > 6 {
        return None;
    }
    let mut children: *mut c_ulong = std::ptr::null_mut();
    let mut nchildren: c_ulong = 0;
    let ok = (lib.xquery_tree)(
        dpy,
        root,
        &mut std::mem::zeroed(),
        &mut std::mem::zeroed(),
        &mut children,
        &mut nchildren,
    );
    if ok == 0 || children.is_null() {
        return None;
    }
    let mut found = None;
    for &w in std::slice::from_raw_parts(children, nchildren as usize) {
        if window_name(lib, dpy, w).is_some_and(|n| n == title) {
            found = Some(w);
            break;
        }
        if let Some(f) = find_by_title(lib, dpy, w, title, depth + 1) {
            found = Some(f);
            break;
        }
    }
    (lib.xfree)(children as *mut c_void);
    found
}

/// A window's title: `_NET_WM_NAME` (UTF-8 — what miniquad sets) first, then
/// `WM_NAME` (best effort for other toolkits).
unsafe fn window_name(lib: &LibX11, dpy: *mut c_void, win: c_ulong) -> Option<String> {
    for name in ["_NET_WM_NAME", "WM_NAME"] {
        let atom = (lib.xintern_atom)(dpy, name.as_ptr() as *const c_char, 0);
        if atom == 0 {
            continue;
        }
        let mut actual_type: c_ulong = 0;
        let mut actual_format: c_int = 0;
        let mut nitems: c_ulong = 0;
        let mut bytes_after: c_ulong = 0;
        let mut prop: *mut c_void = std::ptr::null_mut();
        // long_offset=0, long_length=1024, delete=False, req_type=Any(0).
        let ok = (lib.xget_window_property)(
            dpy,
            win,
            atom,
            0,
            1024,
            0,
            0,
            &mut actual_type,
            &mut actual_format,
            &mut nitems,
            &mut bytes_after,
            &mut prop,
        );
        if ok != 0 || prop.is_null() || actual_type == 0 || bytes_after != 0 {
            // bytes_after != 0: the title exceeded the requested window —
            // not a real window title; skip.
            if !prop.is_null() {
                (lib.xfree)(prop);
            }
            continue;
        }
        // format 8 ⇒ one byte per item (the string case).
        let s = if actual_format == 8 {
            std::str::from_utf8(std::slice::from_raw_parts(
                prop as *const u8,
                nitems as usize,
            ))
            .map(|s| s.to_string())
            .ok()
        } else {
            None
        };
        (lib.xfree)(prop);
        if s.is_some() {
            return s;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// libX11 resolution is process-global and idempotent; on any X11 host
    /// (the CI runner included) it must resolve, and the failure path must
    /// be a clean `None` rather than a panic.
    #[test]
    fn libx11_resolves_or_reports_none() {
        let lib = libx11();
        // Headless CI without libX11 installed: None is the honest answer.
        // Any desktop host: the pointers are live.
        if let Some(lib) = lib {
            assert!(!lib.lib.is_null());
        }
    }
}
