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
import shutil
import socket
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
    def __init__(self, job, plugin, cwd, env):
        self.proc = job.spawn([plugin], cwd, env)
        self.messages = queue.Queue(256)
        self.request_id = 0
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        try:
            while True:
                self.messages.put(json.loads(self.proc.stdout.readline(65537)), timeout=3)
        except (ValueError, RuntimeError, OSError, queue.Full):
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
            check(not set(items).intersection({"board.history", "board.active", "workspace.resume", "review", "allow", "deny"})
                  and not any(i.startswith(("recent.", "session.", "history.")) for i in items),
                  "plugin must not offer history, session or approval controls")
            for section in sections:
                details = section.get("details", {})
                routed = details.get("menu", []) + [r["action"] for r in details.get("rows", []) if r.get("action")]
                if details.get("primary"):
                    routed.append(details["primary"])
                check(len(set(routed)) == len(routed) and set(routed) <= set(section["items"])
                      and set(routed) <= {a["id"] for a in result["actions"]}, "visible action routing")
            check(len(items) <= 56 and len(sections) <= 12, "dashboard capacity")
            check(all(len(s["body"].encode()) <= 900 for s in sections), "dashboard body budget")
            check(all(len(a["label"].encode()) <= 180 for a in result["actions"]), "dashboard action budget")
            check(len(items) == len(set(items)) and sorted(items) == sorted(expected), "complete dashboard")
            check(sum(bool(s.get("qr")) for s in sections) == bool(result.get("qr")), "one QR slot")
            check(result["live"].get("poll") not in items, "poll is not a button")
        return result


def pairing(core, rpc, *, keep=False):
    # Simulate the mobile wire protocol only. The QR host is a placeholder;
    # the HTTP client always connects to the isolated loopback Core.
    settings = rpc.panel("home")
    check(not any(a["id"] == "device.pair" for a in settings["actions"]), "no QR from loopback")
    if any(a["id"]=="board.network" for a in settings["actions"]):
        rpc.panel("board.network")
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
    home = rpc.panel("home")
    check(not home.get("qr") and any(a["id"] == "lan.https" for a in home["actions"]), "pair again directly from network")
    phone = next(row for row in home["live"]["dashboard"]["sections"][-1]["details"]["rows"] if row["label"] == name)
    check(phone["action"].startswith("device.revoke."), "device-specific row action")
    revoke = next(a for a in devices["actions"] if a["id"].startswith("device.revoke.") and name in a["label"])
    check(revoke["confirm"], "revocation requires confirmation")
    rpc.panel(revoke["id"])
    core.api("projects", token=mobile, revoked=True)
    check(core.api("projects")[0]["id"] == core.project, "desktop remains authorized")
    print("Simulated phone: QR payload, claim, number match, 1-day grant, collect and revoke OK")


def stub_codex(root, env):
    """Never launch the user's CLI. Only a synthetic resume appends to the fixture log."""
    stub = root / "bin"
    stub.mkdir()
    env["PATH"] = str(stub) + os.pathsep + env["PATH"]
    env["CODEX_HOME"] = str(root / ".codex")
    (stub / "codex.cmd").write_text(
        '@echo off\nif "%1"=="--version" (echo codex-cli 0.179.0 & exit /b)\n'
        f'if exist "%USERPROFILE%\\mobile.py" "{sys.executable}" -I -B "%USERPROFILE%\\mobile.py" %*\n'
        'echo READY\nset /p dummy=\n', encoding="mbcs")


def exercise_summary(core, rpc):
    core.api("sessions", dict(projectId=core.project, agent="shell", cols=96, rows=28))
    path, ends = core.current()
    board = rpc.panel("home")
    summary = board["live"]["dashboard"]["sections"][0]
    check(summary["title"] == "内核管理" and any(r["label"] == "活跃会话" and r["value"] == "1"
          for r in summary["details"]["rows"])
          and ("重启会结束 1 个会话" in summary["body"]) == bool(ends), "live restart impact")
    check(path.split("/")[1] not in str(board), "no session identities in the panel")
    for action in ("board.history", "history.refresh", "board.active", "workspace.resume", "review", "allow", "deny"):
        rejected = rpc.rpc("panelAction", action=action, binding=1)
        check(isinstance(rejected, str) and "失效" in rejected, "stale action rejected")
    check(core.current()[0] == path, "panel must not replace a running session")
    core.api(path + "/terminate", {})
    core.exited(path)
    rows = rpc.panel("home")["live"]["dashboard"]["sections"][0]["details"]["rows"]
    check(any(r["label"] == "活跃会话" and r["value"] == "0" for r in rows), "ended session")
    print("Only aggregate restart risk shown; obsolete session actions rejected OK")


def mobile_return(core, mobile, root, reader, env, registered):
    """A paired device resumes the same native ID while the desktop plugin is stopped."""
    codex = next(a for a in core.api("info")["agents"] if a["id"] == "codex")
    check(Path(codex["executable"]).resolve() == (root / "bin/codex.cmd").resolve(), "isolated stub")
    project = next(p for p in core.api("projects", token=mobile) if p["path"] == str(registered))
    native = str(uuid.uuid4())
    date = "2026-12-25T11:00:00Z"
    folder = root / ".codex/sessions/2026/12/25"
    folder.mkdir(parents=True, exist_ok=True)
    log = folder / f"rollout-2026-12-25T11-00-00-{native}.jsonl"
    meta = dict(id=native, cwd=project["path"], timestamp=date, source="cli",
                originator="codex_cli_rs", base_instructions=dict(text="x" * (320000 if reader else 64)))
    def event(kind, body):
        return json.dumps(dict(timestamp=date, type=kind, payload=body)) + "\n"
    log.write_text(event("session_meta", meta) +
                   event("event_msg", dict(type="user_message", message="Desktop fixture")))
    other = str(uuid.uuid4())
    other_path = next(p["path"] for p in core.api("projects", token=mobile) if p["id"] == core.project)
    (folder / f"rollout-2026-12-25T11-00-00-{other}.jsonl").write_text(
        event("session_meta", dict(meta, id=other, cwd=other_path)) +
        event("event_msg", dict(type="user_message", message="Other project")))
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
    other_items = core.api("history?projectId=" + core.project, token=mobile)["items"]
    check(any(item["agentSessionId"] == other for item in other_items),
          "phone can still see the original Core project after unbinding")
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
    print("Plugin offline: paired phone read the registered project and resumed its native history OK")
    if not reader:
        return
    result = subprocess.run([reader, "session_history::resume::handoff_external_fixture",
                             "--ignored", "--exact"], env=dict(env, CLI_MANAGER_HANDOFF_FIXTURE=native),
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
    editor = rpc.panel("source.local")
    check(any(c["id"] == "source.zip" for c in editor["live"]["controls"]), "local ZIP under More")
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


def exercise(core, plugin, job, cwd, env, reader):
    rpc = Bridge(job, plugin, cwd, env)
    manifest = json.loads(Path(__file__).with_name("plugin.json").read_text(encoding="utf8"))
    rpc.rpc("initialize", apiVersion=1, id="cli-manager.tap-code", version=manifest["version"])
    check([cmd["id"] for cmd in manifest["contributes"]["commands"]] == ["manage"]
          and all(menu["command"] == "manage" for menu in manifest["contributes"]["menus"])
          and "terminal.provider.v1" not in manifest["requires"], "panel-only manifest")
    def language(locale, rich=True):
        rpc.rpc("hostContext", apiVersion=1, hostVersion="1.5.7", platform="windows",
                available=["ui.panel.rows.v1"] if rich else [], unavailable=[], granted=[],
                presentation=dict(locale=locale, light=False, iconStyle="modern", fontFamily="default",
                                  fontSize=13, buttonHeight=28, buttonRadius=8, buttonGap=6, colors={}))
    language("en-US", False)
    english = rpc.rpc("executeCommand", command="manage", settings={}, binding=1)
    check(english["live"]["dashboard"]["sections"][0]["title"] == "Core management"
          and english["live"]["dashboard"]["sections"][-1]["title"] in ("Connect to Tap Code", "Local Core detected"), "localized discovery")
    check('"details"' not in json.dumps(english) and '"detail"' not in json.dumps(english), "old host fallback")
    language("zh-CN")
    initial = rpc.rpc("executeCommand", command="manage", settings={}, binding=1)
    maintenance = initial["live"]["dashboard"]["sections"][0]
    check(maintenance["title"] == "内核管理" and "source.local" in maintenance["details"]["menu"]
          and "source.zip" not in maintenance["items"], "stable Core card with compact archive menu")
    if any(a["id"] == "component.start" for a in initial["actions"]):
        check(any(a["id"] == "component.start" and a["label"] == "启动" and a["confirm"]
                  for a in initial["actions"]), "short Start button with consent")
        check(any(r["label"] == "监听地址" for r in maintenance["details"]["rows"]), "separate Start listener")
    if "start.adapter" in maintenance["items"]:
        picker = next(c for c in initial["live"]["controls"] if c["id"] == "start.adapter")
        options = [o["value"] for o in picker["options"]]
        check("127.0.0.1" in options and picker["selected"] in options, "local-only always available")
        for ip in dict.fromkeys([options[-1], "127.0.0.1"]):
            rpc.panel("start.adapter", text=ip)
            preview = rpc.panel("start.refresh")
            card = preview["live"]["dashboard"]["sections"][0]
            check(any(r["label"] == "监听地址" and r["value"].startswith(ip + ":")
                      for r in card["details"]["rows"]), "refresh preserves the chosen adapter")
            check(any(a["id"] in ("component.start", "component.listen") and a["confirm"]
                      for a in preview["actions"]), "start always requires confirmation")
        reopened = rpc.rpc("executeCommand", command="manage", settings={}, binding=1)
        check(picker == next(c for c in reopened["live"]["controls"] if c["id"] == "start.adapter"),
              "closing discards unconfirmed adapter selection")
        print("Stopped Core: adapter preview, refresh and cancel OK")
    check(not (cwd / "connection.dpapi").exists(), "discovery must not log in")
    check(any(a["id"] == "manual" for a in initial["actions"]), "manual fallback")
    check(all(a["confirm"] for a in initial["actions"] if a["id"] == "authorize"), "explicit grant")
    check(any(a["id"] == "component.check" and a["confirm"] for a in initial["actions"]), "update entry")
    if any(a["label"] == "检测最新版本" for a in initial["actions"]):
        check(maintenance["details"]["primary"] == "component.check"
              and "component.install" not in maintenance["items"], "fresh install checks first")
        request = rpc.rpc("panelAction", action="component.check", binding=1, component=True)
        check(request["repository"] == "GAMPA228/tapcode" and request["asset"] is None, "maintained feed")
        failed = rpc.rpc("releaseFile", error="Offline")
        check(not any(a["id"] == "component.install" for a in failed["actions"]), "no offline fallback")
    check("feed.settings" in maintenance["details"]["menu"] and "feed.channel" not in maintenance["items"], "channel in menu")
    rpc.panel("feed.settings")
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
    check(not any(a["id"] == "component.install" for a in failed["actions"]), "failed recheck clears target")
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
    rpc.panel("feed.settings")
    rpc.panel("feed.channel",text="fork")
    rpc.rpc("executeCommand", command="manage", settings={}, binding=1)
    request=rpc.rpc("panelAction", action="component.check", binding=1, component=True)
    check(request["repository"]=="GAMPA228/tapcode", "channel survives reopen")
    index.write_text("[]", encoding="utf8")
    empty=rpc.rpc("releaseFile", path=str(index.resolve()))
    check("暂无" in str(empty) and not any(a["id"]=="feed.select" for a in empty["actions"]), "empty fork does not fall back")
    rpc.panel("feed.settings")
    rpc.panel("feed.channel",text="custom")
    rpc.panel("feed.repo",text="demo/core")
    request=rpc.rpc("panelAction", action="component.check", binding=1, component=True)
    check(request["repository"]=="demo/core", "custom update repository")
    rows=[dict(draft=False, tag_name="core-"+v, body="Test change", assets=[
          dict(name="tap-code-kernel-"+v+"-windows-x64.zip",digest="sha256:"+"a"*64)]) for v in ("pre-0.0.7","pre-0.0.10")]
    index.write_text(json.dumps(rows),encoding="utf8")
    ready=rpc.rpc("releaseFile", path=str(index.resolve()))
    check("Test change" not in str(ready) and "GitHub pre-0.0.10" in str(ready),"compact release")
    check("Test change" in str(rpc.panel("feed.details")), "release notes on demand")
    rpc.panel("feed.version",text="1")
    selected=rpc.panel("feed.select")
    check(any(a["id"] in ["component.install","component.update"] and "pre-0.0.7" in a["label"] for a in selected["actions"]),"selected target")
    rpc.panel("feed.cancel")
    rpc.panel("feed.select")
    rpc.panel("source.edit")
    cancelled = rpc.panel("source.cancel")
    check("pre-0.0.7" not in str(cancelled) and "feed.cancel" not in str(cancelled),
          "manual source editor clears the temporary target")
    check((cwd / "core-source.json").read_bytes()==before, "checks and cancel must never overwrite offline source")
    rpc.panel("feed.settings")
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
    rpc.panel("base", text=f"http://127.0.0.1:{core.port}")
    bad = rpc.panel("token", text="invalid-device-token")
    check(not (cwd / "connection.dpapi").exists() and "invalid-device-token" not in str(bad), "invalid login")
    check("令牌" in str(bad), "bad token feedback")
    first = rpc.panel("token", text=core.token)
    check(not any(c["id"] in ("add.local", "bind.project") for c in first["live"]["controls"]), "unbound compact")
    project = first["live"]["dashboard"]["sections"][1]["details"]
    check(not project.get("project") and "bind.edit" in project["menu"]
          and project["primary"] == "workspace.all", "compact desktop import")
    edit = rpc.panel("bind.edit")
    check(edit["live"]["dashboard"]["sections"][1]["details"]["project"], "project name only when editing")
    protected = (cwd / "connection.dpapi").read_bytes()
    check(protected and core.token.encode() not in protected, "protected token")
    selected = rpc.panel("bind.project",text="p.0")
    check(any(a["id"]=="bind.apply" and a["confirm"] for a in selected["actions"]), "explicit binding")
    check(not any(a["id"] in ("add.local", "workspace.all", "workspace.sync")
                  for a in selected["actions"] + selected["live"]["controls"]), "one pending decision at a time")
    bound = rpc.panel("bind.apply")
    check(bound["live"]["boundProjects"] == [1], "binding visible to host picker")
    compact = rpc.panel("home")
    sections = compact["live"]["dashboard"]["sections"]
    check([section["title"] for section in sections] ==
          ["内核管理", "项目", "网络连接", "已授权设备"], "management layout")
    check("已绑定" not in sections[1]["body"] and sections[1]["details"]["primary"] == "workspace.all",
          "no redundant binding details")
    check("不复制历史" in sections[1]["body"] and "所有项目" in sections[1]["body"], "access scope")
    check("board.version" in sections[0]["details"]["menu"], "version details in more menu")
    check("内核地址" in rpc.panel("board.version")["live"]["dashboard"]["sections"][0]["body"], "show actual endpoint")
    check("内核地址" not in rpc.panel("board.version")["live"]["dashboard"]["sections"][0]["body"], "hide endpoint")
    check("logout" in sections[0]["details"]["menu"], "forget only in More")
    check(not any(a["id"] in ("add.local","bind.project","unbind")
                  for a in compact["actions"]+compact["live"]["controls"]), "compact binding")
    language("en-US")
    english = rpc.panel("home")
    check([section["title"] for section in english["live"]["dashboard"]["sections"]][:2] ==
          ["Core management", "Projects"], "English management layout")
    language("zh-CN")
    edit = rpc.panel("bind.edit")
    check(any(c["type"]=="path" and c["directory"] and c["id"]=="add.local" for c in edit["live"]["controls"]), "local folder picker")
    candidate = cwd.parent / "测试 project"
    candidate.mkdir()
    before = core.api("projects")
    draft = rpc.panel("add.local", text=str(candidate))
    check(any(a["id"]=="add.confirm" for a in draft["actions"]) and core.api("projects")==before, "folder selection only previews")
    rpc.panel("add.cancel")
    check(core.api("projects")==before, "folder cancellation preserves projects")
    check(core.api("sessions")==[], "opening panel must not create sessions")
    rpc.panel("bind.edit")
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
    exercise_summary(core, rpc)
    rpc.panel("bind.edit")
    rpc.panel("add.local", text=str(candidate))
    rpc.panel("add.confirm")
    check(any(proj["path"]==str(candidate) for proj in core.api("projects")), "confirmed folder reaches isolated Core")
    print("Native folder RPC: preview, cancel and confirmed add OK")
    rpc.panel("home")
    mobile = pairing(core, rpc, keep=True)
    unbound = rpc.panel("unbind")
    check(unbound["live"]["boundProjects"] == [3, 4], "remove only this binding")
    check(any(row["id"] == core.project for row in core.api("projects", token=mobile)),
          "unbinding is not device revocation")
    rpc.panel("logout")
    check(not (cwd / "connection.dpapi").exists(), "local logout")
    rpc.rpc("shutdown")
    check(rpc.proc.wait(5) == 0, "desktop plugin must be offline")
    mobile_return(core, mobile, cwd.parent, reader, env, other)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("plugin", type=Path, nargs="?")
    parser.add_argument("--desktop-test", type=Path, help="Optional trusted cli-manager Rust test binary")
    args = parser.parse_args()
    check(os.name == "nt", "Windows only")
    with tempfile.TemporaryDirectory(prefix="cli-manager-tap-qa-") as tmp:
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
                exercise(core, args.plugin.resolve(strict=True), job, storage, env,
                         args.desktop_test.resolve(strict=True) if args.desktop_test else None)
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
