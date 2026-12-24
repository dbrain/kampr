#!/usr/bin/env python3
"""What Claude Code's /copy does with the text: which clipboard programs it runs, whether it writes OSC 52,
which files it leaves, and what its transcript says of it.

    python3 -m venv /tmp/v && /tmp/v/bin/pip install pyte
    /tmp/v/bin/python research/probe/claude-copy.py

Every clipboard program is a stub that logs its arguments and stdin, and no variant names a display that
exists, so the machine's own clipboard is never written. No real model is called.
"""

import base64
import glob
import importlib.util
import json
import os
import re
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("subagents", os.path.join(HERE, "osc7501-subagents.py"))
subagents = importlib.util.module_from_spec(spec)
spec.loader.exec_module(subagents)
signals = subagents.signals

WORDS = "COPYWORD first line\n\nand a last line"
OSC52 = re.compile(rb"(?:\x1bPtmux;)?\x1b+\]52;([a-z]*);([^\x07\x1b]*)")


class Mock(signals.Mock):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        if self.path.split("?")[0].endswith("count_tokens") or not body.get("stream"):
            return self.json({"input_tokens": 10, "id": "msg_p", "type": "message", "role": "assistant",
                              "model": body.get("model"), "content": [{"type": "text", "text": '{"title": "Probe"}'}],
                              "stop_reason": "end_turn", "stop_sequence": None,
                              "usage": {"input_tokens": 10, "output_tokens": 3}})
        return self.stream(WORDS, None)


def stubs(fail):
    root = tempfile.mkdtemp(prefix="kcopy-")
    for name in ("wl-copy", "xclip", "xsel", "pbcopy", "tmux", "clip.exe"):
        path = os.path.join(root, name)
        with open(path, "w") as f:
            f.write(f'#!/bin/sh\n{{ echo "{name} $*"; timeout 1 cat; echo; }} >> {root}/log\nexit {1 if fail else 0}\n')
        os.chmod(path, 0o755)
    return root


def run(name, env, fail=False):
    mock = signals.serve(Mock, requests=[])
    root = stubs(fail)
    variant = json.loads(json.dumps(signals.VARIANTS["osc7501"]))
    for gone in ("DISPLAY", "WAYLAND_DISPLAY", "SSH_CONNECTION", "SSH_TTY", "SSH_CLIENT", "TMUX", "STY", "HERDR_SESSION"):
        os.environ.pop(gone, None)
    variant["env"] = {"PATH": root + ":" + os.environ["PATH"], "CLAUDE_CODE_TMPDIR": root} | env
    began = time.time()
    claude = signals.Run(name, variant, tempfile.mkdtemp(prefix="kcopy-"), mock.server_address[1])
    try:
        claude.until("\u276f", 25)
        time.sleep(2.5)
        for text, settle in (("say it", 4), ("/copy", 3)):
            claude.type(text)
            time.sleep(0.6)
            os.write(claude.fd, b"\r")
            time.sleep(settle)
        with claude.lock:
            screen = [l.rstrip() for l in claude.screen.display if l.strip()]
        raw = b"".join(chunk for _, chunk in claude.log)
        transcript = [l for p in glob.glob(claude.cfg + "/projects/*/*.jsonl") for l in open(p) if "/copy" in l or "local-command-stdout" in l]
    finally:
        claude.close()
        mock.shutdown()
    print(f"== {name} {env} stubs {'fail' if fail else 'work'}")
    log = os.path.join(root, "log")
    print("  ran:", repr(open(log).read()) if os.path.exists(log) else None)
    for m in OSC52.finditer(raw):
        print("  OSC 52:", m.group(1), base64.b64decode(m.group(2) + b"==")[:80])
    print("  screen:", [l for l in screen if "opied" in l or "clipboard" in l])
    left = [p for base in ("/tmp/claude*", root + "/**") for p in glob.glob(base, recursive=True)
            if os.path.isfile(p) and os.path.getmtime(p) > began and os.path.basename(p) not in ("log",)]
    left += [p for p in glob.glob("/tmp/claude*/*.md") if os.path.getmtime(p) > began]
    print("  files:", sorted(set(left)))
    for line in transcript:
        rec = json.loads(line)
        print("  transcript:", rec.get("type"), rec.get("subtype"), json.dumps(rec.get("content") or rec.get("message", {}).get("content"))[:260])


if __name__ == "__main__":
    ssh = {"SSH_CONNECTION": "10.0.0.2 50000 10.0.0.1 22", "SSH_TTY": "/dev/pts/9"}
    run("wayland", {"WAYLAND_DISPLAY": "kampr-none"})
    run("wayland-broken", {"WAYLAND_DISPLAY": "kampr-none"}, fail=True)
    run("bare", {})
    run("ssh", ssh)
    run("ssh-wayland", ssh | {"WAYLAND_DISPLAY": "kampr-none"})
