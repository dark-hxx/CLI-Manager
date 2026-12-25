"""Windows loopback integration: python smoke.py tap-code-server.exe [tap-code-bridge.exe].

Only the server executable is copied, not its configuration or any companion.
All credentials are transient. Never echo child output, RPC payloads or HTTP bodies.
"""
import argparse
import ctypes
import hashlib
import http.client
import json
import os
import queue
import re
import secrets
import select
import shutil
import socket
import socketserver
import struct
import subprocess
import tempfile
import threading
import time
import uuid
from ctypes import wintypes as wt
from pathlib import Path


def check(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def isolated_env(root):
    windows = Path(os.environ["SystemRoot"])
    system = windows / "System32"
    env = {k: str(root) for k in ("APPDATA", "LOCALAPPDATA", "USERPROFILE", "HOME", "TMP", "TEMP")}
    env.update(SystemRoot=str(windows), WINDIR=str(windows), COMSPEC=str(system / "cmd.exe"),
               PATHEXT=".EXE;.COM;.BAT;.CMD", PATH=os.pathsep.join(map(str, (system, windows))))
    return env


class Job:
    """Track just our descendants (including ConPTY); never kill by name."""
    def __init__(self):
        self.win = ctypes.WinDLL("kernel32", use_last_error=True)
        self.win.CreateJobObjectW.restype = wt.HANDLE
        self.win.OpenProcess.restype = wt.HANDLE
        self.handle = wt.HANDLE(self.win.CreateJobObjectW(None, None))
        check(self.handle, "create isolated job")
        self.processes = []

    def spawn(self, args, cwd, env, rpc=True):
        channel = subprocess.PIPE if rpc else subprocess.DEVNULL
        proc = subprocess.Popen(args, cwd=cwd, env=env, creationflags=subprocess.CREATE_NO_WINDOW,
                                stdin=channel, stdout=channel, stderr=subprocess.DEVNULL)
        self.processes.append(proc)
        check(self.win.AssignProcessToJobObject(self.handle, wt.HANDLE(int(proc._handle))),
              "assign isolated job")
        return proc

    def pids(self, executable):
        # JOBOBJECT_BASIC_PROCESS_ID_LIST: 2 DWORDs, then an array of ULONG_PTR.
        buf = ctypes.create_string_buffer(8 + 128 * ctypes.sizeof(ctypes.c_size_t))
        check(self.win.QueryInformationJobObject(self.handle, 3, buf, len(buf), None),
              "enumerate isolated job")
        count = wt.DWORD.from_buffer(buf, 4).value
        result = []
        for pid in (ctypes.c_size_t * count).from_buffer(buf, 8):
            handle = wt.HANDLE(self.win.OpenProcess(0x1000, False, pid))
            if not handle:
                continue
            try:
                name = ctypes.create_unicode_buffer(1024)
                length = wt.DWORD(len(name))
                if self.win.QueryFullProcessImageNameW(handle, 0, name, ctypes.byref(length)):
                    if Path(name.value).name.lower() == executable.lower():
                        result.append(pid)
            finally:
                self.win.CloseHandle(handle)
        return result

    def close(self):
        self.win.TerminateJobObject(self.handle, 0)
        for proc in self.processes:
            if proc.poll() is None:
                proc.kill()
            proc.wait(5)
            if proc.stdin:
                proc.stdin.close()
                proc.stdout.close()
        self.win.CloseHandle(self.handle)


class Core:
    def __init__(self, root, exe, env, job):
        copied = shutil.copyfile(exe, root / "tap-code-server.exe")
        args = [copied, "--data-dir", root / "data"]
        result = subprocess.run([*args, "token", "create", "--days", "1", "--label", "QA", "--plain"],
                                cwd=root, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, timeout=8, check=True,
                                creationflags=subprocess.CREATE_NO_WINDOW)
        self.token = result.stdout.decode("ascii").strip()
        check(self.token and self.token.isprintable(), "create isolated token")
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            self.port = sock.getsockname()[1]
        host = f"127.0.0.1:{self.port}"
        self.proc = job.spawn([*args, "serve", "--listen", host], root, env, rpc=False)
        until = time.monotonic() + 10
        while True:
            try:
                info = self.api("info")
                break
            except ConnectionError:
                check(time.monotonic() < until, "server startup")
                time.sleep(.1)
        check(info["protocolVersion"] == 1, "Core protocol")
        check(info.get("listenAddress") == host, "Core reports its bound address")
        check(any(agent["id"] == "shell" and agent["available"] for agent in info["agents"]),
              "shell available")
        check(self.api("projects") == [] and self.api("sessions") == [], "empty isolated data")
        project = root / "sample"
        project.mkdir()
        self.project = self.api("projects", {"name": "QA", "path": str(project)})["id"]
        print("Core v1: fresh data, loopback authentication and project OK")

    def api(self, path, body=None, *, token=None, revoked=False):
        check(self.proc.poll() is None, "isolated Core not running")
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=4)
        try:
            headers = {"Content-Type": "application/json"}
            if not path.startswith("pair/"):
                headers["Authorization"] = "Bearer " + (self.token if token is None else token)
            conn.request("GET" if body is None else "POST", "/api/v1/" + path,
                         None if body is None else json.dumps(body), headers)
            response = conn.getresponse()
            if revoked:
                check(response.status in (401, 403), "revocation enforcement")
                return None
            check(200 <= response.status < 300, f"Core HTTP {response.status}")
            payload = response.read(2_097_152)
            return json.loads(payload) if payload else None
        finally:
            conn.close()

    def current(self):
        rows = self.api("sessions")
        check(len(rows) == 1, "expected one session")
        row = rows[0]
        check(row["projectId"] == self.project and row["agent"] == "shell", "session binding")
        check(re.fullmatch("[a-zA-Z0-9_-]+", row["id"]), "session id")
        check(row["status"] == "running", "shell running")
        return "sessions/" + row["id"], row.get("restartEnds")

    def exited(self, path):
        until = time.monotonic() + 5
        while (status := self.api(path)["status"]) != "exited":
            check(time.monotonic() < until, "session did not exit: " + status)
            time.sleep(.1)


class Bridge:
    def __init__(self, job, plugin, cwd, env, command=None, binding=1):
        args = [plugin]
        if command:
            args.extend(["--clim-terminal-v1", command, "92", "28"])
            env = dict(env, CLIM_PROJECT_BINDING=str(binding))
        self.proc = job.spawn(args, cwd, env)
        self.messages = queue.Queue(256)
        self.request_id = 0
        threading.Thread(target=self.read, args=(command,), daemon=True).start()

    def read(self, terminal):
        stream = self.proc.stdout
        try:
            while True:
                if terminal:
                    tag, length = struct.unpack(">cI", stream.read(5))
                    check(length <= 65536, "terminal frame too long")
                    payload = stream.read(length)
                    check(len(payload) == length, "short terminal frame")
                    self.messages.put((tag, payload), timeout=3)
                else:
                    self.messages.put(json.loads(stream.readline(65537)), timeout=3)
        except (ValueError, RuntimeError, struct.error, OSError, queue.Full):
            self.messages.put(None)

    def receive(self, step, timeout=8):
        try:
            msg = self.messages.get(timeout=max(0, timeout))
        except queue.Empty:
            raise RuntimeError("timeout: " + step) from None
        check(msg is not None, "unexpected plugin EOF: " + step)
        return msg

    def write(self, payload):
        self.proc.stdin.write(payload)
        self.proc.stdin.flush()

    def rpc(self, method, **params):
        self.request_id += 1
        request = dict(jsonrpc="2.0", id=self.request_id, method=method, params=params)
        self.write(json.dumps(request).encode() + b"\n")
        reply = self.receive(method)
        check(reply["id"] == self.request_id and "result" in reply, "RPC " + method)
        return reply["result"]

    def panel(self, action, **fields):
        result = self.rpc("panelAction", action=action, binding=1, **fields)
        check(isinstance(result, dict) and result.get("service") == "panel", "panel " + action)
        board = result.get("live", {}).get("dashboard")
        check(board and result["title"]=="Tap Code", "unexpected submenu after " + action)
        if board:
            sections = board["sections"]
            items = [item for section in sections for item in section["items"]]
            expected = [a["id"] for a in result["actions"] + result["live"]["controls"]]
            check(not set(items).intersection({"status","impact","project","projects","sync.apply","sessions","history","workspace.route"}), "legacy navigation")
            check(len(items) <= 56, "dashboard capacity")
            check(len(items) == len(set(items)) and sorted(items) == sorted(expected), "complete dashboard")
            check(sum(bool(s.get("qr")) for s in sections) == bool(result.get("qr")), "one QR slot")
            check(result["live"].get("poll") not in items, "poll is not a button")
        return result

    def frame(self, tag, data=b""):
        self.write(struct.pack(">cI", tag, len(data)) + data)

    def wait_for(self, frame, step):
        until = time.monotonic() + 8
        while self.receive(step, until - time.monotonic()) != frame:
            check(time.monotonic() < until, step)

    def ready(self):
        check(self.receive("handshake") == (b"H", b""), "terminal handshake")
        self.wait_for((b"C", b"\1"), "control grant")

    def expect(self, marker, step):
        until = time.monotonic() + 8
        output = bytearray()
        while marker not in output:
            check(time.monotonic() < until and len(output) < 1 << 20, "missing " + step)
            tag, payload = self.receive(step, until - time.monotonic())
            if tag == b"O":
                output.extend(payload)
        return bytes(output)

    def finish(self, tag):
        self.frame(tag)
        check(self.proc.wait(5) == 0, "terminal close")


class DropLink(socketserver.BaseRequestHandler):
    """Transparent loopback relay. Drop only the first QA terminal, not Core."""
    def handle(self):
        client = self.request
        try:
            with socket.create_connection(("127.0.0.1", self.server.port), 5) as upstream:
                terminal = False
                withheld = b""
                while True:
                    for source in select.select([client, upstream], [], [])[0]:
                        data = source.recv(65536)
                        if not data:
                            return
                        if source is client:
                            upstream.sendall(data)
                            continue
                        if data.startswith(b"HTTP/1.1 101"):
                            terminal = True
                        marker = self.server.interrupt
                        if terminal and marker:
                            # Hold the ACK and close only after the test command
                            # has actually run. Never persist or log the payload.
                            withheld = (withheld + data)[-65536:]
                            if marker in withheld:
                                self.server.interrupt = None
                                return
                        else:
                            client.sendall(data)
        except OSError:
            return


def reconnect(shell, relay, marker):
    relay.interrupt = b"LOST_" + marker
    shell.frame(b"I", b"set /a FD_COUNT+=1 & echo LOST_%FD_QA%\r")
    shell.wait_for((b"C", b"\0"), "disconnect")
    replay = shell.expect(b"LOST_" + marker, "missing output after reconnect")
    check(relay.interrupt is None and b"FIRST_" + marker not in replay, "cursor continuity")
    check(b"Unconfirmed input" in replay, "notify uncertain delivery")
    shell.wait_for((b"C", b"\1"), "automatic reacquire")
    shell.frame(b"I", b"echo COUNT_%FD_COUNT%_OK\r")
    shell.expect(b"COUNT_1_OK", "unacknowledged input not repeated")
    print("Interrupted WebSocket: cursor recovery, one execution despite lost ACK OK")


def pairing(core, rpc):
    # Simulate the mobile wire protocol only. The QR host is a placeholder;
    # the HTTP client always connects to the isolated loopback Core.
    settings = rpc.panel("home")
    check(not any(a["id"] == "device.pair" for a in settings["actions"]), "no QR from loopback")
    invalid = rpc.panel("mobile", text="https://127.0.0.1")
    check(not invalid.get("qr") and "HTTPS" in invalid["body"], "reject local mobile address")
    rpc.panel("home")
    panel = rpc.panel("mobile", text="https://qa.invalid")
    match = re.fullmatch(r"https://qa\.invalid/#/pair/([a-f0-9]{32})", panel.get("qr") or "")
    check(match, "pair QR")
    code = match.group(1)
    refresh = next(a["id"] for a in panel["actions"] if a["id"].startswith("device.refresh."))
    secret = secrets.token_hex(32)
    digest = hashlib.sha256(secret.encode()).digest()
    digits = f"{int.from_bytes(digest[:2], 'big') % 10000:04}"
    name = "QA-Phone"
    core.api("pair/claim", dict(code=code, name=name, verifier=digest.hex()))
    poll = panel["live"]["poll"]
    check(poll.startswith("device.poll.") and panel["live"]["expiresAt"] > time.time()*1000, "live pairing")
    review = rpc.panel(poll)
    check(any(digits in s["body"] and name in s["body"] for s in review["live"]["dashboard"]["sections"]), "pairing confirmation")
    approve = next(a for a in review["actions"] if a["id"].startswith("device.day."))
    check(approve["confirm"], "device grant requires confirmation")
    rpc.panel(approve["id"])
    issued = core.api("pair/collect", dict(code=code, secret=secret))
    check(issued["state"] == "approved" and issued["token"] != core.token, "device grant")
    mobile = issued["token"]
    check(core.api("projects", token=mobile)[0]["id"] == core.project, "device access")
    devices = rpc.panel(refresh)
    revoke = next(a for a in devices["actions"] if a["id"].startswith("device.revoke.") and name in a["label"])
    check(revoke["confirm"], "revocation requires confirmation")
    rpc.panel(revoke["id"])
    core.api("projects", token=mobile, revoked=True)
    check(core.api("projects")[0]["id"] == core.project, "desktop remains authorized")
    print("Simulated phone: QR payload, claim, number match, 1-day grant, collect and revoke OK")


def stub_codex(root, env):
    """Never launch the user's CLI. The stub proves the selected Profile reaches the child."""
    stub = root / "bin"
    stub.mkdir()
    env["PATH"] = str(stub) + os.pathsep + env["PATH"]
    env["CODEX_HOME"] = str(root / ".codex")
    (stub / "codex.cmd").write_text(
        '@echo off\nif "%1"=="--version" (echo codex-cli 0.179.0 & exit /b)\n'
        'if "%FD_TEST_PROFILE%"=="example" echo matched>"%USERPROFILE%\\matched"\n'
        'if "%FD_TEST_PROFILE%"=="second" echo switched>"%USERPROFILE%\\switched"\n'
        'echo PROFILE_READY_%FD_TEST_PROFILE%\nset /p dummy=\n')


def exercise_resume(core, rpc, root, path):
    codex = next(a for a in core.api("info")["agents"] if a["id"] == "codex")
    check(Path(codex["executable"]).resolve() == (root / "bin/codex.cmd").resolve(), "isolated stub")
    native = str(uuid.uuid4())
    date = "2026-12-25T10:00:00Z"
    rollout = root / ".codex/sessions/2026/12/25"
    rollout.mkdir(parents=True, exist_ok=True)
    entries = [("session_meta", dict(id=native, cwd=path, timestamp=date, source="cli", originator="codex_cli_rs")),
               ("event_msg", dict(type="user_message", message="QA"))]
    (rollout / f"rollout-2026-12-25T10-00-00-{native}.jsonl").write_text(
        "".join(json.dumps(dict(timestamp=date, type=k, payload=v)) + "\n" for k, v in entries))
    profile = core.api("agents/codex/profiles", dict(name="QA", env=[dict(name="FD_TEST_PROFILE", value="example")]))
    second = core.api("agents/codex/profiles", dict(name="QA2", env=[dict(name="FD_TEST_PROFILE", value="second")]))
    rpc.panel("home")
    for provider, choice in [(72, profile), (84, second)]:
        board = rpc.panel("route.codex", text="p." + choice["id"])
        check(any(a["id"] == "workspace.route.codex" and a["confirm"] for a in board["actions"]), "map consent")
        board = rpc.panel("workspace.route.codex", exchange=[dict(id=1, codex=dict(id=provider, name="Fixture"))])
        check(any(a["id"] == "route.codex" and a["selected"] == "follow" for a in board["live"]["controls"]), "follow selected")

    def resume(provider):
        board = rpc.panel("home")
        if any(a["id"] == "board.history" for a in board["actions"]):
            board = rpc.panel("board.history")
        check(any(a["id"] == "history.0" for a in board["actions"]), "history card")
        rpc.panel("history.0")
        rpc.panel("workspace.resume", exchange=[dict(id=1, codex=dict(id=provider))])
        return [s for s in core.api("sessions") if s.get("agentSessionId") == native and s["status"] == "running"]

    check(not resume(13), "unmapped provider must not launch")
    for provider, choice, marker in [(72, profile, "matched"), (84, second, "switched")]:
        current = resume(provider)
        until = time.monotonic() + 6
        while not (root / marker).exists():
            check(time.monotonic() < until, "profile missing in CLI: " + marker)
            time.sleep(.1)
        check(len(current) == 1 and current[0]["profile"] == choice["id"], "provider route mismatch")
        repeated = resume(84 if provider == 72 else 72)
        check(len(repeated)==1 and repeated[0]["id"]==current[0]["id"], "running session was restarted")
        session = "sessions/" + current[0]["id"]
        core.api(session + "/terminate", {})
        core.exited(session)
    print("Native history: blocked missing mapping, followed two CLI profiles and reused live sessions OK")
    return profile["id"], second["id"]


def exercise(core, plugin, job, cwd, env, relay):
    def open_bridge(command=None):
        return Bridge(job, plugin, cwd, env, command)

    rpc = open_bridge()
    manifest = json.loads(Path(__file__).with_name("plugin.json").read_text(encoding="utf8"))
    rpc.rpc("initialize", apiVersion=1, id="fardock.tap-code", version=manifest["version"])
    def language(locale):
        rpc.rpc("hostContext", apiVersion=1, hostVersion="1.5.7", platform="windows",
                available=[], unavailable=[], granted=[],
                presentation=dict(locale=locale, light=False, iconStyle="modern", fontFamily="default",
                                  fontSize=13, buttonHeight=28, buttonRadius=8, buttonGap=6, colors={}))
    language("en-US")
    english = rpc.rpc("executeCommand", command="manage", settings={}, binding=1)
    check(english["live"]["dashboard"]["sections"][0]["title"] in ("Connect to Tap Code", "Local Core detected"), "localized discovery")
    language("zh-CN")
    initial = rpc.rpc("executeCommand", command="manage", settings={}, binding=1)
    check(not (cwd / "connection.dpapi").exists(), "discovery must not log in")
    check(any(a["id"] == "manual" for a in initial["actions"]), "manual fallback")
    check(all(a["confirm"] for a in initial["actions"] if a["id"] == "authorize"), "explicit grant")
    check(any(a["id"] == "component.check" and a["confirm"] for a in initial["actions"]), "update entry")
    response = rpc.rpc("panelAction", action="component.check", binding=1, component=True)
    check(response == {"service": "githubRelease", "repository": "tapaixx/tapcode", "asset": None}, "plugin chooses release source")
    index = cwd / "releases.json"
    index.write_text(json.dumps([dict(draft=False, tag_name="core-pre-0.0.4",
                                      assets=[dict(name="tap-code-core-pre-0.0.4-windows-x64.zip")])]), encoding="utf8")
    result = rpc.rpc("releaseFile", path=str(index.resolve()))
    check("GitHub pre-0.0.4" in result["live"]["dashboard"]["sections"][0]["body"], "plugin parses release file")
    check(rpc.rpc("releaseFile", path=str(index.resolve())) == "Stale operation", "release callback consumed once")
    rpc.rpc("panelAction", action="component.check", binding=1, component=True)
    failed = rpc.rpc("releaseFile", error="Test download failure")
    check("Test download failure" in failed["live"]["dashboard"]["sections"][0]["body"], "download failure remains inline")
    manual = rpc.panel("manual")
    check(not any(a["id"] == "authorize" for a in manual["actions"]), "manual must not offer a local grant")
    check(not (cwd / "connection.dpapi").exists(), "manual navigation has no side effects")
    rpc.panel("base", text=f"http://127.0.0.1:{relay.server_address[1]}")
    bad = rpc.panel("token", text="invalid-device-token")
    check(not (cwd / "connection.dpapi").exists() and "invalid-device-token" not in str(bad), "invalid login")
    check("令牌" in str(bad), "bad token feedback")
    rpc.panel("token", text=core.token)
    protected = (cwd / "connection.dpapi").read_bytes()
    check(protected and core.token.encode() not in protected, "protected token")
    selected = rpc.panel("bind.project",text="p.0")
    check(any(a["id"]=="bind.apply" and a["confirm"] for a in selected["actions"]), "explicit binding")
    profiles = rpc.panel("bind.apply")
    check(profiles["live"]["boundProjects"] == [1], "binding visible to host picker")
    for agent in ("codex", "claude"):
        check(any(a["id"]=="route."+agent for a in profiles["live"]["controls"]), "profile dropdown")
        check(not any(a["id"].startswith("workspace.import.") for a in profiles["actions"]), "no import into relay")
        profiles = rpc.panel("route."+agent, text="auto")
        check(any(a["id"]=="route."+agent and a["selected"]=="auto" for a in profiles["live"]["controls"]), "explicit default applied")
    rpc.panel("home")
    history = rpc.panel("board.history")
    check(any("历史" in section["title"] for section in history["live"]["dashboard"]["sections"]), "inline project history")
    rpc.panel("board.active")
    unrelated = Bridge(job, plugin, cwd, env, "shell", binding=2)
    unrelated.wait_for((b"C", b"\0"), "unbound project must be read-only")
    check(unrelated.proc.wait(5) == 0 and core.api("sessions") == [], "cross-project isolation")
    shell = open_bridge("shell")
    shell.ready()
    path, restart = core.current()
    impact = rpc.panel("home")
    check(f"重启即结束：{int(bool(restart))}" in impact["live"]["dashboard"]["sections"][0]["body"], "restart impact")
    rpc.panel("home")
    pids = job.pids("cmd.exe")
    check(len(pids) == 1, "one cmd process")
    print(f"RPC binding, live shell and control OK; restartEnds={restart}")
    marker = secrets.token_hex(8).encode()
    shell.frame(b"I", b"set FD_QA=" + marker + b"\r")
    shell.frame(b"I", b"echo FIRST_%FD_QA%\r")
    shell.expect(b"FIRST_" + marker, "cmd state")
    reconnect(shell, relay, marker)
    shell.frame(b"R", struct.pack(">HH", 137, 39))
    time.sleep(.5)
    shell.frame(b"I", b"mode con\r")
    shell.frame(b"I", b"echo GRID_%FD_QA%\r")
    grid = shell.expect(b"GRID_" + marker, "resize")
    # ConPTY inserts cursor positioning sequences between localized labels and values.
    grid = re.sub(rb"\x1b\[[0-9;?]*[a-zA-Z]", b" ", grid)
    check(re.search(rb"\b39\b\D+\b137\b", grid), "mode con grid")
    shell.finish(b"D")
    check(core.current()[0] == path and job.pids("cmd.exe") == pids, "detach without restart")
    rpc.panel("home")
    rpc.panel("session.0")
    # With no current owner even an explicit T from a viewer must only detach.
    observer = open_bridge("attach")
    observer.expect(b"FIRST_" + marker, "observer replay")
    observer.frame(b"I", b"set FD_QA=forbidden\r")
    observer.finish(b"T")
    check(core.current()[0] == path, "observer cannot terminate")
    resumed = open_bridge("control")
    resumed.ready()
    resumed.frame(b"I", b"echo RESUMED_%FD_QA%\r")
    resumed.expect(b"RESUMED_" + marker, "reconnected cmd state")
    check(core.current()[0] == path and job.pids("cmd.exe") == pids, "same cmd and session")
    print("137x39 resize, detach, reconnect and preserved shell PID + variable OK")
    viewer = open_bridge("attach")
    viewer.expect(b"RESUMED_" + marker, "viewer replay")
    resumed.frame(b"I", b"echo OWNER_%FD_QA%\r")
    viewer.expect(b"OWNER_" + marker, "attach does not steal control")
    viewer.finish(b"T")
    check(core.current()[0] == path, "read-only cannot terminate the session")
    taker = open_bridge("control")
    taker.ready()
    resumed.wait_for((b"C", b"\0"), "control revocation")
    resumed.frame(b"I", b"set FD_QA=forbidden\r")
    time.sleep(.2)
    taker.frame(b"I", b"echo TAKEN_%FD_QA%\r")
    taker.expect(b"TAKEN_" + marker, "takeover preserved state")
    resumed.finish(b"T")
    check(core.current()[0] == path, "former owner cannot terminate")
    taker.finish(b"T")
    core.exited(path)
    print("Explicit takeover, read-only previous client and terminate OK")
    normal = open_bridge("shell")
    normal.ready()
    normal.frame(b"I", b"exit 17\r")
    normal.wait_for((b"X", struct.pack(">i", 17)), "exit status")
    check(normal.proc.wait(5) == 0, "terminal exit")
    print("Natural process exit and real status OK")
    pairing(core, rpc)
    rpc.panel("home")
    path = core.api("projects")[0]["path"]
    other = cwd.parent / "sync-new"
    other.mkdir()
    shared = [
        dict(id=1, name="QA", path=path),
        dict(id=3, name="QA second", path=path),
        dict(id=4, name="New", path=str(other)),
        dict(id=5, name="Missing", path=str(other / "does_not_exist")),
    ]
    for added in (1, 0):
        current = rpc.panel("home")
        check(any(a["id"]=="workspace.all" and a["confirm"] for a in current["actions"]), "one host confirmation")
        result = rpc.panel("workspace.all", exchange=shared)
        until = time.monotonic() + 10
        while result.get("live", {}).get("poll"):
            check(result["live"]["busy"] and time.monotonic() < until, "sync timed out")
            time.sleep(.1)
            result = rpc.panel("sync.progress")
        check(f"绑定 3 · 新增目录 {added} · 跳过 1" in result["body"], "sync summary")
        check(len(core.api("projects")) == 2, "idempotent project sync")
        check(result["live"]["boundProjects"] == [1, 3, 4], "only successfully synced bindings")
    profiles = rpc.panel("home")
    check(any(a["id"]=="route.codex" and a["selected"]=="auto" for a in profiles["live"]["controls"]), "existing project choice preserved")
    print("Selective project sync, same-directory isolation and independent Core choice OK")
    for provider, expected in zip((72, 84), exercise_resume(core, rpc, cwd.parent, path)):
        ids = json.dumps([provider, None])
        fresh = Bridge(job, plugin, cwd, dict(env, CLIM_PROVIDER_IDS=ids), "codex")
        fresh.ready()
        live = [s for s in core.api("sessions") if s["status"] == "running" and s["agent"] == "codex"]
        check(len(live) == 1 and live[0]["profile"] == expected, "new terminal used stale profile")
        # A control grant can precede CLI startup. Verify the actual command environment
        # before issuing terminate rather than racing process initialization.
        fresh.expect(b"PROFILE_READY_" + (b"example" if provider == 72 else b"second"), "fresh CLI profile")
        fresh.finish(b"T")
        core.exited("sessions/" + live[0]["id"])
    print("Two fresh terminal children followed different local providers OK")
    rpc.panel("home")
    rpc.panel("logout")
    check(not (cwd / "connection.dpapi").exists(), "local logout")
    rpc.rpc("shutdown")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("plugin", type=Path, nargs="?")
    args = parser.parse_args()
    check(os.name == "nt", "Windows only")
    with tempfile.TemporaryDirectory(prefix="fardock-tap-qa-") as tmp:
        root = Path(tmp)
        job = Job()
        try:
            env = isolated_env(root)
            if args.plugin:
                stub_codex(root, env)
            core = Core(root, args.server.resolve(strict=True), env, job)
            if args.plugin:
                storage = root / "plugin"
                storage.mkdir()
                with socketserver.ThreadingTCPServer(("127.0.0.1", 0), DropLink) as relay:
                    relay.daemon_threads = True
                    relay.port = core.port
                    relay.interrupt = None
                    threading.Thread(target=relay.serve_forever, daemon=True).start()
                    try:
                        exercise(core, args.plugin.resolve(strict=True), job, storage, env, relay)
                    finally:
                        relay.shutdown()
            else:
                core.api("sessions", dict(projectId=core.project, agent="shell", cols=96, rows=28))
                path, restart = core.current()
                print(f"Core only: shell running; restartEnds={restart}")
                core.api(path + "/terminate", {})
                core.exited(path)
                print("Core only: termination OK")
        finally:
            job.close()


if __name__ == "__main__":
    main()
