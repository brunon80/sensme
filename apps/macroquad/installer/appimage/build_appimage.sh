#!/usr/bin/env bash
# ============================================================================
# Moodwave Linux AppImage build -- run from anywhere, on Linux (x86-64).
# ============================================================================
# Linux counterpart of build_installer.bat (Windows). Steps:
#
#   1. cargo build --release -p sensme-poc   (workspace target/release/)
#   2. assemble the AppDir at installer/dist/AppDir:
#        usr/bin/sensme-poc             the shell
#        usr/share/moodwave/assets/     runtime assets -- the same explicit
#                                       groups the Windows installer ships
#                                       (bg/, bg_day.png, fonts/; covers/ is
#                                       dev-only, placeholder glyphs are
#                                       include_bytes!-ed, shaders compiled
#                                       in -- see moodwave.iss [Files])
#        usr/lib/                       bundled shared libraries (ldd minus
#                                       the glibc/graphics blacklists below)
#        moodwave.desktop + moodwave.png   desktop entry + icon (the Moodwave
#                                       web mark -- the same source as
#                                       installer/app.ico on Windows)
#        AppRun                         exec shim (the asset-root switch is
#                                       the binary's job, src/main.rs)
#   3. appimagetool (pinned release, cached under installer/appimage/.cache/,
#      sha256-verified) ->
#      installer/dist/Moodwave-<ver>-x86_64.AppImage
#
# Build-time requirements:
#   * rust/cargo (workspace, pinned toolchain)
#   * squashfs-tools (mksquashfs -- appimagetool's payload compressor)
#   * libasound2-dev + libwayland-dev -- build-time link deps of the
#     playback (rodio -> cpal -> ALSA) and folder-picker (rfd -> ashpd ->
#     wayland-sys) stacks; the same set .github/workflows/ci.yml installs
#   * curl or wget -- first run only, to fetch appimagetool
#
# Runtime requirements on the user's machine: a normal desktop Linux
# (X11 or Wayland -- miniquad dlopen()s the system GL/X11 stack at runtime,
# so nothing graphics-related is bundled), FUSE (libfuse2 on newer distros)
# or `--appimage-extract-and-run`. The native folder picker additionally
# wants an XDG portal backend or zenity (honest "no selection" without --
# see apps/macroquad/README.md).
#
# glibc baseline: the artifact runs only on hosts whose glibc is at least
# as new as the build host's. CI builds on ubuntu-24.04 (glibc 2.39); a
# local build on a newer host (e.g. Ubuntu 26.04, glibc 2.43) yields an
# AppImage that will NOT start on older distros -- build on (or via a
# container of) the oldest base you need to support.
# ============================================================================
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# Repo root = four levels up: installer/appimage/ sits under apps/macroquad/
# (build_installer.bat, one level shallower, uses three).
REPO="$(cd "$HERE/../../../.." && pwd)"
# Artifact dir: installer/dist/ -- the same place build_installer.bat puts
# the Windows setup exe (and where release.yml picks the asset up from).
DIST="$(cd "$HERE/.." && pwd)/dist"
APPDIR="$DIST/AppDir"
CACHE="$HERE/.cache"
BIN_NAME="sensme-poc"
APP_NAME="Moodwave"

[ "$(uname -m)" = "x86_64" ] || {
    echo "[appimage] this script packages x86-64 only (got $(uname -m)); aarch64 would need the appimagetool-aarch64 variant" >&2
    exit 1
}

# --- version: apps/macroquad/Cargo.toml -- the single source of truth, so
# --- artifact name / installer / script never drift (same parse as
# --- moodwave.iss's /DMyAppVersion and release.yml's meta step). The
# --- MOODWAVE_APPIMAGE_VERSION env var overrides it for the release
# --- pipeline (dev channel: the run-numbered version, exactly the role
# --- /DMyAppVersion plays for the .iss); a bare local run keeps the
# --- Cargo.toml version.
ver="${MOODWAVE_APPIMAGE_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$REPO/apps/macroquad/Cargo.toml" | head -1)}"
[ -n "$ver" ] || {
    echo "[appimage] could not read version from apps/macroquad/Cargo.toml" >&2
    exit 1
}

# --- tool checks (fail before the cargo build, not after).
command -v mksquashfs >/dev/null 2>&1 || {
    echo "[appimage] mksquashfs not found -- install squashfs-tools" >&2
    exit 1
}
if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fL --retry 3 -o "$1" "$2"; }
elif command -v wget >/dev/null 2>&1; then
    fetch() { wget -q -O "$1" "$2"; }
else
    echo "[appimage] need curl or wget to fetch appimagetool (first run)" >&2
    exit 1
fi

cd "$REPO"

# --- 1. release build (extra args pass through to cargo, like
# --- build_installer.bat's %*).
cargo build --release -p sensme-poc "$@"
bin="$REPO/target/release/$BIN_NAME"
[ -x "$bin" ] || {
    echo "[appimage] build produced no $bin" >&2
    exit 1
}

# --- 2. assemble the AppDir.
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" \
    "$APPDIR/usr/lib" \
    "$APPDIR/usr/share/moodwave/assets" \
    "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/512x512/apps"

cp "$bin" "$APPDIR/usr/bin/$BIN_NAME"

# Runtime assets -- explicit groups only (mirrors moodwave.iss [Files]).
cp -r "$REPO/apps/macroquad/assets/bg" "$APPDIR/usr/share/moodwave/assets/bg"
cp "$REPO/apps/macroquad/assets/bg_day.png" "$APPDIR/usr/share/moodwave/assets/bg_day.png"
cp -r "$REPO/apps/macroquad/assets/fonts" "$APPDIR/usr/share/moodwave/assets/fonts"

# Desktop entry + icon. The icon is the Moodwave web mark
# (apps/web/public/icons/icon-512.png) -- the same source as app.ico;
# root-level copies are the AppImage convention, usr/share copies serve
# extracted runs and manual desktop integration.
cp "$HERE/moodwave.desktop" "$APPDIR/moodwave.desktop"
cp "$HERE/moodwave.desktop" "$APPDIR/usr/share/applications/moodwave.desktop"
cp "$REPO/apps/web/public/icons/icon-512.png" "$APPDIR/moodwave.png"
cp "$REPO/apps/web/public/icons/icon-512.png" \
    "$APPDIR/usr/share/icons/hicolor/512x512/apps/moodwave.png"
cp "$HERE/AppRun" "$APPDIR/AppRun"
chmod +x "$APPDIR/AppRun"

# Bundled libraries: everything ldd resolves outside the blacklists.
# Expected bundle for the current dependency tree (verified via ldd):
#   libasound.so.2           playback (rodio -> cpal -> ALSA; the bundled
#                            copy still loads the system's ALSA config and
#                            pulse/pipewire plugins from /usr/share/alsa)
#   libwayland-client.so.0   the rfd XDG-portal stack (linked at build time
#   libffi.so.8              via ashpd -> wayland-sys) -- bundling keeps the
#                            binary startable on X11-only minimal systems
# Blacklists: the glibc family + vdso + compiler runtimes (never bundle --
# every distro provides them and version-mixing is unsafe) and the whole
# graphics stack (miniquad dlopen()s X11/GL at runtime; bundling
# driver-adjacent GL libraries breaks hardware GL paths -- e.g. NVIDIA).
bundle_lib() {
    case "$(basename "$1")" in
    linux-vdso* | ld-linux* | ld64* | libc.so* | libm.so* | libdl.so* | \
    libpthread.so* | librt.so* | libresolv.so* | libanl.so* | libnsl.so* | \
    libcrypt.so* | libutil.so* | libgcc_s* | libstdc++* | \
    libGL* | libEGL* | libGLESv2* | libOSMesa* | libGLU* | libdrm* | libgbm* | \
    libX11* | libXext* | libXcursor* | libXrandr* | libXi* | libXfixes* | \
    libXrender* | libXinerama* | libXxf86vm* | libwayland-server*)
        return 1
        ;;
    esac
    return 0
}
while read -r line; do
    # ldd line forms: "libfoo.so.1 => /path (0x...)" | "/path (0x...)" | text
    path="$(printf '%s\n' "$line" | sed -n 's/.* => \([^ ]*\).*/\1/p')"
    [ -n "$path" ] || continue
    case "$path" in /*) ;; *) continue ;; esac # static entries, vdso, ld-linux
    if bundle_lib "$path"; then
        # Materialize symlinks: the soname file is what matters at runtime
        # (the AppImage runtime adds $APPDIR/usr/lib to the library path).
        cp -L "$path" "$APPDIR/usr/lib/$(basename "$path")"
        echo "[appimage] bundled $(basename "$path")"
    fi
done < <(ldd "$bin")

# --- 3. appimagetool (pinned release; first run downloads + verifies).
TOOL_VER="1.9.1"
TOOL_SHA="ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0"
TOOL="$CACHE/appimagetool-x86_64.AppImage"
mkdir -p "$CACHE"
if [ ! -f "$TOOL" ] ||
    ! printf '%s  %s\n' "$TOOL_SHA" "$TOOL" | sha256sum --status -c 2>/dev/null; then
    echo "[appimage] fetching appimagetool $TOOL_VER ..."
    fetch "$TOOL.tmp" \
        "https://github.com/AppImage/appimagetool/releases/download/$TOOL_VER/appimagetool-x86_64.AppImage"
    if ! printf '%s  %s\n' "$TOOL_SHA" "$TOOL.tmp" | sha256sum --status -c 2>/dev/null; then
        echo "[appimage] appimagetool checksum mismatch" >&2
        rm -f "$TOOL.tmp"
        exit 1
    fi
    mv "$TOOL.tmp" "$TOOL"
fi
chmod +x "$TOOL"

# appimagetool ships as an AppImage; --appimage-extract-and-run keeps the
# build host FUSE-independent. If a future release ships a plain static
# binary instead, the flag-less fallback takes over.
tool_flags="--appimage-extract-and-run"
if ! "$TOOL" $tool_flags --version >/dev/null 2>&1; then
    tool_flags=""
    "$TOOL" --version >/dev/null 2>&1 || {
        echo "[appimage] appimagetool $TOOL_VER is not runnable on this host" >&2
        exit 1
    }
fi

out="$DIST/$APP_NAME-$ver-x86_64.AppImage"
rm -f "$out"
# shellcheck disable=SC2086  # $tool_flags is word-split by design (may be empty)
"$TOOL" $tool_flags "$APPDIR" "$out"
[ -f "$out" ] || {
    echo "[appimage] appimagetool produced no output" >&2
    exit 1
}
chmod +x "$out"

echo "[appimage] OK: $out ($(du -h "$out" | cut -f1))"