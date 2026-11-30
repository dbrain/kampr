#!/usr/bin/env python3
"""What Up does to the messages a running Claude Code has queued, with its box empty and with a draft.

    TMPDIR=~/.cache/kt ~/.cache/kt/esc-venv/bin/python research/probe/queue-up.py

esc-interrupt.py's harness: a throwaway HOME and CLAUDE_CONFIG_DIR and a mock endpoint.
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
UP = b"\x1b[A"
TOOL = "RUNTOOL go"


def queue(r, *texts):
    for text in texts:
        r.submit(text)
        time.sleep(1)


def one(r, up=UP):
    esc.streaming(r); queue(r, "QUICK one"); r.snap("queued"); r.write(up); time.sleep(0.8); r.snap("after up"); time.sleep(6)


def two(r):
    esc.streaming(r); queue(r, "QUICK one", "QUICK two"); r.snap("queued"); r.write(UP); time.sleep(0.8); r.snap("after up")


def multiline(r):
    esc.streaming(r); r.type("QUICK one"); r.write(b"\x1b\r"); r.type("line two"); time.sleep(0.5); r.write(b"\r"); time.sleep(1)
    r.snap("queued"); r.write(UP); time.sleep(0.8); r.snap("after up")


def draft(r):
    esc.streaming(r); queue(r, "QUICK one"); r.type("a draft"); time.sleep(0.4); r.write(UP); time.sleep(0.8); r.snap("after up")


def none(r):
    esc.streaming(r); r.write(UP); time.sleep(0.8); r.snap("after up, nothing queued")


def tool(r):
    r.submit(TOOL)
    end = time.time() + 20
    while not r.sleeping() and time.time() < end:
        time.sleep(0.05)
    time.sleep(1); queue(r, "QUICK one"); r.snap("queued"); r.write(UP); time.sleep(0.8); r.snap("after up")
    r.marks.append((r.rel(), f"tool still running: {bool(r.sleeping())}"))


def waiting(r):
    esc.waiting(r); queue(r, "QUICK one"); r.snap("queued"); r.write(UP); time.sleep(0.8); r.snap("after up")


for case in (one, two, multiline, draft, none, tool, waiting):
    if sys.argv[1:] and case.__name__ not in sys.argv[1:]:
        continue
    r = esc.Run("claude")
    try:
        r.spawn(); r.boot(); case(r)
        print("=====", case.__name__)
        for at, name, text, cursor in r.snaps[1:]:
            print(f"--- {at} {name} cursor={cursor}")
            print("\n".join([l for l in text.split("\n") if l.strip()][-12:]))
        print(r.marks[-3:], "cut:", [bool(q.get("cut")) for q in r.requests], "users:", [q["user"][-20:] for q in r.requests])
        for path in glob.glob(r.cfg + "/projects/*/*.jsonl"):
            for line in open(path):
                d = json.loads(line)
                if d.get("type") == "queue-operation":
                    print("   op", d["operation"], repr(d.get("content")))
    finally:
        r.close()
