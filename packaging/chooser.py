"""Private GTK portal driver for portal-check.sh, using an isolated clipboard."""
import ctypes as c
import os
from pathlib import Path
import time

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gtk

paths = Path(os.environ["CHEAT_STAR_TEST_CHOOSER"])
if paths.parent != Path(os.environ["HOME"]) or paths.parents[2] != Path.cwd() / "target":
    raise SystemExit("Use packaging/portal-check.sh on its isolated display")
if not paths.parents[1].name.startswith("chooser.") or "xvfb-run." not in os.environ.get("XAUTHORITY", ""):
    raise SystemExit("Private Xvfb display required")
x = c.CDLL("libX11.so.6")
test = c.CDLL("libXtst.so.6")
x.XOpenDisplay.restype = c.c_void_p
display = c.c_void_p(x.XOpenDisplay(None))
if not display:
    raise SystemExit("Xvfb did not start")


def key(name, ctrl=False):
    code = x.XKeysymToKeycode(display, x.XStringToKeysym(name.encode()))
    control = x.XKeysymToKeycode(display, x.XStringToKeysym(b"Control_L"))
    if ctrl:
        test.XTestFakeKeyEvent(display, control, 1, 0)
    test.XTestFakeKeyEvent(display, code, 1, 0)
    test.XTestFakeKeyEvent(display, code, 0, 0)
    if ctrl:
        test.XTestFakeKeyEvent(display, control, 0, 0)
    x.XFlush(display)


def pump(seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        while Gtk.events_pending():
            Gtk.main_iteration_do(False)
        time.sleep(.01)


clip = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
while not paths.exists():
    pump(.05)
last = None
for name in [None, "input.CT", "copy.CT", "copy.CT", "recovered.CT"]:
    while True:
        pump(.05)
        window = Gdk.Screen.get_default().get_active_window()
        if not window or window.get_xid() == last:
            continue
        last = window.get_xid()
        title = c.c_char_p()
        x.XFetchName(display, c.c_ulong(last), c.byref(title))
        if title.value is not None and (not title.value or title.value.startswith((b"Open", b"Save", b"Select"))):
            break
    pump(.45)
    if not name:
        key("Escape")
    else:
        clip.set_text(str(Path(paths.read_text()) / name), -1)
        for k, delay in [("l", .17), ("a", .08), ("v", .3)]:
            key(k, True)
            pump(delay)
        key("Return")
    pump(.18)
