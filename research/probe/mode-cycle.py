#!/usr/bin/env python3
"""Where each permission mode sits in shift+tab's cycle, with and without bypass, at rest and mid-turn.

    TMPDIR=~/.cache/kt ~/.cache/kt/esc-venv/bin/python research/probe/mode-cycle.py
"""
import importlib.util
import json
import os
import time

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("esc", os.path.join(HERE, "esc-interrupt.py"))
esc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(esc)


def footer(r):
    rows = [l.strip() for l in r.text().split("\n") if l.strip()[:1] in ("⏵", "⏸")]
    return rows[-1][:40] if rows else None


for args in ([], ["--allow-dangerously-skip-permissions"], ["--dangerously-skip-permissions"], ["--permission-mode", "dontAsk"]):
    for turn in (False, True):
        r = esc.Run("claude")
        path = os.path.join(r.cfg, "settings.json")
        s = json.load(open(path))
        s["permissions"] = {}
        s["skipDangerousModePermissionPrompt"] = True
        json.dump(s, open(path, "w"))
        r.argv += args
        try:
            r.spawn(); r.boot()
            if turn:
                esc.streaming(r)
            seen = [footer(r)]
            for _ in range(7):
                r.write(b"\x1b[Z"); t = time.time()
                while footer(r) == seen[-1] and time.time() - t < 2:
                    time.sleep(0.01)
                seen.append(f"{footer(r)} +{(time.time() - t) * 1000:.0f}ms")
                seen[-1] = footer(r)
            print(args, "mid-turn" if turn else "at rest"); print("   ", " -> ".join(str(x) for x in seen))
            if not seen[0]:
                print(r.text()[-1500:])
        finally:
            r.close()
