"""Send one keyboard test step to the only Cheat Star test window on private Xvfb."""
import ctypes as c
import os
import sys
import re
from pathlib import Path

auth = os.environ.get("XAUTHORITY", "")
display = os.environ.get("DISPLAY", "")
if ("xvfb-run." not in auth or os.environ.get("WAYLAND_DISPLAY")
        or not re.fullmatch(r":\d+", display)):
    raise SystemExit("Private Xvfb session required")
pid = Path("/tmp/.X" + display[1:] + "-lock").read_text().strip()
if Path(f"/proc/{int(pid)}/exe").resolve().name != "Xvfb":
    raise SystemExit("Not the isolated X server")

x = c.CDLL("libX11.so.6")
xt = c.CDLL("libXtst.so.6")
x.XOpenDisplay.restype = c.c_void_p
d = c.c_void_p(x.XOpenDisplay(None))
if not d:
    raise SystemExit("X11 connection failed")
window = c.c_ulong
x.XDefaultRootWindow.restype = window
root, parent = window(), window()
children, count = c.POINTER(window)(), c.c_uint()
if not x.XQueryTree(d, window(x.XDefaultRootWindow(d)), c.byref(root), c.byref(parent),
                    c.byref(children), c.byref(count)):
    raise SystemExit("Missing root")
targets = []
for handle in children[:count.value]:
    title = c.c_char_p()
    if x.XFetchName(d, window(handle), c.byref(title)) and title.value:
        if title.value.startswith(b"Cheat Star") and title.value.endswith(b"keyboard test"):
            targets.append(handle)
if len(targets) != 1:
    raise SystemExit("Expected one Cheat Star keyboard test window")
x.XSetInputFocus(d, window(targets[0]), 2, 0)
x.XSync(d, 0)


def send(name, down):
    code = x.XKeysymToKeycode(d, x.XStringToKeysym(name.encode()))
    if not code or not xt.XTestFakeKeyEvent(d, code, int(down), 0):
        raise SystemExit("Cannot send test key")


*mods, key = sys.argv[1].split("+")
keys = list(key) if key.isdigit() else ["Return" if key == "Enter" else key]
for mod in mods:
    send({"ctrl": "Control_L", "shift": "Shift_L"}[mod], True)
for key in keys:
    send(key, True)
    send(key, False)
for mod in reversed(mods):
    send({"ctrl": "Control_L", "shift": "Shift_L"}[mod], False)
x.XSync(d, 0)
x.XCloseDisplay(d)
