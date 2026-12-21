#!/usr/bin/env bash
# gpu_probe.sh — one-shot GPU/graphics evidence collector (Phase 4).
#
# Answers one question with evidence: is a *hardware* OpenGL renderer
# reachable for the PoC in this environment, and which one?
#
# Usage: bash tools/gpu_probe.sh [path-to-sensme-poc-binary]
#
# Reads only; changes nothing. Exit code 0 always (it reports, it does
# not gate). The last line is the verdict:
#   HARDWARE GL: <renderer>   — a non-software renderer was selected
#   SOFTWARE GL ONLY          — llvmpipe/swrast only
#   NO GL DRIVER              — no EGL/GL driver could be created at all
set -u

POC="${1:-target/release/sensme-poc}"
PROBE="${TMPDIR:-/tmp/opencode}/egl_probe"

echo "=== 1. GPU visibility (compute) ==="
if command -v nvidia-smi >/dev/null 2>&1; then
    nvidia-smi --query-gpu=name,driver_version,memory.total --format=csv 2>/dev/null | head -3
else
    echo "nvidia-smi: not present"
fi

echo
echo "=== 2. WSL / WSLg versions ==="
wslinfo --version 2>/dev/null || echo "wslinfo: n/a"
[ -r /mnt/wslg/versions.txt ] && head -3 /mnt/wslg/versions.txt

echo
echo "=== 3. GPU device nodes ==="
ls -l /dev/dxg 2>/dev/null || echo "/dev/dxg: absent"
for n in /sys/class/drm/card* /sys/class/drm/renderD*; do
    [ -d "$n" ] || continue
    printf '%s -> driver=%s\n' "$(basename "$n")" "$(cat "$n/device/uevent" 2>/dev/null | sed -n 's/^DRIVER=//p')"
done
echo "dxgkrnl module: $(ls /sys/module 2>/dev/null | grep -c dxgkrnl)"
echo "vmbus GPU channel bound to dxgkrnl: $(ls -d /sys/bus/vmbus/drivers/dxgkrnl/* 2>/dev/null | wc -l)"

echo
echo "=== 4. X11 GL extensions on DISPLAY=${DISPLAY:-unset} ==="
python3 - "$DISPLAY" <<'PY' 2>/dev/null || echo "python3/libX11 unavailable"
import ctypes, sys
x = ctypes.CDLL("libX11.so.6")
x.XOpenDisplay.restype = ctypes.c_void_p
x.XOpenDisplay.argtypes = [ctypes.c_char_p]
x.XQueryExtension.argtypes = [ctypes.c_void_p, ctypes.c_char_p,
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int)]
dpy = x.XOpenDisplay((sys.argv[1] or "").encode() or None)
if not dpy:
    print("cannot open display"); raise SystemExit
for name in (b"GLX", b"DRI2", b"DRI3"):
    op = ev = er = ctypes.c_int()
    print(f"  {name.decode()}: {bool(x.XQueryExtension(dpy, name, ctypes.byref(op), ctypes.byref(ev), ctypes.byref(er)))}")
PY

echo
echo "=== 5. EGL driver selection (the decisive test) ==="
if ! cc "$(dirname "$0")/egl_probe.c" -ldl -o "$PROBE"; then
    echo "  could not build egl_probe (see errors above)"
elif [ -x "$PROBE" ]; then
    for p in surfaceless wayland x11; do
        "$PROBE" "$p" 2>&1 | grep -vE "^libEGL (warning|debug):" | sed 's/^/  /'
    done
else
    echo "  could not build egl_probe"
fi

echo
echo "=== 6. PoC's own GL strings ($POC --glinfo) ==="
if [ -x "$POC" ]; then
    xvfb-run -a -s "-screen 0 640x360x24" "$POC" --glinfo 2>&1 | grep "^gl\." | sed 's/^/  /'
else
    echo "  binary not found (build with: cargo build --release)"
fi

echo
echo "=== verdict ==="
renderers=$( { "$PROBE" surfaceless 2>/dev/null; "$PROBE" wayland 2>/dev/null; "$PROBE" x11 2>/dev/null; } | sed -n 's/.*gl\.renderer = //p' )
if echo "$renderers" | grep -qiE "d3d12|nvidia|llvmpipe" && echo "$renderers" | grep -qiE "d3d12|nvidia"; then
    echo "HARDWARE GL: $(echo "$renderers" | grep -iE "d3d12|nvidia" | head -1)"
elif echo "$renderers" | grep -qiE "llvmpipe|swrast|softpipe"; then
    echo "SOFTWARE GL ONLY"
else
    echo "NO GL DRIVER"
fi
