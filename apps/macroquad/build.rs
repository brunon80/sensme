//! Build script: Windows resource embedding (app icon + file metadata).
//!
//! Embeds `installer/app.ico` — the Moodwave web mark, the same artwork as
//! `apps/web/public/icons/icon-512.png` that the web shell ships as its PWA
//! icon — into `sensme-poc.exe`, so the brand mark shows up everywhere
//! Windows picks an icon from: Explorer, the taskbar, the installer's
//! desktop shortcut (which also references the .ico explicitly), and
//! "Apps & Features". Without this the exe would carry the generic Rust
//! feather.
//!
//! `winres` is a build-only dependency, target-gated in Cargo.toml
//! (`[target.'cfg(windows)'.build-dependencies]`), so Linux/macOS hosts never
//! compile or even download it; the `#[cfg(windows)]` gate below matches
//! that (build scripts run on the host). It generates a `.rc` and drives the
//! Windows SDK's `rc.exe` — already present on every MSVC machine — and links
//! nothing into the binary beyond the compiled resource (AGENTS.md §2
//! justification: no new runtime dependency, no C in the analysis path).
//!
//! Cross-compiling Windows from a non-Windows host is not supported here (the
//! resource would be skipped); releases are built on Windows via
//! `installer/build_installer.bat`.

/// Pack a `major.minor.patch` version into the VERSIONINFO u64 layout
/// (win32: each of the four fields is a u16; winres takes the two DWORDs
/// packed big-endian into a u64). `None` for unparseable input — the version
/// fields are then simply omitted.
#[cfg(windows)]
fn version_u64(raw: &str) -> Option<u64> {
    let mut parts = raw.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next()?.parse().ok()?;
    let patch: u64 = parts.next().unwrap_or("0").parse().ok()?;
    Some((major << 48) | (minor << 32) | (patch << 16))
}

#[cfg(windows)]
fn embed_windows_resources() {
    let mut res = winres::WindowsResource::new();
    res.set_icon("installer/app.ico");
    res.set("ProductName", "Moodwave");
    res.set(
        "FileDescription",
        "Moodwave channels shell (PSP-style channel discovery)",
    );
    res.set("OriginalFilename", "sensme-poc.exe");
    res.set("InternalName", "sensme-poc");
    res.set("LegalCopyright", "MIT OR Apache-2.0");
    if let Some(v) = std::env::var("CARGO_PKG_VERSION")
        .ok()
        .as_deref()
        .and_then(version_u64)
    {
        res.set_version_info(winres::VersionInfo::PRODUCTVERSION, v);
        res.set_version_info(winres::VersionInfo::FILEVERSION, v);
    }
    if let Err(e) = res.compile() {
        // Never fail the build over resource metadata, but be loud: the exe
        // would ship without the embedded icon.
        println!(
            "cargo:warning=winres resource compile failed ({e}); exe will lack the embedded icon"
        );
    }
}

#[cfg(not(windows))]
fn embed_windows_resources() {}

fn main() {
    embed_windows_resources();
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=installer/app.ico");
}
