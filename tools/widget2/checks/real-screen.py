# /// script
# dependencies = ["pyobjc-framework-Quartz"]
# ///
"""Use the installed i-dream on the real screen as the owner would, inside an s4s turn.

usage: uv run real-screen.py OUT_DIR [--look]     --look only reads: positions, windows, front app. No turn needed.

Before every click or key it asks s4s whether the turn is still ours, and before every key it checks what the
key would land in. It stops at the first no. Pictures are cut to i-dream's own windows.
"""
import os, subprocess, sys, time
import Quartz

OUT = sys.argv[1]
os.makedirs(OUT, exist_ok=True)
APP = "i-dream-bar"
results = []

def sh(*a): return subprocess.run(a, capture_output=True, text=True)
def ok(c, what, got=""):
    results.append(bool(c)); print("PASS" if c else "FAIL", what, got, flush=True)
def osa(s): return sh("osascript", "-e", s).stdout.strip()
# System Events never names a menu bar app as frontmost, even when it has the keyboard; the workspace does.
def front(): return sh("osascript", "-l", "JavaScript", "-e", "ObjC.import('AppKit'); $.NSWorkspace.sharedWorkspace.frontmostApplication.localizedName.js").stdout.strip()
def windows():
    l = Quartz.CGWindowListCopyWindowInfo(Quartz.kCGWindowListOptionOnScreenOnly, Quartz.kCGNullWindowID)
    out = []
    for w in l:
        if w.get("kCGWindowOwnerName") in (APP, "i-dream"):
            b = w["kCGWindowBounds"]
            out.append({"id": w["kCGWindowNumber"], "layer": w["kCGWindowLayer"], "name": w.get("kCGWindowName") or "", "x": b["X"], "y": b["Y"], "w": b["Width"], "h": b["Height"], "a": w.get("kCGWindowAlpha", 1)})
    return out
# The status item is itself a small window; the panel, the hover card and the dashboard are taller.
def panel(): return next((w for w in windows() if w["layer"] > 0 and w["h"] > 250), None)
def card(): return next((w for w in windows() if w["layer"] > 0 and 60 < w["h"] <= 250), None)
def named(part): return next((w for w in windows() if w["layer"] == 0 and w["w"] > 600 and part(w["name"])), None)
def dash(): return named(lambda n: "Settings" not in n)
def prefs(): return named(lambda n: "Settings" in n)
def icon():
    p = [int(v) for v in osa(f'tell application "System Events" to tell process "{APP}" to get {{position, size}} of menu bar item 1 of menu bar 2').split(", ")]
    return p[0] + p[2] // 2, p[1] + p[3] // 2, p

# Its count comes and goes, so the icon is found again before each click.
def at_icon(): q = icon(); return f"c:{q[0]},{q[1]}"

class Lost(Exception): pass
PUT = [None]
def spot(): q = Quartz.CGEventGetLocation(Quartz.CGEventCreate(None)); return round(q.x), round(q.y)
def turn():
    # Someone else moving the pointer or taking the keyboard explains a failure that is not i-dream's.
    if PUT[0] and max(abs(a - b) for a, b in zip(PUT[0], spot())) > 3: print("NOTE the pointer moved by itself", PUT[0], "->", spot(), "in front:", front(), flush=True); PUT[0] = spot()
    r = sh("s4s", "holds")
    if r.returncode: raise Lost((r.stdout + r.stderr).strip())
    if "nudge" in (r.stdout + r.stderr).lower(): time.sleep(1)
def mouse(*a, wait=0.5):
    turn(); sh("cliclick", *a, "w:120"); PUT[0] = spot(); time.sleep(wait)
def key(*a, need=None, wait=0.35):
    """`need` says what must be in front of the keyboard; without it, the key is not sent."""
    turn()
    if need == "panel" and not panel(): raise Lost("the menu is not open, so the key was not sent")
    if need == "dash" and front() not in (APP, "i-dream"): raise Lost(f"the dashboard is not in front ({front()}), so the key was not sent")
    sh("cliclick", *a, "w:60"); time.sleep(wait)
CODES = {",": 43, "4": 21, "]": 30, "[": 33, "f": 3, "8": 28, "w": 13, "1": 18, "/": 44, "k": 40, "5": 23, "+": 24, "-": 27, "h": 4}
def post(code, down, flags):
    e = Quartz.CGEventCreateKeyboardEvent(None, code, down); Quartz.CGEventSetFlags(e, flags); Quartz.CGEventPost(Quartz.kCGHIDEventTap, e); time.sleep(0.04)
def cmd(ch, need="dash", wait=0.6):
    """A shortcut as a keyboard sends it: ⌘ down, the key, ⌘ up. cliclick's own ⌘ stayed down afterwards."""
    turn()
    if need == "panel" and not panel(): raise Lost("the menu is not open, so the key was not sent")
    if need == "dash" and front() not in (APP, "i-dream"): raise Lost(f"the dashboard is not in front ({front()}), so ⌘{ch} was not sent")
    f = Quartz.kCGEventFlagMaskCommand | (Quartz.kCGEventFlagMaskShift if ch == "+" else 0)
    post(55, True, Quartz.kCGEventFlagMaskCommand); post(CODES[ch], True, f); post(CODES[ch], False, f); let_go(); time.sleep(wait)
def let_go():
    for c in (55, 56, 58, 59): post(c, False, 0)
def shot(name, w=None):
    """The window alone, whatever else lies over it."""
    if w: sh("screencapture", "-x", "-o", "-l", str(w["id"]), os.path.join(OUT, name + ".png"))

print("front", front(), "icon", icon(), "windows", windows(), flush=True)
if "--look" in sys.argv: sys.exit(0)

# A key another script left down makes every click on the menu bar do nothing, and looks like a dead icon.
held = [n for n, f in (("shift", 0x20000), ("control", 0x40000), ("option", 0x80000), ("command", 0x100000)) if Quartz.CGEventSourceFlagsState(0) & f]
print("held before the start:", held or "none", flush=True)
turn(); let_go()
was, size, theme = front(), sh("defaults", "read", "dev.i-dream.bar", "ui.scale").stdout.strip(), None
awake = subprocess.Popen(["caffeinate", "-d", "-t", "600"])
try:
    x, y, _ = icon()
    # A menu bar app leaves whatever was in front in front, so a harmless app goes there first.
    turn(); osa('tell application "Finder" to activate'); time.sleep(0.6)
    ok(front() == "Finder", "Finder is in front to start", front())

    # The hover card.
    mouse(f"m:{x},{y+300}", wait=0.4); mouse(f"m:{x},{y}", wait=0.2); mouse(f"m:{x+2},{y}", wait=1.0)
    c = card(); ok(c, "resting on the icon shows the card", c or windows()); shot("1-hover-card", c)
    mouse(f"m:{x},{y+400}", wait=0.5); ok(not card(), "moving away hides it")

    # Open, look, arrows, esc.
    mouse(at_icon(), wait=0.6); p = panel()
    ok(p, "a click opens the menu", p); ok(not card(), "the card is gone while the menu is open"); shot("2-menu", p)
    if p: ok(abs((p["x"] + p["w"] / 2) - icon()[0]) < 40 or p["x"] + p["w"] > 3400, "the menu hangs under the icon", (p["x"], p["w"], x))
    ok(front() == "Finder", "opening the menu leaves the front app in front", front())
    for _ in range(4): key("kp:arrow-down", need="panel", wait=0.15)
    shot("3-menu-arrows", panel())
    key("kp:esc", need="panel"); ok(not panel(), "esc closes it")
    # The icon closes what it opened.
    mouse(at_icon(), wait=0.6); a = bool(panel()); mouse(at_icon(), wait=0.7)
    ok(a and not panel(), "a second click on the icon closes it and it stays closed", (a, bool(panel())))
    # A click elsewhere: the empty middle of the menu bar, which presses nothing.
    mouse(at_icon(), wait=0.6); a = bool(panel()); mouse("c:1700,12", wait=0.6)
    ok(a and not panel(), "a click elsewhere closes it", (a, bool(panel())))
    # First click after opening, on a row: a job opens in place.
    mouse(at_icon(), wait=0.6); p = panel()
    for _ in range(6): key("kp:arrow-down", need="panel", wait=0.12)
    h0 = p["h"]; key("kp:return", need="panel", wait=0.7); p2 = panel()
    ok(p2 and p2["h"] != h0 or dash(), "return acts on the row the arrows are on", (h0, p2 and p2["h"], bool(dash()))); shot("4-menu-row-open", p2)
    if p2: ok(abs(p2["y"] - p["y"]) < 1, "the top edge stays put while it grows", (p["y"], p2["y"]))

    # Settings from the menu's own keyboard.
    if not panel(): mouse(at_icon(), wait=0.6)
    cmd(",", need="panel", wait=1.5); d = prefs()
    ok(d and not panel(), "⌘, opens the Settings window and closes the menu", d); shot("5-settings", d)
    ok(front() in (APP, "i-dream"), "Settings has the keyboard", front())
    cmd("4"); shot("5b-look", prefs()); cmd("]"); shot("5c-general", prefs())
    cmd("f"); key("t:text size", need="dash", wait=0.6); shot("5d-search", prefs())
    key("kp:arrow-down", need="dash"); shot("5d-search-down", prefs()); key("kp:esc", need="dash"); shot("5d-search-esc", prefs())
    ok(prefs(), "esc in the Settings search leaves the window open"); key("kp:esc", need="dash")
    cmd("f"); key("t:text size", need="dash", wait=0.4); key("kp:return", need="dash"); shot("5d-search-return", prefs()); key("kp:esc", need="dash"); key("kp:esc", need="dash")
    cmd("8"); shot("5e-about", prefs())
    cmd("w"); ok(not prefs(), "⌘W closes Settings")
    mouse(at_icon(), wait=0.6); cmd("1", need="panel", wait=2.0)
    ok(dash() and not panel(), "⌘1 from the menu opens the dashboard", dash())
    cmd("/"); shot("6-keys", dash()); key("kp:esc", need="dash")
    cmd("1"); shot("7-flow", dash())
    cmd("4"); cmd("["); shot("8-back", dash()); cmd("]"); shot("9-forward", dash())
    cmd("k"); key("t:ingest-queue", need="dash", wait=0.9); shot("10-search", dash()); time.sleep(1.5); shot("10-search-later", dash())
    key("kp:esc", need="dash"); key("kp:esc", need="dash")
    # Proposals by mouse, a real scroll, and an arrow held down.
    d = dash(); cmd("5"); cmd("f"); shot("11-find", dash()); key("kp:esc", need="dash")
    for _ in range(25): key("kp:arrow-down", need="dash", wait=0.05)
    shot("12-landing-arrows", dash())
    cmd("+", wait=0.9); shot("13-bigger", dash())
    now = sh("defaults", "read", "dev.i-dream.bar", "ui.scale").stdout.strip()
    ok(now == {"XS": "S", "S": "M", "": "L", "M": "L", "L": "XL"}.get(size, size), "⌘+ makes the text bigger", (size, now))
    cmd("-", wait=0.9); now = sh("defaults", "read", "dev.i-dream.bar", "ui.scale").stdout.strip()
    ok(now == size, "⌘− puts it back", now)
    # The icon still answers after ⌘H.
    print("Hide item:", osa(f'tell application "System Events" to tell process "{APP}" to get enabled of menu item "Hide i-dream" of menu 1 of menu bar item 2 of menu bar 1'), flush=True)
    cmd("h", wait=1.0); ok(not dash(), "⌘H hides the window", front()); mouse(at_icon(), wait=0.8); ok(panel(), "the menu opens after ⌘H"); shot("14-after-hide", panel())
    key("kp:esc", need="panel"); mouse(at_icon(), wait=0.8); cmd("1", need="panel", wait=1.5)
    cmd("w"); ok(not dash(), "⌘W closes the window")
except Lost as e:
    print("STOPPED", e, flush=True)
finally:
    awake.terminate(); let_go()
    print('modifiers held:', bool(Quartz.CGEventSourceFlagsState(0) & 0x1E0000))
    # The owner's own text size, whatever happened above, and the app that was in front.
    if size and sh("defaults", "read", "dev.i-dream.bar", "ui.scale").stdout.strip() != size: sh("defaults", "write", "dev.i-dream.bar", "ui.scale", size)
    if sh("s4s", "holds").returncode == 0 and was: osa(f'tell application "{was}" to activate')
    print(f"{sum(results)} of {len(results)} passed", flush=True)
