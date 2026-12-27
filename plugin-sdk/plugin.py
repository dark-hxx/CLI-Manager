"""Create, validate, build and locally exercise CLI-Manager v1 plugins."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import tomllib
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

from validation import TARGETS, merge_locales, plain, loads, require, validate_id, validate_manifest


SDK = Path(__file__).resolve().parent
LIMIT = 128 * 1024 * 1024


def encoded(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def init(root, name, kind, with_host=False, terminal=False, panel=False):
    require(sum((with_host, terminal, panel)) <= 1, "select only one template")
    require(not (with_host or terminal or panel) or kind == "native", "this template needs a native plugin")
    validate_id(name)
    require(not root.exists(), "choose a new directory")
    root.mkdir(parents=True)
    manifest = {"id": name, "name": name, "type": kind, "version": "0.1.0",
                "apiVersion": 1, "permissions": []}
    if kind != "native":
        manifest["entry"] = "main.json"
        (root / "payload").mkdir()
        (root / "payload/main.json").write_bytes(b"{}\n")
    if kind != "resource":
        action = "native" if kind == "native" else {"notify": "Hello!"}
        manifest["contributes"] = {
            "commands": [{"id": "greet", "title": "Hello", "action": action}],
            "menus": [{"location": "terminal.context", "command": "greet"}],
            "statusBar": {"text": "Hello", "command": "greet"},
        }
    if kind == "native":
        manifest["contributes"]["settings"] = [
            {"key": "compact", "title": "Compact greeting", "default": False}
        ]
        (root / "sdk/src").mkdir(parents=True)
        (root / "src").mkdir()
        for module in ("lib.rs", "terminal.rs", "component.rs"):
            shutil.copyfile(SDK / "src" / module, root / "sdk/src" / module)
        package = (SDK / "Cargo.toml").read_text("utf8").split("[package]", 1)[1]
        (root / "sdk/Cargo.toml").write_text("[package]" + package, encoding="utf8")
        if with_host:
            manifest["contributes"]["commands"].append({"id":"review","title":"Review context","action":"native","confirm": True})
            manifest["contributes"]["settings"].extend([
                {"key":"detail", "title":"Detail", "group":"Display", "description":"Include the platform",
                 "default":"full", "options":[{"value":"full","title":"Full"},{"value":"brief","title":"Brief"}]},
                {"key":"scale", "title":"Scale", "default":100,"min":50,"max":200,"step":10}
            ])
            commands = {"actions":("打开操作菜单", "Show actions"), "preferences":("插件设置", "Plugin settings"),
                        "copy":("复制版本信息…", "Copy version info…"), "data":("显示数据目录…", "Reveal data folder…")}
            manifest["contributes"]["commands"].extend(
                {"id": key, "title": en, "action": "native"} for key, (_, en) in commands.items())
            manifest.update(requires=["host.services.v1", "settings.form.v1","ui.menu.v1", "ui.confirm.v1", "host.context.v1", "ui.presentation.v1", "ui.icons.v1", "ui.locales.v1"],
                            optional=["agent.activity.v1","events.agent.v1"], permissions=["agent.activity"],
                            meta={"icon": "activity"})
            (root / "locales").mkdir()
            translations = {
                "zh-CN": {"name": "宿主信息", "command.review":"确认后查看", "description": "查看当前主题与授权状态", "command.greet": "查看宿主信息",
                          "settingGroup.detail":"显示", "settingDesc.detail":"是否显示系统平台",
                          "setting.detail":"信息量","option.detail.full":"完整","option.detail.brief":"简略",
                          "setting.scale":"缩放比例","status.text": "宿主信息", "setting.compact": "精简信息"},
                "en-US": {"name": "Host info", "command.review":"Review with confirmation", "description": "Inspect the current theme and permissions",
                          "command.greet": "Show host info", "status.text": "Host info", "setting.compact": "Compact info"}
            }
            translations["zh-CN"].update({"command." + k: zh for k, (zh, _) in commands.items()})
            for locale, labels in translations.items():
                (root / "locales" / (locale + ".json")).write_bytes(encoded(labels))
        if terminal:
            manifest.update(requires=["terminal.provider.v1"], meta={
                "icon": "terminal",
                "locales": {"zh-CN": {"command.console": "打开插件终端", "command.greet": "查看说明",
                                      "status.text": "插件终端"}},
            })
            manifest["contributes"] = {
                "commands": [{"id": "console", "title": "Open plugin terminal",
                              "action": "terminal", "confirm": True},
                             {"id": "greet", "title": "About the console", "action": "native"}],
                "menus": [{"location": "terminal.context", "command": "console"}],
                "statusBar": {"text": "Console", "command": "console"},
            }
        if panel:
            manifest.update(requires=["commands.v2", "host.services.v1", "ui.panel.v1"],
                            meta={"locales": {"zh-CN": {"command.open": "查看运行环境"}}})
            manifest["contributes"] = {
                "commands": [{"id": "open", "title": "View runtime", "icon": "server",
                              "action": {"type": "open-panel", "panel": "runtime", "presentation": "panel",
                                         "reuse": "singleton", "activation": "onDemand"}}],
                "menus": [{"location": "plugin-card", "command": "open", "order": 10},
                          {"location": "palette", "command": "open"}],
            }
        template = "terminal.rs" if terminal else "host.rs" if with_host else "hello.rs"
        if panel:
            template = "panel.rs"
        example = (SDK / "examples" / template).read_text("utf8")
        (root / "src/main.rs").write_text(example.replace("demo.hello", name), encoding="utf8")
        (root / "Cargo.toml").write_text(
            '[workspace]\nresolver = "3"\n\n[package]\nname = "clim-addon"\nversion = "0.1.0"\n'
            'edition = "2024"\npublish = false\n\n[dependencies]\nclim-plugin-sdk = { path = "sdk" }\n',
            encoding="utf8")
        # Preserve the standalone SDK lock, including transitive checksums, without network access.
        lock = (SDK / "Cargo.lock").read_text("utf8")
        addon = '[[package]]\nname = "clim-addon"\nversion = "0.1.0"\ndependencies = [\n "clim-plugin-sdk",\n]\n\n'
        (root / "Cargo.lock").write_text(lock.replace("[[package]]", addon + "[[package]]", 1), encoding="utf8")
        (root / ".gitignore").write_text("/target/\n*.fdplug\n", encoding="utf8")
    (root / "plugin.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf8")


def host():
    return {("Windows", "amd64"): "windows-x64",
            ("Darwin", "x86_64"): "darwin-x64",
            ("Darwin", "arm64"): "darwin-arm64"}.get((platform.system(), platform.machine().lower()))


def payload(directory):
    if not directory.exists() and not directory.is_symlink():
        return {}
    pending, files, budget = [directory], {}, LIMIT
    count = 0
    while pending:
        parent = pending.pop()
        plain(parent, True)
        for path in parent.iterdir():
            count += 1
            require(count <= 512, "too many entries")
            if path.is_dir():
                pending.append(path)
                continue
            budget -= plain(path)
            require(budget >= 0, "payload exceeds 128 MiB")
            files[path.relative_to(directory).as_posix()] = path.read_bytes()
    return files


def prepare(root, target):
    plain(root, True)
    source = root / "plugin.json"
    require(plain(source) <= 256 * 1024, "plugin.json too large")
    m = loads(source.read_bytes())
    require(isinstance(m, dict) and not {"target", "files"}.intersection(m),
            "target and files are generated")
    merge_locales(root, m)
    files = payload(root / "payload")
    if m.get("type") == "native":
        require("entry" not in m, "native entry is generated")
        target = target or host()
        require(target in TARGETS, "select a supported native target")
        m["entry"] = "bin/plugin.exe" if target == "windows-x64" else "bin/plugin"
        require(m["entry"] not in files, "reserved native entry")
        files[m["entry"]] = b""  # validate reserved path before Cargo runs
        plain(root / "Cargo.toml")
        plain(root / "Cargo.lock")
        cargo = tomllib.loads((root / "Cargo.toml").read_text("utf8"))
        require(cargo["package"]["version"] == m["version"], "Cargo and plugin versions differ")
    else:
        require(target in (None, "universal"), "data plugins use universal")
        target = "universal"
    m["target"] = target
    m["files"] = {path: hashlib.sha256(data).hexdigest() for path, data in files.items()}
    validate_manifest(m)
    require(len(encoded(m)) <= 256 * 1024, "manifest too large")
    if m["type"] != "native":
        entry = files[m["entry"]]
        require(len(entry) <= 1024 * 1024 and isinstance(loads(entry), dict), "expected a JSON object entry")
    return m, files


def compile_native(root, m):
    target = m["target"]
    require(host() == target or (host() == "darwin-arm64" and target == "darwin-x64"),
            "native build requires a matching runner")
    result = subprocess.run(["cargo", "build", "--locked", "--release", "--bins",
                             "--target", TARGETS[target], "--message-format=json-render-diagnostics"],
                            cwd=root, stdout=subprocess.PIPE, check=True)
    outputs = []
    for line in result.stdout.splitlines():
        item = json.loads(line)
        if item.get("reason") == "compiler-artifact" and item.get("executable") and "bin" in item["target"]["kind"]:
            outputs.append(Path(item["executable"]))
    require(len(outputs) == 1, "package must build exactly one binary")
    return outputs[0]


def pack(root, output, target, dev):
    m, files = prepare(root, target)
    output.mkdir(parents=True, exist_ok=True)
    require(not output.resolve().is_relative_to((root / "payload").resolve()), "output is inside payload")
    package = output / f"{m['id']}-{m['version']}-{m['target']}.fdplug"
    require(not package.exists(), f"already exists: {package}")
    if m["type"] == "native":
        binary = compile_native(root, m)
        require(binary.stat().st_size <= LIMIT, "binary too large")
        data = binary.read_bytes()
        files[m["entry"]] = data
        m["files"][m["entry"]] = hashlib.sha256(data).hexdigest()
    files["manifest.json"] = encoded(m)
    public = None
    if dev:
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
        from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat
        key = Ed25519PrivateKey.generate()
        files["signature.json"] = encoded({
            "signature": base64.b64encode(key.sign(files["manifest.json"])).decode()
        })
        public = base64.b64encode(key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)).decode()
    require(sum(map(len, files.values())) <= LIMIT, "expanded package too large")
    with tempfile.TemporaryFile(dir=output) as stream:
        with ZipFile(stream, "w", allowZip64=False) as archive:
            for name, data in sorted(files.items()):
                info = ZipInfo(name)
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                archive.writestr(info, data, compress_type=ZIP_DEFLATED)
        require(stream.tell() <= LIMIT, "package too large")
        stream.seek(0)
        with package.open("xb") as dest:
            shutil.copyfileobj(stream, dest)
    if public:
        print(package, file=sys.stderr)
    return public or str(package)


def check_terminal_reply(data):
    require(data.startswith(b"H\0\0\0\0"), "missing terminal handshake")
    offset = 5
    while offset < len(data):
        require(offset + 5 <= len(data), "truncated terminal header")
        tag = data[offset]
        length = int.from_bytes(data[offset + 1:offset + 5], "big")
        offset += 5
        require(length <= 65536 and offset + length <= len(data), "invalid terminal frame length")
        body = data[offset:offset + length]
        offset += length
        require((tag == ord("O") and body) or (tag == ord("C") and body in (b"\0", b"\1"))
                or (tag == ord("X") and body == bytes(4) and offset == len(data)),
                "invalid terminal response")


def smoke_process(root, args, frames):
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        env = {"HOME": tmp, "USERPROFILE": tmp, "TEMP": tmp, "TMP": tmp}
        if os.name == "nt":
            env["SystemRoot"] = os.environ["SystemRoot"]
        return subprocess.run(args, input=frames, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                              env=env, cwd=tmp, timeout=12, check=True).stdout


def smoke(root, command):
    m, _ = prepare(root, None)
    require(m["type"] == "native", "smoke requires a native plugin")
    actions = m.get("contributes", {})
    operation = next((c["action"] for c in actions.get("commands", []) if c["id"] == command), None)
    opens_panel = isinstance(operation, dict) and operation.get("type") == "open-panel"
    require(opens_panel or operation in ("native", "terminal"), "select a native, panel or terminal command")
    exe = compile_native(root, m)
    if operation == "terminal":
        # Never inject keystrokes into an arbitrary external provider.
        args = [exe, "--clim-terminal-v1", command, "96", "28"]
        frames = b"R\0\0\0\x04\0\x50\0\x18D\0\0\0\0"
        check_terminal_reply(smoke_process(root, args, frames))
        return "terminal handshake / resize sent / detach sent / process exit OK"
    settings = {s["key"]: s["default"] for s in actions.get("settings", [])}
    identity = {k: m[k] for k in ("apiVersion", "id", "version")}
    sequence = [("initialize", identity), ("ping", {}), ("executeCommand", {"command": command, "settings": settings}),
                ("shutdown", {})]
    requested = m.get("requires", []) + m.get("optional", [])
    if "host.context.v1" in requested:
        context = {"apiVersion": 1, "hostVersion": "0.0.0-smoke",
                   "platform": m["target"], "available": m.get("requires", []),
                   "unavailable": m.get("optional", []), "granted": []}
        if "ui.presentation.v1" in context["available"]:
            context["presentation"] = {
                "locale": "en-US", "light": False, "iconStyle": "modern", "fontFamily": "System",
                "fontSize": 13, "buttonHeight": 28, "buttonRadius": 10, "buttonGap": 6,
                "colors": {"accent": "#80b7ff"}}
        sequence.insert(1, ("hostContext", context))
    frames = b"".join(encoded({"id": i, "method": method, "params": params, "jsonrpc": "2.0"}) + b"\n"
                      for i, (method, params) in enumerate(sequence, 1))
    replies = smoke_process(root, [exe], frames).splitlines(keepends=True)
    require(len(replies) == len(sequence), "unexpected number of replies")
    for index, frame in enumerate(replies, 1):
        require(len(frame) <= 65536 and frame.endswith(b"\n"), "invalid frame")
        reply = loads(frame)
        message = reply["result"]
        require(reply == {"jsonrpc": "2.0", "id": index, "result": message}, "invalid response envelope")
        method = sequence[index - 1][0]
        if method == "executeCommand":
            from validation import label
            if opens_panel:
                require(isinstance(message, dict) and message.get("service") == "panel"
                        and label(message.get("title"), 100), "panel command did not return a panel")
            elif isinstance(message, dict):
                require("host.services.v1" in requested and
                        (message in ({"service":"menu"}, {"service":"settings"}, {"service":"storage"}) or
                         (set(message) == {"service", "text"} and message["service"] == "copy" and label(message["text"], 120))),
                        "invalid service request")
            else:
                require(label(message, 360), "invalid command result")
        else:
            require(message == {"initialize": identity, "ping": "pong"}.get(method), "unexpected result")
    return " / ".join(method for method, _ in sequence) + " OK"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    for action in ("init", "check", "pack", "smoke"):
        sub = commands.add_parser(action)
        sub.add_argument("dir", type=Path)
        if action == "init":
            sub.add_argument("--id", required=True)
            template = sub.add_mutually_exclusive_group()
            template.add_argument("--panel", action="store_true", help="on-demand native panel without a status bar")
            template.add_argument("--host", action="store_true", help="native host context and permission example")
            template.add_argument("--terminal", action="store_true", help="native interactive terminal example")
            sub.add_argument("--kind", required=True, choices=["resource", "declarative", "native"])
        if action in ("pack", "check"):
            sub.add_argument("--target", choices=[*TARGETS, "universal"])
        if action == "pack":
            sub.add_argument("--output", required=True, type=Path)
            sub.add_argument("--dev-sign", action="store_true", help="sign once in memory and print only the public key")
        if action == "smoke":
            sub.add_argument("--command", default="greet")
    args = parser.parse_args()
    root = args.dir.absolute()
    if args.action == "init":
        init(root, args.id, args.kind, args.host, args.terminal, args.panel)
        print(root)
    elif args.action == "check":
        manifest, _ = prepare(root, args.target)
        print(manifest["id"], manifest["version"], manifest["target"], "OK")
    elif args.action == "pack":
        print(pack(root, args.output, args.target, args.dev_sign))
    else:
        print(smoke(root, args.command))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, ImportError, RecursionError, subprocess.SubprocessError) as e:
        sys.exit(f"plugin: {e}")
