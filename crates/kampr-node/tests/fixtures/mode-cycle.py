# Claude's permission mode (#710): shift+tab moves it one on, the footer under the box says which it
# is in, and every key is left in the log.
import os
import sys
import time
import tty

log, modes = sys.argv[1], sys.argv[2:]
at = 0
tty.setraw(0)
open(log, "w").close()
while True:
    rows = ["● Ready", "", "─" * 70, "❯ half typed", "─" * 70, "  " + modes[at] + " (shift+tab to cycle)"]
    os.write(1, ("\x1b[2J\x1b[H" + "\r\n".join(rows) + "\x1b[2A\r\x1b[12C").encode())
    got = os.read(0, 4096).decode()
    with open(log, "a") as f:
        f.write(repr(got) + "\n")
    time.sleep(0.15)
    if got == "\x1b[Z":
        at = (at + 1) % len(modes)
