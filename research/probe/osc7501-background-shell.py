#!/usr/bin/env python3
"""What Claude Code says over OSC 7501 and in its session marker when its turn ends with work of its own
still up: a background shell, a background subagent, and, for contrast, a `!` command (docs/14).

    python3 -m venv /tmp/v && /tmp/v/bin/pip install pyte
    /tmp/v/bin/python research/probe/osc7501-background-shell.py

Each scenario is its own claude under a throwaway CLAUDE_CONFIG_DIR, against claude-signals.py's mock
Messages endpoint. No real model is called.
"""

import importlib.util
import json
import os
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("subagents", os.path.join(HERE, "osc7501-subagents.py"))
subagents = importlib.util.module_from_spec(spec)
spec.loader.exec_module(subagents)
signals = subagents.signals


class Mock(signals.Mock):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        if self.path.split("?")[0].endswith("count_tokens") or not body.get("stream"):
            return self.json({"input_tokens": 10, "id": "msg_p", "type": "message", "role": "assistant",
                              "model": body.get("model"), "content": [{"type": "text", "text": '{"title": "Probe"}'}],
                              "stop_reason": "end_turn", "stop_sequence": None,
                              "usage": {"input_tokens": 10, "output_tokens": 3}})
        user = signals.last_user(body)
        if "WORKER" in json.dumps(body.get("messages", [{}])[0])[-400:]:
            return self.stream("Worker words. " * 180, None)
        if signals.results_in(user):
            return self.stream("TURNOVER", None)
        if "SERVE" in json.dumps(user):
            return self.stream("Starting the server. ", ("toolu_serve", "Bash", {
                "command": "sleep 25", "description": "Dev server", "run_in_background": True}))
        if "AGENT" in json.dumps(user):
            return self.stream("Starting a worker. ", ("toolu_agent", subagents.agent_tool(body), {
                "description": "probe worker", "prompt": "WORKER do it", "subagent_type": "general-purpose",
                "run_in_background": True}))
        return self.stream("Short answer.", None)


def run(name, prompts):
    mock = signals.serve(Mock, requests=[])
    variant = json.loads(json.dumps(signals.VARIANTS["osc7501"]))
    variant["settings"] = {"permissions": {"defaultMode": "default", "allow": ["Bash"], "disableAutoMode": "disable"}}
    claude = signals.Run(name, variant, tempfile.mkdtemp(prefix="k75b-"), mock.server_address[1])
    rows = []
    try:
        claude.until("\u276f", 25)
        time.sleep(2.5)
        for prompt, settle in prompts:
            rows.append((claude.rel(), f"--- {prompt}"))
            claude.type(prompt)
            time.sleep(0.5)
            os.write(claude.fd, b"\r")
            time.sleep(settle)
    finally:
        for t, chunk in claude.log:
            rows += [(claude.rel(t), "7501   " + m.group(1).decode("latin1")) for m in subagents.REPORT.finditer(chunk)]
        rows += [(m["t"], f"marker {m['status']}") for m in claude.marker]
        claude.close()
        mock.shutdown()
    print(f"== {name}")
    for t, row in sorted(rows):
        print(f"{t:8.3f} {row}")


if __name__ == "__main__":
    run("shell", [("SERVE go", 7), ("hello", 22)])
    run("subagent", [("AGENT go", 20)])
    run("bang", [("! sleep 6", 9)])
