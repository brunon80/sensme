#!/usr/bin/env python3
"""Runtime input validation for the Macroquad PoC (Phase 3 §2, updated
Phase 8).

Drives the real miniquad/X11 event loop of the interactive binary with
synthetic X events (XSendEvent): channel-screen boot, Enter into
Now-Playing, keyboard navigation (Right/Enter/Esc), the snapshot key
(S), mouse clicks on card rects, and the Phase 8 furniture seam
(Space pause, F favourite, idle caption collapse, chip clicks). Reads
back the snapshot.json the app writes and the "np ..." seam lines the
app logs to stderr, asserting the scene state matches.

Phase 9: the app now runs on the real engine. The probe boots it with a
scratch music dir (six long synthetic fixtures built from
`fixtures/formats/tone.mp3`, never the user's library) and a scratch
data dir, navigates to a channel the classifier actually populated
(parsed from the `counts [...]` seam), and drives the same semantics on
real queue data. Transport checks require an audio-capable build
(default features) on a host with an output device — without one the
app honestly refuses playback and those checks fail.

Usage: python3 tools/x_input_probe.py <display> <poc-dir> <exe> [music-dir]
  e.g. python3 tools/x_input_probe.py :0 . target/release/sensme-poc
       (or start `Xvfb :99 -ac -screen 0 640x360x24` and pass :99)

Requires libX11 (present wherever the PoC builds). Prints one OK/FAIL per
step and a final RESULT: PASS/FAIL. Note: miniquad sets only
`_NET_WM_NAME` (not WM_NAME), and XButtonEvent's `button` shares the X
union slot with `keycode` — both handled here.
"""
import ctypes
import json
import os
import subprocess
import sys
import time

x11 = ctypes.CDLL("libX11.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XDefaultScreen.argtypes = [ctypes.c_void_p]
x11.XDefaultScreen.restype = ctypes.c_int
x11.XRootWindow.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XRootWindow.restype = ctypes.c_ulong
x11.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XKeysymToKeycode.restype = ctypes.c_int
x11.XDestroySubwindows.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XQueryTree.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong,
    ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)), ctypes.POINTER(ctypes.c_ulong),
]
x11.XFetchName.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_char_p)]
x11.XFetchName.restype = ctypes.c_int

class XTextProperty(ctypes.Structure):
    _fields_ = [("value", ctypes.POINTER(ctypes.c_ubyte)), ("encoding", ctypes.c_ulong),
                ("format", ctypes.c_int), ("nitems", ctypes.c_ulong)]

x11.XGetTextProperty.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(XTextProperty), ctypes.c_ulong]
x11.XGetTextProperty.restype = ctypes.c_int
x11.XGetWindowAttributes.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_void_p]
x11.XSendEvent.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_ulong, ctypes.c_void_p]
x11.XWarpPointer.argtypes = [ctypes.c_void_p] + [ctypes.c_ulong] * 2 + [ctypes.c_int] * 4 + [ctypes.c_uint] * 2

KeyPress, KeyRelease = 2, 3
ButtonPress, ButtonRelease = 4, 5
KeyPressMask = 1 << 1
ButtonPressMask = 1 << 2
StructureNotifyMask = 1 << 2

class XKeyEvent(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int), ("serial", ctypes.c_ulong), ("send_event", ctypes.c_int),
        ("display", ctypes.c_void_p), ("window", ctypes.c_ulong), ("root", ctypes.c_ulong),
        ("subwindow", ctypes.c_ulong), ("time", ctypes.c_ulong),
        ("x", ctypes.c_int), ("y", ctypes.c_int), ("x_root", ctypes.c_int), ("y_root", ctypes.c_int),
        ("state", ctypes.c_uint), ("keycode", ctypes.c_uint), ("same_screen", ctypes.c_int),
    ]

class XButtonEvent(XKeyEvent):
    pass

KEYSYMS = {
    "Right": 0xFF53, "Left": 0xFF51, "Up": 0xFF52, "Down": 0xFF54,
    "Return": 0xFF0D, "Escape": 0xFF1B, "s": 0x0073, "space": 0x0020,
    "f": 0x0066,
}

def window_name(dpy, w):
    """miniquad sets _NET_WM_NAME (not WM_NAME); read both."""
    x11.XInternAtom.restype = ctypes.c_ulong
    x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
    for atom_name in (b"_NET_WM_NAME", b"WM_NAME"):
        atom = x11.XInternAtom(dpy, atom_name, 0)
        tp = XTextProperty()
        if x11.XGetTextProperty(dpy, w, ctypes.byref(tp), atom) and tp.value:
            n = tp.nitems if tp.format == 8 else 0
            raw = ctypes.string_at(tp.value, n)
            s = raw.decode(errors="replace")
            if s:
                return s
    return ""

def find_window(dpy, root, needle, depth=0):
    if depth > 6:
        return None
    children = ctypes.POINTER(ctypes.c_ulong)()
    n = ctypes.c_ulong()
    if not x11.XQueryTree(dpy, root, ctypes.byref(ctypes.c_ulong()),
                          ctypes.byref(ctypes.c_ulong()), ctypes.byref(children), ctypes.byref(n)):
        return None
    for i in range(n.value):
        w = children[i]
        if needle in window_name(dpy, w):
            return w
        found = find_window(dpy, w, needle, depth + 1)
        if found:
            return found
    return None

def send_key(dpy, win, root, keysym):
    kc = x11.XKeysymToKeycode(dpy, keysym)
    if kc == 0:
        raise SystemExit(f"no keycode for keysym {keysym:#x}")
    for typ in (KeyPress, KeyRelease):
        ev = XKeyEvent()
        ev.type = typ
        ev.window = win
        ev.root = root
        ev.keycode = kc
        ev.same_screen = 1
        x11.XSendEvent(dpy, win, 0, KeyPressMask, ctypes.byref(ev))
    x11.XSync(dpy, 0)

def send_click(dpy, win, root, x, y):
    for typ in (ButtonPress, ButtonRelease):
        ev = XButtonEvent()
        ev.type = typ
        ev.window = win
        ev.root = root
        ev.x = x
        ev.y = y
        # XButtonEvent's `button` shares the X union slot with `keycode`.
        ev.keycode = 1  # Button1
        ev.state = 1 if typ == ButtonPress else 0
        ev.same_screen = 1
        x11.XSendEvent(dpy, win, 0, ButtonPressMask, ctypes.byref(ev))
    x11.XSync(dpy, 0)

def read_snapshot(poc_dir):
    p = os.path.join(poc_dir, "snapshot.json")
    with open(p) as f:
        return json.load(f)

def read_np_seam(log_path):
    """Last 'np playing=... favourite=... caption=... track=[...] chips=[...] rects=[...]' line."""
    last = None
    with open(log_path, errors="replace") as f:
        for line in f:
            if line.startswith("np "):
                last = line.strip()
    if not last:
        return None
    import re
    m = re.match(
        r"np playing=(\S+) favourite=(\S+) caption=(\S+) track=\[(.*?)\] chips=\[(.*)\] rects=\[(.*)\]",
        last,
    )
    if not m:
        return None
    chips = [c.strip() for c in m.group(5).split(";")] if m.group(5) else []
    rects = [
        tuple(float(v) for v in r.strip().split(","))
        for r in m.group(6).split(";")
    ] if m.group(6) else []
    return {
        "playing": m.group(1) == "true",
        "favourite": m.group(2) == "true",
        "caption": m.group(3),
        "track": m.group(4),
        "chips": chips,
        "rects": rects,
    }

def read_counts_seam(log_path):
    """Last 'counts [entry=n;...]' line → dict entry→n (Phase 9 seam)."""
    last = None
    with open(log_path, errors="replace") as f:
        for line in f:
            if line.startswith("counts ["):
                last = line.strip()
    if not last:
        return None
    body = last[len("counts ["):-1]
    out = {}
    for part in body.split(";"):
        part = part.strip()
        if "=" in part:
            k, v = part.split("=", 1)
            out[k.strip()] = int(v)
    return out

def read_fit(log_path):
    """Last 'viewport fit x=.. y=.. w=.. h=..' line (letterbox mapping)."""
    last = None
    with open(log_path, errors="replace") as f:
        for line in f:
            if line.startswith("viewport fit "):
                last = line.strip()
    if not last:
        return (0.0, 0.0, 480.0, 272.0)
    vals = {}
    for part in last[len("viewport fit "):].split():
        k, v = part.split("=", 1)
        vals[k] = float(v)
    return (vals["x"], vals["y"], vals["w"], vals["h"])

def logical_to_window(fit, lx, ly):
    """Logical 480x272 px -> window px through the letterbox fit."""
    fx, fy, fw, fh = fit
    return (int(fx + lx * fw / 480.0), int(fy + ly * fh / 272.0))

def make_scratch_music(poc_dir):
    """Six long synthetic fixtures: 60 s 44.1 kHz 16-bit mono WAVs (a
    440 Hz tone with slow amplitude wobble, like the repo tone fixture).
    Long enough that no track ends mid-probe; synthetic, never the
    user's library."""
    import math
    import shutil
    import struct
    music = os.path.join(os.environ.get("TMPDIR", "/tmp"), "mw-poc-probe-music")
    shutil.rmtree(music, ignore_errors=True)
    os.makedirs(music)
    rate, secs = 44100, 60
    n = rate * secs
    pcm = bytearray()
    for i in range(n):
        t = i / rate
        amp = 0.25 + 0.15 * math.sin(2 * math.pi * 0.13 * t)
        v = int(32767 * amp * math.sin(2 * math.pi * 440.0 * t))
        pcm += struct.pack("<h", v)
    pcm = bytes(pcm)
    data_len = len(pcm)
    header = b"RIFF" + struct.pack("<I", 36 + data_len) + b"WAVEfmt " + \
        struct.pack("<IHHIIHH", 16, 1, 1, rate, rate * 2, 2, 16) + \
        b"data" + struct.pack("<I", data_len)
    for i in range(1, 7):
        with open(os.path.join(music, f"t{i}.wav"), "wb") as f:
            f.write(header + pcm)
    return music

def main():
    display, poc_dir, exe = sys.argv[1], sys.argv[2], sys.argv[3]
    music = sys.argv[4] if len(sys.argv) > 4 else make_scratch_music(poc_dir)
    data_dir = os.path.join(os.environ.get("TMPDIR", "/tmp"), "mw-poc-probe-data")
    import shutil
    shutil.rmtree(data_dir, ignore_errors=True)
    os.makedirs(data_dir)
    snap_path = os.path.join(poc_dir, "snapshot.json")
    log_path = os.path.join(poc_dir, "probe_stderr.log")
    for p in (snap_path, log_path):
        if os.path.exists(p):
            os.remove(p)
    proc = subprocess.Popen(
        [exe, "--music", music], cwd=poc_dir,
        env={**os.environ, "DISPLAY": display, "MOODWAVE_DATA_DIR": data_dir},
        stdout=subprocess.DEVNULL,
        stderr=open(log_path, "w"),
    )
    try:
        dpy = x11.XOpenDisplay(display.encode())
        if not dpy:
            raise SystemExit("cannot open display")
        scr = x11.XDefaultScreen(dpy)
        root = x11.XRootWindow(dpy, scr)
        win = None
        for _ in range(100):
            win = find_window(dpy, root, "SensMe")
            if win:
                break
            time.sleep(0.1)
        if not win:
            raise SystemExit("FAIL: app window not found")
        time.sleep(1.0)  # let the scene settle

        results = []
        def step(keys, expect, label):
            for k in keys:
                send_key(dpy, win, root, KEYSYMS[k])
                time.sleep(0.7 if k in ("Right", "Left", "Return", "Escape") else 0.2)
            send_key(dpy, win, root, KEYSYMS["s"])
            time.sleep(0.4)
            snap = read_snapshot(poc_dir)
            ok = all(snap.get(k) == v for k, v in expect.items())
            results.append((label, ok, {k: snap.get(k) for k in expect}))

        def nstep(keys, label, pred):
            """Phase 8: drive keys, read the np seam, assert with pred."""
            for k in keys:
                send_key(dpy, win, root, KEYSYMS[k])
                time.sleep(0.2)
            send_key(dpy, win, root, KEYSYMS["s"])
            time.sleep(0.4)
            seam = read_np_seam(log_path)
            ok = seam is not None and pred(seam)
            results.append((label, ok, seam and
                            {k: seam[k] for k in ("playing", "favourite", "caption")}))

        # Web-parity boot (App.tsx): the app boots on the boot screen and
        # lands on now-playing (or empty) once the engine has loaded the
        # scratch library; the grid is reached with Esc/Change Channels.
        # The counts seam prints on EVERY screen, so it bootstraps the
        # wait; the card snapshot file may not exist yet on boot/NP.
        def snap_or_none():
            try:
                return read_snapshot(poc_dir)
            except (FileNotFoundError, ValueError):
                return {}

        counts = None
        target = None
        target_row = None
        for _ in range(120):  # scan + analyze of six fixtures is seconds
            send_key(dpy, win, root, KEYSYMS["s"])
            time.sleep(0.3)
            counts = read_counts_seam(log_path)
            if counts and any(v > 0 for k, v in counts.items()
                              if k not in ("shuffle_all", "new_additions", "favorite")):
                snap = snap_or_none()
                if "tiles" not in snap:
                    # Landed on now-playing (web auto-land) — or still on
                    # the boot screen: Esc reaches the grid we navigate.
                    send_key(dpy, win, root, KEYSYMS["Escape"])
                    time.sleep(0.6)
                    send_key(dpy, win, root, KEYSYMS["s"])
                    time.sleep(0.3)
                    snap = snap_or_none()
                utility = {"shuffle_all", "new_additions", "favorite"}
                populated = {k for k, v in counts.items()
                             if v >= 2 and k not in utility}
                # The snapshot carries only the visible carousel window, so
                # a populated channel may be off-screen: clamp to the left
                # end and walk Right until the selection is populated.
                if not any(t["entry"] in populated for t in snap.get("tiles", [])):
                    for _ in range(10):
                        send_key(dpy, win, root, KEYSYMS["Left"])
                        time.sleep(0.12)
                    for _ in range(16):
                        send_key(dpy, win, root, KEYSYMS["s"])
                        time.sleep(0.3)
                        snap = read_snapshot(poc_dir)
                        if snap.get("selectedEntry") in populated or \
                           any(t["entry"] in populated and t["selected"]
                               for t in snap.get("tiles", [])):
                            break
                        send_key(dpy, win, root, KEYSYMS["Right"])
                        time.sleep(0.25)
                # The walk leaves the populated tile selected; accept either
                # state (the next phase re-clamps and re-navigates anyway).
                tile = next((t for t in snap.get("tiles", [])
                             if t["entry"] in populated), None)
                if tile:
                    target = tile["name"]
                    target_row = tile["row"]
                    break
        results.append(("engine populated a channel (counts seam)",
                        target is not None, {"counts": counts}))
        if target is None:
            print("runtime input validation:")
            for label, ok, got in results:
                print(f"  [{'OK' if ok else 'FAIL'}] {label}: {got}")
            print("RESULT: FAIL")
            proc.terminate(); proc.wait(timeout=5)
            return

        # Navigate the two-row grid: move to the target's row (Up = top,
        # Down = bottom), clamp to the left end, then step Right until the
        # selection is the populated channel (move_col clamps, no wrap).
        send_key(dpy, win, root, KEYSYMS["Up" if target_row == 1 else "Down"])
        time.sleep(0.25)
        for _ in range(8):
            send_key(dpy, win, root, KEYSYMS["Left"])
            time.sleep(0.15)
        reached = False
        for _ in range(14):
            send_key(dpy, win, root, KEYSYMS["s"])
            time.sleep(0.3)
            snap = read_snapshot(poc_dir)
            if snap.get("selectedEntry") == target:
                reached = True
                break
            send_key(dpy, win, root, KEYSYMS["Right"])
            time.sleep(0.25)
        results.append((f"navigated to populated channel {target}", reached,
                        {"selectedEntry": snap.get("selectedEntry")}))

        step(["Return"], {"pos": 0, "pending": None}, "Enter reaches Now-Playing")
        step(["Right"], {"pos": 0, "pending": 1}, "Right stages pending=1")
        step(["Return"], {"pos": 1, "pending": None}, "Enter confirms pos=1")
        step(["Left"], {"pos": 1, "pending": 0}, "Left stages pending=0")
        step(["Escape"], {"pos": 1, "pending": None}, "Esc cancels")

        # Mouse: click the k=+1 card (rect center from the live snapshot,
        # mapped through the letterbox fit — Phase 6: logical px != window px).
        fit = read_fit(log_path)
        snap = read_snapshot(poc_dir)
        card = next((c for c in snap["cards"] if c["k"] == 1), None)
        if card is None:
            results.append(("click k=+1", False, {"cards": [c["k"] for c in snap["cards"]]}))
        else:
            cx, cy = logical_to_window(fit,
                                       card["rect"]["x"] + card["rect"]["w"] / 2,
                                       card["rect"]["y"] + card["rect"]["h"] / 2)
            send_click(dpy, win, root, cx, cy)
            time.sleep(0.3)
            send_key(dpy, win, root, KEYSYMS["s"])
            time.sleep(0.4)
            snap = read_snapshot(poc_dir)
            ok = snap.get("pending") == card["queueIdx"]
            results.append((f"click k=+1 (queueIdx {card['queueIdx']})", ok,
                            {"pending": snap.get("pending")}))

        # Second click on the same card confirms. The chain re-roots when a
        # candidate is staged, so re-read the live rect of the pending card
        # rather than reusing the previous coordinates.
        snap = read_snapshot(poc_dir)
        pend = snap.get("pending")
        card2 = next((c for c in snap["cards"] if c["queueIdx"] == pend), None) if pend is not None else None
        if card2 is None:
            results.append(("click pending card again confirms", False,
                            {"pending": pend, "cards": [c["queueIdx"] for c in snap["cards"]]}))
        else:
            cx2, cy2 = logical_to_window(fit,
                                         card2["rect"]["x"] + card2["rect"]["w"] / 2,
                                         card2["rect"]["y"] + card2["rect"]["h"] / 2)
            send_click(dpy, win, root, cx2, cy2)
            time.sleep(0.7)
            send_key(dpy, win, root, KEYSYMS["s"])
            time.sleep(0.4)
            snap = read_snapshot(poc_dir)
            ok = snap.get("pos") == pend and snap.get("pending") is None
            results.append((f"click pending card again confirms (queueIdx {pend})", ok,
                            {"pos": snap.get("pos"), "pending": snap.get("pending")}))

        # ---- Phase 8: now-playing furniture --------------------------
        # Web parity (controls.ts captionsFor("nowplaying", desktop)): the
        # row is the seven-chip desktop set and never idle-collapses.
        nstep([], "NP entry: playing, not fav, seven desktop chips",
              lambda s: s["playing"] and not s["favourite"]
              and s["caption"] == "full" and len(s["chips"]) == 7
              and "Esc Change Channels" in s["chips"][0]
              and any("Space Pause" in c for c in s["chips"])
              and any("← Prev" in c for c in s["chips"])
              and any("→ Next" in c for c in s["chips"])
              and any("F Favourite" in c for c in s["chips"])
              and any("C Add Music" in c for c in s["chips"])
              and any("O Options" in c for c in s["chips"]))
        nstep(["space"], "Space pauses (Play label)",
              lambda s: not s["playing"] and any("Space Play" in c for c in s["chips"]))
        nstep(["space"], "Space resumes (Pause label)",
              lambda s: s["playing"] and any("Space Pause" in c for c in s["chips"]))
        nstep(["f"], "F favourites (Unfavourite label)",
              lambda s: s["favourite"] and any("F Unfavourite" in c for c in s["chips"]))
        nstep(["f"], "F unfavourites (Favourite label returns)",
              lambda s: not s["favourite"]
              and any("F Favourite" in c for c in s["chips"])
              and not any("Unfavourite" in c for c in s["chips"]))
        # Web parity: the caption row has no idle-collapse state (the web
        # shell keeps captionsFor("nowplaying") always). S is passive.
        time.sleep(2.3)
        nstep([], "idle keeps the full caption row (web parity)",
              lambda s: s["caption"] == "full" and len(s["chips"]) == 7)
        nstep(["space"], "action keeps the full caption row",
              lambda s: s["caption"] == "full" and len(s["chips"]) == 7)
        nstep(["space"], "resume playing", lambda s: s["playing"])

        # Chip clicks (logical px mapped through the letterbox fit).
        seam = read_np_seam(log_path)
        if seam and len(seam["rects"]) >= 2:
            x, y, w, h = seam["rects"][1]  # [Space] chip
            cx, cy = logical_to_window(fit, x + w / 2, y + h / 2)
            send_click(dpy, win, root, cx, cy)
            time.sleep(0.3)
            nstep([], "Space chip click pauses", lambda s: not s["playing"])
            nstep(["space"], "resume after chip click", lambda s: s["playing"])
            seam = read_np_seam(log_path)
            x, y, w, h = seam["rects"][0]  # [Esc] chip
            cx, cy = logical_to_window(fit, x + w / 2, y + h / 2)
            send_click(dpy, win, root, cx, cy)
            time.sleep(0.9)
            step([], {"screen": "channels"}, "Esc chip click returns to channels")
        else:
            results.append(("Space chip click pauses", False, {"seam": seam}))
            results.append(("Esc chip click returns to channels", False, {}))

        print("runtime input validation:")
        for label, ok, got in results:
            print(f"  [{'OK' if ok else 'FAIL'}] {label}: {got}")
        if all(ok for _, ok, _ in results):
            print("RESULT: PASS")
        else:
            print("RESULT: FAIL")
    finally:
        proc.terminate()
        proc.wait(timeout=5)

if __name__ == "__main__":
    main()
