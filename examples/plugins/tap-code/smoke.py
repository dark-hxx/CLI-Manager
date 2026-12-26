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
import sys
import tempfile
import zipfile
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

    def api(self, path, body=None, *, token=None, revoked=False, method=None):
        check(self.proc.poll() is None, "isolated Core not running")
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=4)
        try:
            headers = {"Content-Type": "application/json"}
            if not path.startswith("pair/"):
                headers["Authorization"] = "Bearer " + (self.token if token is None else token)
            conn.request(method or ("GET" if body is None else "POST"), "/api/v1/" + path,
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
            check(not any(i.startswith(("workspace.import.", "workspace.route.", "route.", "profiles.")) for i in items),
                  "dashboard must not import, map or override providers")
            check(len(items) <= 56 and len(sections) <= 12, "dashboard capacity")
            check(all(len(s["body"].encode()) <= 900 for s in sections), "dashboard body budget")
            check(all(len(a["label"].encode()) <= 180 for a in result["actions"]), "dashboard action budget")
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


def pairing(core, rpc, *, keep=False):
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
    check(not any(item["id"] in ("lan.direct", "lan.https", "lan.forget", "lan.adapter", "mobile")
                  for item in panel["actions"] + panel["live"]["controls"]), "no switching destination during pairing")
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
    check(any(p["id"] == core.project for p in core.api("projects", token=mobile)), "device access")
    if keep:
        return mobile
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
        f'if exist "%USERPROFILE%\\mobile.py" "{sys.executable}" -I -B "%USERPROFILE%\\mobile.py" %*\n'
        'echo PROFILE_READY_%FD_TEST_PROFILE%\nset /p dummy=\n', encoding="mbcs")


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
    # Simulate settings changed directly in Core. The plugin receives a project ID only.
    core.api("agents/codex/profiles/" + profile["id"] + "/default", method="PUT")

    def resume():
        board = rpc.panel("home")
        if any(a["id"] == "board.history" for a in board["actions"]):
            board = rpc.panel("board.history")
        check(any(a["id"] == "history.0" for a in board["actions"]), "history card")
        empty = rpc.panel("recent.agent", text="claude")
        check(not any(a["id"]=="history.0" for a in empty["actions"]), "filter by tool")
        rpc.panel("recent.clear")
        empty = rpc.panel("recent.search", text="absent")
        check(not any(a["id"]=="history.0" for a in empty["actions"]), "no false search results")
        found = rpc.panel("recent.search", text=native.upper())
        check(any(a["id"]=="history.0" for a in found["actions"]), "find history by ID")
        rpc.panel("recent.clear")
        rpc.panel("history.refresh")
        detail = rpc.panel("history.0")
        check(any(a["id"] == "workspace.resume" and a["confirm"] for a in detail["actions"]), "confirm resume")
        rpc.panel("workspace.resume", exchange=[dict(id=1)])
        return [s for s in core.api("sessions") if s.get("agentSessionId") == native and s["status"] == "running"]

    previous = None
    for _ in range(2):
        marker = root / "matched"
        marker.unlink(missing_ok=True)
        current = resume()
        until = time.monotonic() + 6
        while not marker.exists():
            check(time.monotonic() < until, "Core history did not launch the expected CLI profile")
            time.sleep(.1)
        check(len(current) == 1 and current[0]["profile"] == profile["id"], "wrong Core profile")
        if previous:
            check(current[0].get("replaces") == previous, "missing history lineage")
        previous = current[0]["id"]
        repeated = resume()
        check(len(repeated) == 1 and repeated[0]["id"] == previous, "running session was restarted")
        session = "sessions/" + previous
        core.api(session + "/terminate", {})
        core.exited(session)
        # Changing Core's default affects new sessions, not a continuation with replaces.
        core.api("agents/codex/profiles/" + second["id"] + "/default", method="PUT")
    print("Native history: resumed, preserved Core profile and reused live sessions OK")
    return second["id"]


def mobile_return(core, mobile, root, reader, env):
    """A paired device resumes the same native ID while the desktop plugin is stopped."""
    project = next(p for p in core.api("projects", token=mobile) if p["id"] != core.project)
    native = str(uuid.uuid4())
    date = "2026-12-25T11:00:00Z"
    folder = root / ".codex/sessions/2026/12/25"
    log = folder / f"rollout-2026-12-25T11-00-00-{native}.jsonl"
    meta = dict(id=native, cwd=project["path"], timestamp=date, source="cli",
                originator="codex_cli_rs", base_instructions=dict(text="x" * 320000))
    def event(kind, body):
        return json.dumps(dict(timestamp=date, type=kind, payload=body)) + "\n"
    log.write_text(event("session_meta", meta) +
                   event("event_msg", dict(type="user_message", message="Desktop fixture")))
    # Only the isolated Codex stub writes the mobile response, and only on correct CLI arguments.
    (root / "answer.jsonl").write_text(event("event_msg", dict(type="agent_message", message="Mobile fixture")))
    # Core prepends its own CLI flags and Hook configuration before the subcommand.
    (root / "mobile.py").write_text(
        'import sys\nfrom pathlib import Path\n'
        f'if ("resume", "{native}") not in zip(sys.argv, sys.argv[1:]): raise SystemExit(1)\n'
        'root = Path(__file__).parent\n'
        f'with (root / {str(log.relative_to(root))!r}).open("ab") as out:\n'
        '    out.write((root / "answer.jsonl").read_bytes())\n')
    items = core.api("history?projectId=" + project["id"], token=mobile)["items"]
    check(len(items) == 1 and items[0]["agentSessionId"] == native, "phone sees only its project")
    session = core.api("sessions", dict(projectId=project["id"], agent="codex",
                                        args=["resume", native], cols=96, rows=28), token=mobile)
    check(session["agentSessionId"] == native, "phone resumed wrong ID")
    until = time.monotonic() + 8
    while b"Mobile fixture" not in log.read_bytes()[-256:]:
        check(time.monotonic() < until, "stub failed to append to the original history")
        time.sleep(.1)
    endpoint = "sessions/" + session["id"]
    core.api(endpoint + "/terminate", {}, token=mobile)
    core.exited(endpoint)
    result = subprocess.run([reader, "session_history::resume::handoff_external_fixture",
                             "--ignored", "--exact"], env=dict(env, FARDOCK_HANDOFF_FIXTURE=native),
                            cwd=root, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30,
                            creationflags=subprocess.CREATE_NO_WINDOW)
    check(result.returncode == 0 and b"1 passed" in result.stdout, result.stdout.decode("utf8", "replace"))
    print("Plugin offline: mobile token resumed desktop ID; desktop reader found the latest reply and same ID OK")


def preview_archive(rpc, cwd):
    package = cwd / "本机 测试.zip"
    with zipfile.ZipFile(package, "w") as z:
        z.writestr("tap-code/release.json", json.dumps(dict(version="qa.7", platform="windows-x64")))
        z.writestr("tap-code/tap-code-server.exe", b"preview only")
    digest = hashlib.sha256(package.read_bytes()).hexdigest()
    side = package.with_suffix(".zip.sha256")
    side.write_text(digest + "  " + package.name, encoding="utf8")
    settings = cwd / "core-source.json"
    previous = settings.read_bytes() if settings.exists() else None
    preview = rpc.panel("source.zip", text=str(package))
    check(any(a["id"] == "source.save" and a["confirm"] for a in preview["actions"]), "save requires acknowledgement")
    check("qa.7" in str(preview) and digest in str(preview), "automatic version and digest")
    rpc.panel("source.cancel")
    check((settings.read_bytes() if settings.exists() else None) == previous, "cancel keeps previous source")
    rpc.panel("source.edit")
    select = rpc.panel("source.mode", text="local")
    check(any(c["type"]=="path" and c["extension"]=="zip" for c in select["live"]["controls"]), "ZIP picker")
    rpc.panel("source.zip", text=str(package))
    side.write_text("0" * 64, encoding="utf8")
    refused = rpc.panel("source.save")
    check("checksum mismatch" in str(refused) and (settings.read_bytes() if settings.exists() else None) == previous, "changed checksum blocks save")
    side.write_text(digest, encoding="utf8")
    rpc.panel("source.zip", text=str(package))
    rpc.panel("source.save")
    saved = json.loads(settings.read_text(encoding="utf8"))
    check(saved["digest"]==digest and saved["version"]=="qa.7" and saved["url"]==str(package), "local source saved")
    print("Native path RPC: preview, cancel, sidecar mismatch, save OK")


def exercise(core, plugin, job, cwd, env, relay, reader):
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
    rpc.panel("feed.channel", text="official")
    response = rpc.rpc("panelAction", action="component.check", binding=1, component=True)
    check(response == {"service": "githubRelease", "repository": "tapaixx/tapcode", "asset": None}, "plugin chooses release source")
    index = cwd / "releases.json"
    index.write_text(json.dumps([dict(draft=False, tag_name="core-pre-0.0.4",
                                      assets=[dict(name="tap-code-core-pre-0.0.4-windows-x64.zip")])]), encoding="utf8")
    result = rpc.rpc("releaseFile", path=str(index.resolve()))
    check("GitHub pre-0.0.4" in str(result), "plugin parses release file")
    check(rpc.rpc("releaseFile", path=str(index.resolve())) == "Stale operation", "release callback consumed once")
    rpc.rpc("panelAction", action="component.check", binding=1, component=True)
    failed = rpc.rpc("releaseFile", error="Test download failure")
    check("Test download failure" in str(failed), "download failure remains inline")
    edit = rpc.panel("source.edit")
    check(not any(a["id"] in ("component.install", "component.update") for a in edit["actions"]), "draft blocks install")
    rpc.panel("source.repo", text="GAMPA228/tapcode")
    rpc.panel("source.version", text="pre-0.0.4-gpui.1")
    rejected = rpc.panel("source.save")
    check("SHA-256" in str(rejected) and not (cwd / "core-source.json").exists(), "unverified source rejected")
    rpc.panel("source.sha", text="a"*64)
    rpc.panel("source.save")
    rpc.rpc("executeCommand", command="manage", settings={}, binding=1)
    request = rpc.rpc("panelAction", action="component.check", binding=1, component=True)
    check(request["repository"]=="tapaixx/tapcode" and request["asset"] is None, "explicit channel independent of manual repository")
    rpc.rpc("releaseFile", path=str(index.resolve()))
    rpc.panel("source.edit")
    rpc.panel("source.mode", text="https")
    rpc.panel("source.url", text="https://example.org/test/core.zip")
    rpc.panel("source.sha", text="b"*64)
    rpc.panel("source.save")
    saved = json.loads((cwd / "core-source.json").read_text())
    check(saved["url"] == "https://example.org/test/core.zip" and saved["digest"] == "b"*64, "HTTPS source")
    preview_archive(rpc, cwd)
    local = rpc.rpc("executeCommand", command="manage", settings={}, binding=1)
    check(any(a["id"] == "component.check" for a in local["actions"]), "ZIP must not hide online checks")
    before = (cwd / "core-source.json").read_bytes()
    rpc.panel("feed.channel",text="fork")
    rpc.rpc("executeCommand", command="manage", settings={}, binding=1)
    request=rpc.rpc("panelAction", action="component.check", binding=1, component=True)
    check(request["repository"]=="GAMPA228/tapcode", "channel survives reopen")
    index.write_text("[]", encoding="utf8")
    empty=rpc.rpc("releaseFile", path=str(index.resolve()))
    check("暂无" in str(empty) and not any(a["id"]=="feed.select" for a in empty["actions"]), "empty fork does not fall back")
    rpc.panel("feed.channel",text="custom")
    rpc.panel("feed.repo",text="demo/core")
    request=rpc.rpc("panelAction", action="component.check", binding=1, component=True)
    check(request["repository"]=="demo/core", "custom update repository")
    rows=[dict(draft=False, tag_name="core-"+v, body="Test change", assets=[
          dict(name="tap-code-kernel-"+v+"-windows-x64.zip",digest="sha256:"+"a"*64)]) for v in ("pre-0.0.7","pre-0.0.10")]
    index.write_text(json.dumps(rows),encoding="utf8")
    ready=rpc.rpc("releaseFile", path=str(index.resolve()))
    check("Test change" in str(ready) and "GitHub pre-0.0.10" in str(ready),"ordered release notes")
    rpc.panel("feed.version",text="1")
    selected=rpc.panel("feed.select")
    check(any(a["id"] in ["component.install","component.update"] and "pre-0.0.7" in a["label"] for a in selected["actions"]),"selected target")
    rpc.panel("feed.cancel")
    rpc.panel("feed.select")
    rpc.panel("source.edit")
    cancelled = rpc.panel("source.cancel")
    check(any(a["id"] == "feed.select" for a in cancelled["actions"]) and
          not any(a["id"] == "feed.cancel" or
                  (a["id"] in ("component.install", "component.update") and "pre-0.0.7" in a["label"])
                  for a in cancelled["actions"]),
          "manual source editor clears the temporary target")
    check((cwd / "core-source.json").read_bytes()==before, "checks and cancel must never overwrite offline source")
    rpc.panel("feed.channel", text="official")
    print("Channels: ZIP, fork, custom, empty feed, version selection and cancellation OK")
    rpc.panel("source.edit")
    rpc.panel("source.reset")
    rpc.panel("source.save")
    check(json.loads((cwd / "core-source.json").read_text())["repository"]=="tapaixx/tapcode", "restore defaults")
    print("Custom release: validated draft, saved repository, scoped check and reset OK")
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
    bound = rpc.panel("bind.apply")
    check(bound["live"]["boundProjects"] == [1], "binding visible to host picker")
    history = rpc.panel("home")
    check(any(c["type"]=="path" and c["directory"] and c["id"]=="add.local" for c in history["live"]["controls"]), "local folder picker")
    candidate = cwd.parent / "测试 project"
    candidate.mkdir()
    before = core.api("projects")
    draft = rpc.panel("add.local", text=str(candidate))
    check(any(a["id"]=="add.confirm" for a in draft["actions"]) and core.api("projects")==before, "folder selection only previews")
    rpc.panel("add.cancel")
    check(core.api("projects")==before, "folder cancellation preserves projects")
    titles = [s["title"] for s in history["live"]["dashboard"]["sections"]]
    check(titles[:3] == ["项目同步", "会话历史", "内核状态"], "project handoff before service management")
    rpc.panel("board.active")
    unrelated = Bridge(job, plugin, cwd, env, "shell", binding=2)
    unrelated.wait_for((b"C", b"\0"), "unbound project must be read-only")
    check(unrelated.proc.wait(5) == 0 and core.api("sessions") == [], "cross-project isolation")
    shell = open_bridge("shell")
    shell.ready()
    path, restart = core.current()
    impact = rpc.panel("home")
    check(any(f"重启即结束：{int(bool(restart))}" in section["body"] for section in impact["live"]["dashboard"]["sections"]), "restart impact")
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
        if not added:
            check("已绑定 3" in result["body"], "unchanged bindings reported")
        check(result["live"]["boundProjects"] == [1, 3, 4], "only successfully synced bindings")
    print("Selective project sync and same-directory isolation OK")
    expected = exercise_resume(core, rpc, cwd.parent, path)
    fresh = open_bridge("codex")
    fresh.ready()
    live = [s for s in core.api("sessions") if s["status"] == "running" and s["agent"] == "codex"]
    check(len(live) == 1 and live[0]["profile"] == expected, "new terminal ignored Core default")
    fresh.expect(b"PROFILE_READY_second", "fresh CLI profile")
    fresh.finish(b"T")
    core.exited("sessions/" + live[0]["id"])
    rpc.panel("home")
    rpc.panel("add.local", text=str(candidate))
    rpc.panel("add.confirm")
    check(any(proj["path"]==str(candidate) for proj in core.api("projects")), "confirmed folder reaches isolated Core")
    print("Native folder RPC: preview, cancel and confirmed add OK")
    print("Fresh terminal uses Core's new default without provider exchange OK")
    rpc.panel("home")
    mobile = pairing(core, rpc, keep=True) if reader else None
    rpc.panel("logout")
    check(not (cwd / "connection.dpapi").exists(), "local logout")
    rpc.rpc("shutdown")
    if reader:
        check(rpc.proc.wait(5) == 0, "desktop plugin must be offline")
        mobile_return(core, mobile, cwd.parent, reader, env)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("plugin", type=Path, nargs="?")
    parser.add_argument("--desktop-test", type=Path, help="Optional trusted cli-manager Rust test binary")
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
                        exercise(core, args.plugin.resolve(strict=True), job, storage, env, relay,
                                 args.desktop_test.resolve(strict=True) if args.desktop_test else None)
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
