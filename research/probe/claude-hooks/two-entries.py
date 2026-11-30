#!/usr/bin/env python3
"""One event, two hook entries with different commands: user settings and --settings. The first holds
a PermissionRequest three seconds and allows it, the second answers nothing at once.

    TMPDIR=~/.cache/kt ~/.cache/kt/esc-venv/bin/python research/probe/claude-hooks/two-entries.py
"""
import importlib.util
import json
import os
import time

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("esc", os.path.join(HERE, "..", "esc-interrupt.py"))
esc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(esc)

EVENTS = ["PermissionRequest", "UserPromptSubmit", "PreToolUse", "PostToolUse", "Stop", "MessageDisplay"]
ALLOW = json.dumps({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "allow"}}})
r = esc.Run("claude")
log = os.path.join(r.work, "hooks.log")
script = os.path.join(r.work, "hook.py")
with open(script, "w") as f:
    f.write(f'''import json,sys,time
who=sys.argv[1]; t=time.time(); e=json.load(sys.stdin)
open({log!r},"a").write(json.dumps([t,who,e])+"\\n")
if who=="held" and e["hook_event_name"]=="PermissionRequest":
    time.sleep(3); print({ALLOW!r})
''')


def entry(who):
    return {e: [{"matcher": "", "hooks": [{"type": "command", "command": f"python3 {script} {who}", "timeout": 60}]}] for e in EVENTS}


path = os.path.join(r.cfg, "settings.json")
settings = json.load(open(path))
settings["permissions"] = {"disableAutoMode": "disable"}
settings["hooks"] = entry("held")
json.dump(settings, open(path, "w"))
r.argv += ["--settings", json.dumps({"hooks": entry("empty")})]
r.mock.RequestHandlerClass.sleep_tag = "1 && touch made"
try:
    r.spawn(); r.boot(); r.submit("RUNTOOL go"); time.sleep(1.5); r.snap("asked"); time.sleep(6); r.snap("after")
    for at, name, text, _ in r.snaps[1:]:
        print("---", at, name); print("\n".join([l for l in text.split("\n") if l.strip()][-14:]))
    seen = [json.loads(l) for l in open(log)]
    t0 = seen[0][0]
    for t, who, e in seen:
        print(f"{t - t0:7.3f} {who:6}", json.dumps(e)[:700])
    for e in EVENTS:
        pair = [x[2] for x in seen if x[2]["hook_event_name"] == e]
        print(e, len(pair), "identical" if len(pair) == 2 and pair[0] == pair[1] else "")
finally:
    r.close()
