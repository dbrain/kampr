# Claude's plan dialog (#705, #706): `3` alone in a read focuses the words, a read that holds an
# Enter before that approves the plan, and what is answered is left in the log.
import os
import select
import sys
import time
import tty

log, plan = sys.argv[1], sys.argv[2]
first = sys.argv[3] if len(sys.argv) > 3 else "Yes, and use auto mode"
RULE, EDGE = "─" * 70, "╌" * 70
tty.setraw(0)
focused, words = False, ""


def draw():
    rows = [
        RULE, " Ready to code?", "", " Here is Claude's plan:", EDGE, " Drawn plan", EDGE, "", RULE,
        " Claude has written up a plan and is ready to execute. Would you like to proceed?", "",
        (" ❯ " if not focused else "   ") + "1. " + first,
        "   2. Yes, manually approve edits",
        (" ❯ " if focused else "   ") + "3. " + (words or "Tell Claude what to change"),
        "      shift+tab to approve with this feedback", "",
        " ctrl+g to edit in Vim · " + plan,
    ]
    os.write(1, ("\x1b[2J\x1b[H" + "\r\n".join(rows)).encode())


def done(what):
    with open(log, "w") as f:
        f.write(what)
    os.write(1, b"\x1b[2J\x1b[Hdone\r\n")
    sys.exit(0)


draw()
while True:
    select.select([0], [], [])
    time.sleep(0.15)
    got = os.read(0, 4096).decode()
    if focused:
        if got == "\r":
            done("rejected:" + words)
        if got == "\x1b[Z":
            done("approved with:" + words)
        words += got
    elif got == "3":
        focused = True
    elif "\r" in got:
        done("approved by accident")
    elif got in ("1", "2"):
        done("approved:" + got)
    draw()
