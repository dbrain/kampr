#!/usr/bin/env python3
"""Claude's plan dialog with no hooks: plan-dialog.py <work dir> <cols> <rows> <gap secs>.

Presents a plan, then presses `3`, types words and presses Enter with <gap> between the three
writes, printing the screen after each and the transcript's plan records at the end. Needs pyte.
"""
import glob, json, os, subprocess, sys, time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import ptyclient, pyte

work, cols, rows, gap = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), float(sys.argv[4])
env = {k: v for k, v in os.environ.items() if not k.startswith("CLAUDE")}
os.environ.clear(); os.environ.update(env)
os.makedirs(work, exist_ok=True); os.chdir(work)
sid = subprocess.check_output(["uuidgen"]).decode().strip()
pid, fd = ptyclient.spawn(["claude", "--setting-sources", "project", "--model", "sonnet",
                           "--permission-mode", "plan", "--session-id", sid], cols, rows)
screen = pyte.Screen(cols, rows); stream = pyte.ByteStream(screen)


def go(secs):
    stream.feed(ptyclient.drain(fd, secs))


def text():
    return "\n".join(l.rstrip() for l in screen.display)


def show(title):
    print("-----", title); print(text(), flush=True)


def until(words, secs):
    end = time.time() + secs
    while time.time() < end and words not in text():
        go(1)
    go(2)


go(6)
if "trust" in text().lower():
    os.write(fd, b"\r"); go(4)
os.write(fd, b"Plan adding hello.txt in 3 steps. No research. Write the plan file and then present it, both "
             b"in one message.")
go(1); os.write(fd, b"\r")
until("Would you like to proceed", 120); show("presented")
for keys in (b"3", b"1 more step please", b"\r"):
    os.write(fd, keys)
    if gap:
        go(gap)
go(5); show("answered")
until("Would you like to proceed", 60); show("again")
for path in glob.glob(os.path.expanduser(f"~/.claude/projects/*/{sid}.jsonl")):
    for line in open(path):
        record = json.loads(line)
        content = (record.get("message") or {}).get("content")
        for block in content if isinstance(content, list) else []:
            if block.get("name") in ("ExitPlanMode", "Write", "Edit") or block.get("type") == "tool_result":
                print(record["type"], json.dumps(block)[:600], json.dumps(record.get("toolUseResult"))[:300])
subprocess.run(["kill", str(pid)])
