#!/usr/bin/env python3
"""Whether Claude Code keeps a space typed where its composer wraps, typed the way Kampr's reply box
mirrors it: the words up to the space in one write, then the space and what follows in another.

    TMPDIR=~/.cache/kt ~/.cache/kt/esc-venv/bin/python research/probe/space-at-wrap.py

esc-interrupt.py's harness: a throwaway HOME and CLAUDE_CONFIG_DIR and a mock endpoint, 110 columns.
Each case puts the space a different number of characters from the edge and compares the prompt the
transcript recorded against the one typed.
"""
import glob
import importlib.util
import json
import os
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("esc", os.path.join(HERE, "esc-interrupt.py"))
esc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(esc)


def head(length):
    words, n = [], 0
    while n < length:
        w = f"w{len(words)}"
        words.append(w)
        n += len(w) + 1
    text = " ".join(words)
    return (text + "x" * length)[:length]


def recorded(r):
    out = []
    for path in glob.glob(r.cfg + "/projects/*/*.jsonl"):
        for line in open(path):
            d = json.loads(line)
            if d.get("type") == "user" and isinstance(d.get("message", {}).get("content"), str):
                out.append(d["message"]["content"])
    return out


def case(r, length, style):
    first, rest = head(length) + "com", " so I don't need it"
    if style == "split":
        r.write(first.encode()); time.sleep(1.0); r.write(rest.encode())
    elif style == "keys":
        r.type(first + rest)
    elif style == "insert":
        r.write((first + rest.lstrip()).encode()); time.sleep(1.0)
        r.write(b"\x1b[D" * len(rest.lstrip())); time.sleep(0.3); r.write(b" ")
    time.sleep(1.0)
    r.snap(f"{style} {length}")
    r.write(b"\r")
    time.sleep(3.0)
    return first + rest


styles = sys.argv[1:] or ["split", "keys", "insert"]
for style in styles:
    r = esc.Run("claude")
    try:
        r.spawn(); r.boot()
        sent = [case(r, n, style) for n in range(98, 112)]
        time.sleep(2)
        got = recorded(r)
        print("=====", style)
        for i, want in enumerate(sent):
            have = got[i] if i < len(got) else None
            at = len(want) - len(" so I don't need it")
            print(f"  space at col {at + 2:3d}: {'ok  ' if have == want else 'LOST'} {have[at-4:at+6] if have else None!r}")
        for at, name, text, cursor in r.snaps[1:3]:
            print(f"--- {name} cursor={cursor}")
            print("\n".join([l for l in text.split("\n") if l.strip()][-6:]))
    finally:
        r.close()
