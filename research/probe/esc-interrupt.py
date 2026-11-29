#!/usr/bin/env python3
"""What one Escape does to a Claude Code or Codex turn: mid-stream, under a running shell tool, with a
draft or a queued message in the box, twice, when idle, and in Claude's vim mode.

    python3 -m venv ~/.cache/kt/esc-venv && ~/.cache/kt/esc-venv/bin/pip install pyte
    export TMPDIR=~/.cache/kt
    ~/.cache/kt/esc-venv/bin/python research/probe/esc-interrupt.py matrix [claude|codex] [case ...]
    ~/.cache/kt/esc-venv/bin/python research/probe/esc-interrupt.py herdr claude|codex

Each case is its own harness on a pty this script owns (or, under herdr, in a throwaway session with
an empty HOME), with a throwaway HOME, CLAUDE_CONFIG_DIR or CODEX_HOME, and a mock Messages or
Responses endpoint in this process. Every other host is pointed at a dead proxy. No real model is called.
"""

import fcntl
import importlib.util
import json
import os
import pty
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time

import pyte

HERE = os.path.dirname(os.path.abspath(__file__))
TMP = os.environ.setdefault("TMPDIR", os.path.expanduser("~/.cache/kt"))
os.environ["XDG_RUNTIME_DIR"] = TMP


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, path))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


signals = load("signals", "claude-signals.py")
COLS, ROWS = signals.COLS, signals.ROWS
WORDS = "".join(f"word{i} " for i in range(600))
SCRUB = signals.TERMINAL_ENV + ("OPENAI_", "CODEX_", "XDG_")
ESC = b"\x1b"


class Watched:
    """Runs a reply and records when its socket was closed under it."""

    def record(self, entry, run):
        self.requests.append(entry)
        try:
            run()
            entry["ended"] = time.time()
        except (BrokenPipeError, ConnectionResetError):
            entry["cut"] = time.time()


class ClaudeMock(Watched, signals.Mock):
    protocol_version = "HTTP/1.0"
    sleep_tag = None

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        user = signals.last_user(body)
        content = user.get("content")
        texts = [content] if isinstance(content, str) else [b["text"] for b in content or [] if b.get("type") == "text"]
        text = " | ".join(t for t in texts if not t.startswith("<system-reminder>"))
        small = not body.get("stream") or "<session>" in text or not body.get("tools")
        if self.path.split("?")[0].endswith("count_tokens") or not body.get("stream"):
            return self.json({"input_tokens": 10, "id": "msg_p", "type": "message", "role": "assistant",
                              "model": body.get("model"), "content": [{"type": "text", "text": '{"title": "Probe"}'}],
                              "stop_reason": "end_turn", "stop_sequence": None,
                              "usage": {"input_tokens": 10, "output_tokens": 3}})
        if small:
            return self.stream('{"title": "Probe topic words"}', None)
        done = signals.results_in(user)
        entry = {"t": time.time(), "user": text[-200:], "results": len(done),
                 "assistant": sum(m.get("role") == "assistant" for m in body["messages"])}
        last = text.rsplit("|", 1)[-1]
        if "SLOW" in last:
            run = lambda: self.stream(WORDS, None)
        elif "QUICK" in last or done:
            run = lambda: self.stream("Short answer.", None)
        elif "RUNTOOL" in last:
            run = lambda: self.stream("Running it. ", ("toolu_sleep" + str(len(self.requests)), "Bash", {
                "command": f"timeout 60 sleep {self.sleep_tag}", "description": "Wait a while"}))
        elif "WAITING" in last:
            run = lambda: self.silent()
        else:
            run = lambda: self.stream("Short answer.", None)
        self.record(entry, run)

    def silent(self):
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()
        for _ in range(400):
            self.wfile.write(b'event: ping\ndata: {"type": "ping"}\n\n')
            self.wfile.flush()
            time.sleep(0.05)


class CodexMock(Watched, signals.Mock):
    sleep_tag = None

    def do_GET(self):
        self.json({"object": "list", "data": [], "models": []})

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        items = body.get("input") or []
        users = [c.get("text", "") for i in items if i.get("type") == "message" and i.get("role") == "user"
                 for c in i.get("content", [])]
        entry = {"t": time.time(), "user": " | ".join(users[-3:])[-200:], "items": len(items)}
        tools = [t.get("name") for t in body.get("tools", [])]
        entry["tools"] = [t for t in tools if t]
        last = items[-1] if items else {}
        text = users[-1] if users else ""
        if "Do not answer the request" in text:
            return self.reply("Probe title")
        if str(last.get("type", "")).endswith("_output") or "QUICK" in text:
            run = lambda: self.reply("Short answer.")
        elif "RUNTOOL" in text:
            run = lambda: self.call(tools)
        elif "WAITING" in text:
            run = lambda: self.reply(WORDS, hold=20)
        else:
            run = lambda: self.reply(WORDS)
        self.record(entry, run)

    def ev(self, kind, **data):
        self.wfile.write(signals.sse(kind, {"type": kind} | data))
        self.wfile.flush()

    def head(self):
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()
        self.ev("response.created", response={"id": "resp_p", "status": "in_progress", "output": []})

    def complete(self, item):
        self.ev("response.output_item.done", output_index=0, item=item)
        self.ev("response.completed", response={"id": "resp_p", "status": "completed", "output": [item], "usage": {
            "input_tokens": 10, "input_tokens_details": None, "output_tokens": 5, "output_tokens_details": None,
            "total_tokens": 15}})

    def reply(self, words, hold=0):
        self.head()
        for _ in range(hold * 20):
            self.ev("response.in_progress", response={"id": "resp_p", "status": "in_progress", "output": []})
            time.sleep(0.05)
        msg = {"type": "message", "id": "msg_p", "role": "assistant", "content": []}
        self.ev("response.output_item.added", output_index=0, item=msg)
        for word in re.split(r"(?<= )", words):
            self.ev("response.output_text.delta", item_id="msg_p", output_index=0, content_index=0, delta=word + ("\n" if word.endswith("5 ") else ""))
            time.sleep(0.04)
        self.complete(msg | {"content": [{"type": "output_text", "text": words, "annotations": []}]})

    def call(self, tools):
        self.head()
        if "exec_command" in tools:
            name, args = "exec_command", {"cmd": f"sleep {self.sleep_tag}", "yield_time_ms": 30000}
        elif "shell_command" in tools:
            name, args = "shell_command", {"command": f"sleep {self.sleep_tag}", "timeout_ms": 60000}
        else:
            name, args = "shell", {"command": ["sleep", self.sleep_tag], "timeout_ms": 60000}
        item = {"type": "function_call", "id": "fc_p", "call_id": f"call_{len(self.requests)}", "name": name,
                "arguments": json.dumps(args)}
        self.ev("response.output_item.added", output_index=0, item=item)
        self.complete(item)


class Run:
    def __init__(self, harness, vim=False):
        self.harness = harness
        self.work = tempfile.mkdtemp(prefix="kei-", dir=TMP)
        self.cwd = os.path.join(self.work, "proj")
        self.home = os.path.join(self.work, "home")
        self.cfg = os.path.join(self.work, "cfg")
        for d in (self.cwd, self.home, self.cfg):
            os.makedirs(d)
        self.requests = []
        self.sleep_tag = f"31.{os.getpid()}"
        self.mock = signals.serve(ClaudeMock if harness == "claude" else CodexMock, requests=self.requests,
                                  sleep_tag=self.sleep_tag)
        port = self.mock.server_address[1]
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(SCRUB)}
        for k in list(self.env):
            if k.lower().endswith("_proxy"):
                del self.env[k]
        self.env |= {"HOME": self.home, "TMPDIR": self.work, "TERM": "xterm-256color", "COLORTERM": "truecolor",
                     "HTTPS_PROXY": "http://127.0.0.1:9", "HTTP_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1,localhost"}
        if harness == "claude":
            self.claude(port, vim)
        else:
            self.codex(port)
        self.marks, self.snaps, self.busy, self.osc, self.log = [], [], [], [], []
        self.screen = pyte.Screen(COLS, ROWS)
        self.stream = pyte.ByteStream(self.screen)
        self.lock = threading.Lock()
        self.stop, self.t0 = False, time.time()
        self.idle_word = "esc to interrupt"

    def claude(self, port, vim):
        self.argv = [shutil.which("claude")]
        config = {"hasCompletedOnboarding": True, "theme": "dark", "numStartups": 5,
                  "customApiKeyResponses": {"approved": [signals.KEY[-20:]], "rejected": []},
                  "projects": {self.cwd: {"hasTrustDialogAccepted": True, "hasCompletedProjectOnboarding": True}}}
        settings = {"tui": "fullscreen", "permissions": {"disableAutoMode": "disable", "allow": ["Bash"]}}
        if vim:
            config["editorMode"] = settings["editorMode"] = "vim"
        for name, data in ((".claude.json", config), ("settings.json", settings)):
            with open(os.path.join(self.cfg, name), "w") as f:
                json.dump(data, f)
        self.env |= {"CLAUDE_CONFIG_DIR": self.cfg, "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{port}",
                     "ANTHROPIC_API_KEY": signals.KEY, "DISABLE_AUTOUPDATER": "1", "DISABLE_TELEMETRY": "1",
                     "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1"}

    def codex(self, port):
        self.argv = [shutil.which("codex")]
        with open(os.path.join(self.cfg, "config.toml"), "w") as f:
            f.write(f'''model = "gpt-5-codex"
model_provider = "mock"
approval_policy = "never"
sandbox_mode = "danger-full-access"
check_for_update_on_startup = false
[model_providers.mock]
name = "mock"
base_url = "http://127.0.0.1:{port}/v1"
wire_api = "responses"
env_key = "PROBE_MOCK_KEY"
supports_websockets = false
[analytics]
enabled = false
[notice]
hide_full_access_warning = true
[projects."{self.cwd}"]
trust_level = "trusted"
''')
        self.env |= {"CODEX_HOME": self.cfg, "PROBE_MOCK_KEY": "probe"}

    def spawn(self):
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(self.cwd)
            os.execvpe(self.argv[0], self.argv, self.env)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        threading.Thread(target=self.reader, daemon=True).start()

    def rel(self, t=None):
        return round((t or time.time()) - self.t0, 2)

    def reader(self):
        tail = b""
        answers = {"da1": True, "xtversion": signals.KAMPR_XTV, "osc7501": True}
        while not self.stop:
            if not select.select([self.fd], [], [], 0.05)[0]:
                continue
            try:
                chunk = os.read(self.fd, 65536)
            except OSError:
                return
            if not chunk:
                return
            with self.lock:
                self.log.append(chunk)
                try:
                    self.stream.feed(signals.APC.sub(b"", chunk))
                except Exception as e:
                    self.marks.append((self.rel(), f"pyte {e!r}"))
                busy = self.idle_word in "\n".join(self.screen.display)
            if not self.busy or self.busy[-1][1] != busy:
                self.busy.append((self.rel(), busy))
            scan = tail + chunk
            for m in re.finditer(rb"\x1b\]7501;(state[^\x07\x1b]*)", scan):
                if m.end() > len(tail):
                    self.osc.append((self.rel(), m.group(1).decode()))
            found = sorted((m.start(), kind, m) for kind, rx in signals.QUERIES for m in rx.finditer(scan) if m.end() > len(tail))
            for _, kind, m in found:
                reply = signals.answer(kind, m, answers, self.screen)
                if reply is None and kind == "osc-colour":
                    reply = m.group()[:4].replace(b";", b"") + b";rgb:1111/1111/1111\x1b\\"
                if reply:
                    os.write(self.fd, reply)
            tail = scan[-256:]

    def write(self, data, note=None):
        self.marks.append((self.rel(), note or repr(data)))
        os.write(self.fd, data)

    def type(self, text):
        for ch in text:
            os.write(self.fd, ch.encode())
            time.sleep(0.02)

    def submit(self, text):
        self.type(text)
        time.sleep(0.5)
        self.write(b"\r", f"submit {text!r}")

    def text(self):
        with self.lock:
            return "\n".join(l.rstrip() for l in self.screen.display)

    def snap(self, name):
        self.snaps.append((self.rel(), name, self.text(), (self.screen.cursor.x, self.screen.cursor.y)))

    def until(self, key, secs=20):
        end = time.time() + secs
        while time.time() < end:
            if key in self.text():
                return True
            time.sleep(0.02)
        self.marks.append((self.rel(), f"NEVER SAW {key!r}"))
        return False

    def sleeping(self):
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                argv = open(f"/proc/{pid}/cmdline", "rb").read().split(b"\0")
            except OSError:
                continue
            if argv[:2] == [b"sleep", self.sleep_tag.encode()]:
                return int(pid)
        return None

    def reap(self):
        """Codex leaves an app-server daemon and its update loop running out of CODEX_HOME."""
        for _ in range(2):
            for pid in filter(str.isdigit, os.listdir("/proc")):
                try:
                    if self.work.encode() + b"/" in open(f"/proc/{pid}/cmdline", "rb").read() and int(pid) != os.getpid():
                        os.kill(int(pid), signal.SIGKILL)
                except OSError:
                    pass
            time.sleep(0.5)
        if pid := self.sleeping():
            os.kill(pid, signal.SIGKILL)
        self.mock.shutdown()
        shutil.rmtree(self.work, ignore_errors=True)

    def boot(self):
        self.until("❯" if self.harness == "claude" else "›", 30)
        time.sleep(4 if self.harness == "claude" else 5)
        self.snap("boot")

    def close(self):
        self.stop = True
        for sig in (signal.SIGTERM, signal.SIGKILL):
            try:
                os.kill(self.pid, sig)
            except (OSError, AttributeError):
                pass
            time.sleep(0.8)
        try:
            os.waitpid(self.pid, os.WNOHANG)
        except (OSError, AttributeError):
            pass
        self.reap()


DRAFT = "half typed draft"


def streaming(r, prompt="SLOW go"):
    r.submit(prompt)
    r.until("word12 ", 20)
    time.sleep(1)


def escapes(r, *gaps):
    r.snap("before esc")
    r.write(ESC, "ESC")
    for gap in gaps:
        time.sleep(gap)
        if gap >= 0.5:
            r.snap("before next esc")
        r.write(ESC, f"ESC +{gap}")
    time.sleep(0.4)
    r.snap("0.4 s after")
    time.sleep(3)
    r.snap("3.4 s after")


def follow(r, text="QUICK after"):
    r.submit(text)
    time.sleep(3)
    r.snap("follow-up sent")


def a_stream(r):
    streaming(r); escapes(r); follow(r)


def a_waiting(r):
    r.submit("WAITING go"); time.sleep(3); escapes(r); follow(r)


def waiting(r):
    r.submit("WAITING go"); time.sleep(3)


def a_waiting_draft(r):
    waiting(r); r.type(DRAFT); time.sleep(0.6); escapes(r)


def a_waiting_queued(r):
    waiting(r); r.submit("QUICK queued one"); time.sleep(1.2); escapes(r); time.sleep(3); r.snap("6.4 s after")


def a_waiting_100ms(r):
    waiting(r); escapes(r, 0.1)


def a_waiting_1s(r):
    waiting(r); escapes(r, 1.0)


def a_tool(r):
    r.submit("RUNTOOL go")
    end = time.time() + 20
    while not (pid := r.sleeping()) and time.time() < end:
        time.sleep(0.05)
    r.marks.append((r.rel(), f"sleep process {pid}"))
    time.sleep(2)
    r.snap("before esc")
    r.write(ESC, "ESC")
    t = time.time()
    while r.sleeping() and time.time() - t < 10:
        time.sleep(0.02)
    r.marks.append((r.rel(), f"sleep process {'still alive' if r.sleeping() else 'gone'} {time.time() - t:.2f}s after esc"))
    time.sleep(3)
    r.snap("after esc")
    follow(r)


def b_draft(r):
    streaming(r); r.type(DRAFT); time.sleep(0.6); escapes(r)


def b_draft_100ms(r):
    streaming(r); r.type(DRAFT); time.sleep(0.6); escapes(r, 0.1)


def b_draft_twice(r):
    streaming(r); r.type(DRAFT); time.sleep(0.6); escapes(r, 1.0)


def queued(r, prompt="SLOW go", key=b"\r"):
    if prompt.startswith("RUNTOOL"):
        r.submit(prompt)
        end = time.time() + 20
        while not r.sleeping() and time.time() < end:
            time.sleep(0.05)
        time.sleep(1)
    else:
        streaming(r, prompt)
    r.type("QUICK queued one")
    time.sleep(0.5)
    r.write(key, f"queue with {key!r}")
    time.sleep(1.2)


def c_queued(r):
    queued(r); escapes(r); time.sleep(3); r.snap("6.4 s after")


def c_queued_tool(r):
    queued(r, "RUNTOOL go"); escapes(r); r.marks.append((r.rel(), f"sleep alive: {r.sleeping()}")); time.sleep(3); r.snap("6.4 s after")


def c_queued_twice(r):
    queued(r); escapes(r, 1.0); time.sleep(3); r.snap("6.4 s after")


def c_queued_draft(r):
    queued(r); r.type(DRAFT); time.sleep(0.6); escapes(r); time.sleep(3); r.snap("6.4 s after")


def c_queued_slow(r):
    """A queued message whose own turn is long, behind a shell tool."""
    r.submit("RUNTOOL go")
    end = time.time() + 20
    while not r.sleeping() and time.time() < end:
        time.sleep(0.05)
    time.sleep(1)
    r.type("SLOW queued two")
    time.sleep(0.5)
    r.write(b"\r", "queue")
    time.sleep(1.2)
    escapes(r, 2.0)


def c_tab_draft(r):
    queued(r, key=b"\t"); r.type(DRAFT); time.sleep(0.6); escapes(r)


def c_tab(r):
    queued(r, key=b"\t"); escapes(r); time.sleep(3); r.snap("6.4 s after")


def d_1s(r):
    streaming(r); escapes(r, 1.0); follow(r)


def d_100ms(r):
    streaming(r); escapes(r, 0.1); follow(r)


def idle(r):
    r.submit("QUICK first"); r.until("Short answer.", 15); time.sleep(3)


def e_empty(r):
    idle(r); escapes(r); follow(r)


def e_empty_1s(r):
    idle(r); escapes(r, 1.0)


def e_empty_100ms(r):
    idle(r); escapes(r, 0.1)


def e_draft(r):
    idle(r); r.type(DRAFT); time.sleep(0.6); escapes(r)


def e_draft_1s(r):
    idle(r); r.type(DRAFT); time.sleep(0.6); escapes(r, 1.0)


def e_draft_100ms(r):
    idle(r); r.type(DRAFT); time.sleep(0.6); escapes(r, 0.1)


def f_vim(r):
    streaming(r); escapes(r, 1.0); follow(r, "iQUICK after")


def f_vim_one(r):
    streaming(r); escapes(r)


def f_vim_draft(r):
    streaming(r); r.type(DRAFT); time.sleep(0.6); escapes(r, 1.0)


CASES = {f.__name__: f for f in (a_stream, a_waiting, a_waiting_draft, a_waiting_queued, a_waiting_100ms,
                                 a_waiting_1s, a_tool, b_draft, b_draft_100ms, b_draft_twice, c_queued, c_queued_tool, c_queued_twice,
                                 c_queued_draft, c_queued_slow, c_tab, c_tab_draft, d_1s, d_100ms, e_empty, e_empty_1s, e_empty_100ms, e_draft,
                                 e_draft_1s, e_draft_100ms, f_vim, f_vim_one, f_vim_draft)}
CLAUDE_ONLY, CODEX_ONLY = {"f_vim", "f_vim_one", "f_vim_draft"}, {"c_tab", "c_tab_draft"}


def report(r, case):
    print(f"\n=== {r.harness} {case}")
    for t, what in r.marks:
        print(f"  {t:7.2f} {what}")
    print("  esc-to-interrupt on screen:", r.busy)
    print("  osc7501:", [o for o in r.osc][-12:])
    for q in r.requests:
        print(f"  request {r.rel(q['t'])} " + " ".join(f"{k}={r.rel(q[k])}" for k in ("cut", "ended") if k in q)
              + f" user={q['user']!r} " + " ".join(f"{k}={q[k]}" for k in ("results", "assistant", "items") if k in q))
    for t, name, text, cur in r.snaps:
        lines = [l for l in text.split("\n") if l.strip() and not re.match(r"^\W*word\d+ ", l)]
        print(f"  --- {name} @ {t} cursor {cur}")
        print("\n".join("      " + l for l in lines[-14:]))


def one(harness, case):
    r = Run(harness, vim=case.startswith("f_vim"))
    r.spawn()
    try:
        r.boot()
        CASES[case](r)
    finally:
        r.close()
        report(r, case)


def herdr(harness):
    """The turn stopped by herdr's own Escape key, its agent_status polled every 30 ms."""
    sys.argv = sys.argv[:1]
    nh = load("native_host", "native-host.py")
    r = Run(harness)
    h = nh.session("kampr-probe-esc")
    samples, stop = [], []

    def poll():
        last = None
        while not stop:
            try:
                p = h.pane("w1:p1")
                state = (p.get("agent"), p.get("agent_status"))
            except (OSError, KeyError, TypeError):
                state = "gone"
            if state != last:
                samples.append((r.rel(), state))
                last = state
            time.sleep(0.03)

    def shot(name):
        samples.append((r.rel(), name + "\n" + "\n".join("      " + l for l in h.text("w1:p1").split("\n") if l.strip()
                                                         and not re.match(r"^\W*word\d+ ", l))[-1400:]))

    def wait(text, secs=30):
        end = time.time() + secs
        while text not in h.text("w1:p1") and time.time() < end:
            time.sleep(0.1)

    def key(k):
        samples.append((r.rel(), f"send_keys {k}: {h('pane.send_keys', pane_id='w1:p1', keys=[k])}"))

    try:
        launcher = os.path.join(r.work, "go")
        with open(launcher, "w") as f:
            f.write("#!/usr/bin/env python3\nimport os\nos.chdir(%r)\nos.execve(%r, [%r], %r | {k: v for k, v in os.environ.items() if k.startswith('HERDR_')})\n"
                    % (r.cwd, r.argv[0], harness, {k: v for k, v in r.env.items() if not k.startswith("HERDR_")}))
        threading.Thread(target=poll, daemon=True).start()
        h.type("w1:p1", f"exec python3 {launcher}")
        wait("❯" if harness == "claude" else "gpt-5-codex default")
        time.sleep(6)
        shot("boot")
        for prompt, when in (("SLOW go", "word20 "), ("QUICK go", "Short answer.")):
            h("pane.send_text", pane_id="w1:p1", text=prompt)
            time.sleep(0.6)
            key("Enter")
            wait(when)
            time.sleep(1.5)
            shot("before Escape")
            key("Escape")
            time.sleep(5)
            shot("5 s after Escape")
    finally:
        stop.append(1)
        h.stop()
        for t, s in samples:
            print(f"  {t:7.2f} {s}")
        for q in r.requests:
            print("  request", r.rel(q["t"]), {k: r.rel(q[k]) for k in ("cut", "ended") if k in q}, repr(q["user"]))
        r.reap()
        shutil.rmtree(nh.WORK, ignore_errors=True)


def matrix(harnesses, names):
    jobs = [(h, c) for h in harnesses for c in (names or CASES)
            if not (h == "codex" and c in CLAUDE_ONLY or h == "claude" and c in CODEX_ONLY)]
    width, running = int(os.environ.get("KEI_PARALLEL", "5")), []
    while jobs or running:
        while jobs and len(running) < width:
            running.append(subprocess.Popen([sys.executable, os.path.abspath(__file__), "one", *jobs.pop(0)],
                                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True))
        for p in running[:]:
            if p.poll() is not None or select.select([p.stdout], [], [], 0)[0]:
                print(p.communicate()[0], flush=True)
                running.remove(p)
        time.sleep(0.2)


def main():
    if sys.argv[1] == "one":
        one(sys.argv[2], sys.argv[3])
    elif sys.argv[1] == "herdr":
        herdr(sys.argv[2])
    else:
        rest = sys.argv[2:]
        harnesses = [a for a in rest if a in ("claude", "codex")] or ["claude", "codex"]
        matrix(harnesses, [a for a in rest if a in CASES])


if __name__ == "__main__":
    main()
