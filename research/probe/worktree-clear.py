"""What herdr's worktree.list, worktree.remove and pane.clear do.

    python3 research/probe/worktree-clear.py

A throwaway named session under an empty HOME of its own, stopped and deleted at the end.
"""
import json, os, shutil, subprocess, sys, tempfile, time

HOME = tempfile.mkdtemp(prefix="kwc", dir="/tmp")
NAME = "kampr-probe-wtclear"
ENV = {"HOME": HOME, "PATH": os.environ["PATH"], "SHELL": "/bin/bash", "TERM": "xterm-256color",
       "LANG": "C.UTF-8", "XDG_RUNTIME_DIR": HOME}
SOCK = None
server = subprocess.Popen(["herdr", "server", "--session", NAME], env=ENV,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
os.environ["HERDR_SOCKET_PATH"] = ""
sys.path.insert(0, os.path.dirname(__file__))
from rpc import rpc


def find():
    for root, _, names in os.walk(HOME):
        for n in names:
            if n == "herdr.sock":
                return os.path.join(root, n)


def call(method, params=None, show=True):
    out = rpc(method, params, sock_path=SOCK)
    out.pop("id", None)
    if show:
        print(method, json.dumps(params), "->", json.dumps(out)[:1800], "\n", flush=True)
    return out


def git(*args, cwd=None):
    return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args], cwd=cwd, env=ENV,
                          capture_output=True, text=True).stdout


try:
    for _ in range(100):
        SOCK = find()
        if SOCK:
            break
        time.sleep(0.1)
    time.sleep(0.5)
    print("socket", SOCK)
    repo = os.path.join(HOME, "repo")
    os.mkdir(repo)
    git("init", "-q", cwd=repo)
    git("commit", "-q", "--allow-empty", "-m", "x", cwd=repo)
    plain = os.path.join(HOME, "plain")
    os.mkdir(plain)

    call("worktree.list", {"cwd": plain})
    call("worktree.list", {"cwd": repo})
    made = call("worktree.create", {"cwd": repo, "branch": "feat/a", "focus": False})
    call("worktree.create", {"cwd": repo, "branch": "feat-b", "focus": False})
    outside = os.path.join(HOME, "outside")
    git("worktree", "add", "-q", "-b", "byhand", outside, cwd=repo)
    listed = call("worktree.list", {"cwd": repo})
    snap = call("session.snapshot", {}, show=False)
    for w in (snap.get("result") or snap)["snapshot"]["workspaces"]:
        print("workspace", json.dumps(w)[:700])
    ws = {w["label"]: w["workspace_id"] for w in (snap.get("result") or snap)["snapshot"]["workspaces"]}
    print(ws)
    call("worktree.remove", {"path": outside})
    for label, wid in ws.items():
        if "feat" in label:
            continue
        call("worktree.remove", {"workspace_id": wid, "force": False})
    a = next(w for l, w in ws.items() if l.startswith("feat-a") or l == "feat/a")
    path_a = os.path.join(HOME, ".herdr/worktrees/repo/feat-a")
    open(os.path.join(path_a, "dirty.txt"), "w").write("x")
    call("worktree.list", {"cwd": repo})
    call("worktree.remove", {"workspace_id": a, "force": False})
    print("exists after refused", os.path.exists(path_a))
    call("worktree.remove", {"workspace_id": a, "force": True})
    print("exists after force", os.path.exists(path_a), "branches", git("branch", cwd=repo))
    b = next(w for l, w in ws.items() if l.startswith("feat-b"))
    call("workspace.close", {"workspace_id": b})
    call("worktree.list", {"cwd": repo})
    opened = call("worktree.open", {"path": outside, "focus": False})
    call("worktree.list", {"cwd": repo})
    panes = call("session.snapshot", {}, show=False)
    call("worktree.remove", {"workspace_id": b, "force": False})

    w = call("workspace.create", {"cwd": plain, "label": "clr", "focus": False})
    pane = w["result"]["root_pane"]["pane_id"]
    time.sleep(1)
    call("pane.send_text", {"pane_id": pane, "text": "seq 1 200\r"}, show=False)
    time.sleep(1)
    def shows(note):
        for source in ("visible", "recent"):
            out = rpc("pane.read", {"pane_id": pane, "source": source, "lines": 400}, sock_path=SOCK)
            text = out["result"]["read"]["text"].rstrip("\n").split("\n")
            print("  ", note, source, len(text), "first", repr(text[:4]), "last", repr(text[-4:]))
        got = rpc("pane.get", {"pane_id": pane}, sock_path=SOCK)["result"]["pane"]["scroll"]
        print("  ", note, got, flush=True)

    def typed(text, wait=1.0):
        rpc("pane.send_text", {"pane_id": pane, "text": text}, sock_path=SOCK)
        time.sleep(wait)

    shows("before")
    call("pane.clear", {"pane_id": pane})
    time.sleep(0.5)
    shows("cleared at a prompt")
    typed("echo one-two\r")
    shows("a command after")
    typed("seq 1 100; printf 'half a line'; cat -v\r")
    call("pane.clear", {"pane_id": pane})
    time.sleep(0.5)
    shows("cleared under cat -v")
    typed("\x03")
    typed("PS1='\\u top\\n$ '\r")
    typed("seq 1 100\r")
    call("pane.clear", {"pane_id": pane})
    time.sleep(0.5)
    shows("cleared at a two-line prompt")
    typed("seq 1 500 | less\r")
    call("pane.clear", {"pane_id": pane})
    time.sleep(0.5)
    shows("cleared under less")
    typed("q")
    shows("after less")
    call("pane.clear", {"pane_id": "w9:p9"})
    call("pane.clear", {"pane_id": pane, "bogus": 1})
    schema = subprocess.run(["herdr", "api", "schema", "--json"], env=ENV, capture_output=True, text=True).stdout
    print("schema has pane.clear:", '"pane.clear"' in schema, len(schema))
    help_ = subprocess.run(["herdr", "pane", "clear", pane], env=ENV, capture_output=True, text=True)
    print("cli:", help_.returncode, help_.stderr[:300])
finally:
    subprocess.run(["herdr", "session", "stop", NAME], env=ENV, capture_output=True)
    server.terminate()
    server.wait(10)
    shutil.rmtree(HOME, ignore_errors=True)
