#!/usr/bin/env python3
"""Press alt+enter as you normally do, over whatever keyboard you are measuring. Ctrl+c ends it.

    keys.py            the bytes a program gets that asks for nothing
    keys.py events     the keys themselves, modifiers and releases included (kitty, ghostty)

keys.html is the same in a browser.
"""
import os
import re
import select
import sys
import termios
import time
import tty

events = "events" in sys.argv[1:]
NAMES = {13: "enter", 27: "esc", 57441: "L-shift", 57442: "L-ctrl", 57443: "L-alt", 57444: "L-super",
         57447: "R-shift", 57448: "R-ctrl", 57449: "R-alt", 57450: "R-super"}
MODS = ["shift", "alt", "ctrl", "super", "hyper", "meta"]
KIND = {"1": "down", "2": "repeat", "3": "up"}


def named(match):
    code, mods, kind = match.group(1), int(match.group(2) or 1) - 1, match.group(3) or "1"
    held = "+".join(m for i, m in enumerate(MODS) if mods >> i & 1) or "-"
    return f"{NAMES.get(int(code), chr(int(code)) if int(code) < 0xE000 else code):8} {KIND[kind]:7} with {held}"


fd = sys.stdin.fileno()
was = termios.tcgetattr(fd)
tty.setraw(fd)
if events:
    os.write(1, b"\x1b[>11u")
last = time.monotonic()
try:
    while True:
        select.select([fd], [], [])
        got, now = os.read(fd, 4096), time.monotonic()
        if b"\x03" in got or re.search(rb"\x1b\[99(:\d+)*;5", got):
            break
        text = got.decode(errors="replace")
        said = [named(m) for m in re.finditer(r"\x1b\[(\d+)(?::\d*)*(?:;(\d+)(?::(\d))?)?u", text)] if events else []
        os.write(1, f"{(now - last) * 1000:8.1f} ms  {' | '.join(said) or repr(text)}\r\n".encode())
        last = now
finally:
    if events:
        os.write(1, b"\x1b[<1u")
    termios.tcsetattr(fd, termios.TCSADRAIN, was)
