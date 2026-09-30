#!/usr/bin/env python3
"""Drive screen crossings on this Mac to time handoffs (macOS only).

Moves the real pointer through the daemon's event tap — out across one edge
of the desktop onto the machine arranged there, a pause there, then back — so
the daemons log their timing marks (daemon/src/timing.rs). Merge the logs
afterwards with scripts/handoff-timeline.mjs.

    python3 scripts/handoff-bench.py --edge bottom --at 1200 --rounds 5
    python3 scripts/handoff-bench.py --edge right --at 540 --clipboard-mb 25

--at is the coordinate along that edge (x for top/bottom, y for left/right),
in this Mac's desktop points; pick it inside the neighbour's span.

With --clipboard-mb, each round first copies N MB of fresh text (so no echo
filter can skip it), waits --copy-lead seconds for the daemon to pick it up and
start sending, then crosses — the "copied something big, moved straight to the
other screen" case. The pointer and the clipboard are really used: keep hands
off the mouse, and the clipboard is restored to its prior *text* at the end.

Needs Accessibility for the terminal running it (to post mouse events).
"""
import argparse
import ctypes
import ctypes.util
import os
import subprocess
import sys
import time

cg = ctypes.CDLL(ctypes.util.find_library("CoreGraphics"))


class CGPoint(ctypes.Structure):
    _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double)]


class CGSize(ctypes.Structure):
    _fields_ = [("width", ctypes.c_double), ("height", ctypes.c_double)]


class CGRect(ctypes.Structure):
    _fields_ = [("origin", CGPoint), ("size", CGSize)]


cg.CGEventCreateMouseEvent.restype = ctypes.c_void_p
cg.CGEventCreateMouseEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint32, CGPoint, ctypes.c_uint32]
cg.CGEventSetIntegerValueField.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_int64]
cg.CGEventPost.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
cg.CFRelease = ctypes.CDLL(ctypes.util.find_library("CoreFoundation")).CFRelease
cg.CFRelease.argtypes = [ctypes.c_void_p]
cg.CGWarpMouseCursorPosition.argtypes = [CGPoint]
cg.CGGetActiveDisplayList.argtypes = [ctypes.c_uint32, ctypes.POINTER(ctypes.c_uint32), ctypes.POINTER(ctypes.c_uint32)]
cg.CGDisplayBounds.restype = CGRect
cg.CGDisplayBounds.argtypes = [ctypes.c_uint32]

MOUSE_MOVED = 5
DELTA_X, DELTA_Y = 4, 5  # kCGMouseEventDeltaX/Y — the daemon drops zero-delta moves
HID_TAP = 0


def desktop_bounds():
    """(left, top, right, bottom) of the union of all displays."""
    ids = (ctypes.c_uint32 * 16)()
    n = ctypes.c_uint32()
    cg.CGGetActiveDisplayList(16, ids, ctypes.byref(n))
    rects = [cg.CGDisplayBounds(ids[i]) for i in range(n.value)]
    return (min(r.origin.x for r in rects), min(r.origin.y for r in rects),
            max(r.origin.x + r.size.width for r in rects),
            max(r.origin.y + r.size.height for r in rects))


def move(x, y, dx, dy):
    ev = cg.CGEventCreateMouseEvent(None, MOUSE_MOVED, CGPoint(x, y), 0)
    cg.CGEventSetIntegerValueField(ev, DELTA_X, dx)
    cg.CGEventSetIntegerValueField(ev, DELTA_Y, dy)
    cg.CGEventPost(HID_TAP, ev)
    cg.CFRelease(ev)


def stroke(x, y, dx, dy, steps, interval):
    for _ in range(steps):
        x += dx
        y += dy
        move(x, y, dx, dy)
        time.sleep(interval)


def copy_text(mb):
    # Fresh random text each round: base64 of urandom, in lines.
    raw = os.urandom(int(mb * 1024 * 1024 * 3 / 4))
    import base64
    data = base64.encodebytes(raw)
    subprocess.run(["pbcopy"], input=data, check=True)
    return len(data)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--edge", choices=["left", "right", "top", "bottom"], required=True)
    ap.add_argument("--at", type=float, required=True, help="position along the edge")
    ap.add_argument("--rounds", type=int, default=5)
    ap.add_argument("--clipboard-mb", type=float, default=0)
    ap.add_argument("--copy-lead", type=float, default=0.6,
                    help="seconds between copying and crossing")
    ap.add_argument("--dwell", type=float, default=1.0, help="seconds on the other screen")
    args = ap.parse_args()

    saved = subprocess.run(["pbpaste"], capture_output=True).stdout
    left, top, right, bottom = desktop_bounds()
    # Start 60 px inside the edge; unit step points outwards.
    x, y, ux, uy = {
        "right": (right - 60, args.at, 1, 0),
        "left": (left + 59, args.at, -1, 0),
        "bottom": (args.at, bottom - 60, 0, 1),
        "top": (args.at, top + 59, 0, -1),
    }[args.edge]
    print(f"desktop ({left:.0f},{top:.0f})-({right:.0f},{bottom:.0f}); "
          f"crossing the {args.edge} edge from ({x:.0f},{y:.0f})", flush=True)
    try:
        for r in range(1, args.rounds + 1):
            if args.clipboard_mb:
                size = copy_text(args.clipboard_mb)
                print(f"round {r}/{args.rounds}: copied {size / 1e6:.1f} MB", flush=True)
                time.sleep(args.copy_lead)
            else:
                print(f"round {r}/{args.rounds}", flush=True)
            cg.CGWarpMouseCursorPosition(CGPoint(x, y))
            time.sleep(0.3)
            # Out: 20 px steps at ~120 Hz; the edge is 60 px away, the rest lands
            # on the other machine. Back: far enough to cross home again.
            stroke(x, y, 20 * ux, 20 * uy, 25, 0.008)
            time.sleep(args.dwell)
            stroke(x, y, -20 * ux, -20 * uy, 40, 0.008)
            time.sleep(1.5)
    finally:
        subprocess.run(["pbcopy"], input=saved)
        print("clipboard text restored", flush=True)


if __name__ == "__main__":
    if sys.platform != "darwin":
        sys.exit("macOS only")
    main()
