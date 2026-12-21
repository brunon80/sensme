//! Validation-only helper: report the GL strings of the *live* miniquad
//! context (vendor, renderer, version, GLSL version) so the WSL2
//! validation baseline records the actual backend and driver instead of
//! assumptions.
//!
//! miniquad loads GL functions dynamically (dlopen/dlsym — see
//! `miniquad::native::module`), so the PoC binary does not link libGL at
//! build time. We resolve `glGetString` the same way at runtime: dlopen
//! the already-loaded `libGL.so.1` and look the symbol up. No new crate
//! dependency is introduced.
//!
//! Note (miniquad `native/gl.rs` comment): `glGetString` only returns
//! meaningful data after the first swap-buffer, so callers must render at
//! least one frame first.

/// GL string enums (stable GL constants).
///
/// Phase 5 correction: these two were transposed in Phases 3–4
/// (`0x1F00` is `GL_VENDOR`, `0x1F01` is `GL_RENDERER`), so the quoted
/// `gl.vendor` / `gl.renderer` lines in those reports were swapped. The
/// conclusions were unaffected — the renderer string named the software
/// rasterizer either way — but the labels were wrong.
const GL_VENDOR: u32 = 0x1F00;
const GL_RENDERER: u32 = 0x1F01;
const GL_VERSION: u32 = 0x1F02;
const GL_SHADING_LANGUAGE_VERSION: u32 = 0x8B8C;

type GlGetString = unsafe extern "C" fn(u32) -> *const i8;

/// Resolve `glGetString` from the process's loaded GL library.
/// Returns `None` on platforms where this path does not apply (WASM) or
/// when the symbol cannot be resolved.
fn resolve_gl_get_string() -> Option<GlGetString> {
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
    #[cfg(all(not(target_arch = "wasm32"), unix))]
    {
        use std::ffi::c_void;
        const RTLD_LAZY: i32 = 0x1;
        // libGL.so.1 is already loaded in-process by miniquad on Linux;
        // dlopen returns the existing handle.
        for lib in ["libGL.so.1", "libGL.so"] {
            let cname = std::ffi::CString::new(lib).ok()?;
            let handle = unsafe { libc::dlopen(cname.as_ptr(), RTLD_LAZY) };
            if handle.is_null() {
                continue;
            }
            let sym = unsafe { libc::dlsym(handle, c"glGetString".as_ptr()) };
            if !sym.is_null() {
                return Some(unsafe { std::mem::transmute::<*mut c_void, GlGetString>(sym) });
            }
        }
        None
    }
    #[cfg(all(not(target_arch = "wasm32"), windows))]
    {
        use std::ffi::c_void;
        // miniquad's Windows backend loads GL the same way (it calls
        // LoadLibraryExW/GetProcAddress on `opengl32.dll`), so the module
        // is already loaded in-process and GetModuleHandleW returns its
        // handle. kernel32 is linked by std, so declaring these three
        // entry points needs no new dependency.
        extern "system" {
            fn GetModuleHandleW(lpmodulename: *const u16) -> *mut c_void;
            fn LoadLibraryExW(
                lplibfilename: *const u16,
                hfile: *mut c_void,
                dwflags: u32,
            ) -> *mut c_void;
            fn GetProcAddress(hmodule: *mut c_void, lpprocname: *const i8) -> *mut c_void;
        }
        let wname: Vec<u16> = "opengl32.dll"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe { GetModuleHandleW(wname.as_ptr()) };
        let handle = if handle.is_null() {
            unsafe { LoadLibraryExW(wname.as_ptr(), std::ptr::null_mut(), 0) }
        } else {
            handle
        };
        if handle.is_null() {
            return None;
        }
        let sym = unsafe { GetProcAddress(handle, c"glGetString".as_ptr()) };
        if sym.is_null() {
            return None;
        }
        Some(unsafe { std::mem::transmute::<*mut c_void, GlGetString>(sym) })
    }
}

fn gl_string(get: GlGetString, name: u32) -> String {
    let ptr = unsafe { get(name) };
    if ptr.is_null() {
        return "(null)".to_string();
    }
    unsafe { std::ffi::CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

/// Print the live context's GL strings to stderr. Call after at least one
/// rendered frame.
pub fn print_gl_strings() {
    match resolve_gl_get_string() {
        Some(get) => {
            eprintln!("gl.vendor  = {}", gl_string(get, GL_VENDOR));
            eprintln!("gl.renderer = {}", gl_string(get, GL_RENDERER));
            eprintln!("gl.version  = {}", gl_string(get, GL_VERSION));
            eprintln!(
                "gl.glsl     = {}",
                gl_string(get, GL_SHADING_LANGUAGE_VERSION)
            );
        }
        None => eprintln!("glinfo: glGetString not resolvable on this target"),
    }
}
