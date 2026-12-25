"""Generate local v1 samples. Not a store publisher; no signing secrets are written."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import platform
import subprocess
import sys
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED


def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def build(output, native, focus=False, version="1.0.0"):
    output.mkdir(parents=True, exist_ok=True)
    key = None
    contributes = {}
    if native:
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
        from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

        target = {
            ("Windows", "amd64"): "windows-x64",
            ("Darwin", "arm64"): "darwin-arm64",
            ("Darwin", "x86_64"): "darwin-x64",
        }[(platform.system(), platform.machine().lower())]
        name = "hello.exe" if sys.platform == "win32" else "hello"
        source = Path(__file__).parent / "hello" / "main.rs"
        with tempfile.TemporaryDirectory(dir=output) as tmp:
            exe = Path(tmp) / name
            subprocess.run(["rustc", "--edition=2024", "-C", "strip=symbols", source, "-o", exe], check=True)
            data = exe.read_bytes()
        kind, plugin, entry = "native", "hello", f"bin/{name}"
        key = Ed25519PrivateKey.generate()
        description = "Local JSON-RPC example: initialize, ping, shutdown."
        contributes = {
            "commands": [{"id": "greet", "title": "Hello", "action": "native"}],
            "settings": [{"key": "compact", "title": "简短问候 / Compact greeting", "default": False}],
            "menus": [{"location": "terminal.context", "command": "greet"}],
            "statusBar": {"text": "Hello", "command": "greet"},
        }
    elif focus:
        kind, plugin, target, entry = "declarative", "focus", "universal", "focus.json"
        data = encode({"version": version})
        description = "切换专注状态标记 · Toggle a persistent focus indicator."
        contributes = {
            "commands": [{"id": "switch", "title": "切换专注 / Toggle focus", "action": {"toggle": "focus"}}],
            "settings": [{"key": "focus", "title": "专注中 / Focused", "default": False}],
            "menus": [{"location": loc, "command": "switch"} for loc in ("terminal.context", "file.context")],
            "statusBar": {"text": "专注 · Focus", "offText": "休息 · Break", "setting": "focus", "command": "switch"},
        }
    else:
        kind, plugin, target, entry = "resource", "colors", "universal", "colors.json"
        data = encode({"accent": "#52D3BE"})
        description = "Sample resource for local installation. No code or UI contributions."

    notes = "首次发布 / Initial release"
    if focus and version == "1.1.0":
        contributes["commands"].append({
            "id": "help", "title": "使用提示 / Tip",
            "action": {"notify": "点击底部专注标记即可切换 · Click the focus indicator to toggle it."},
        })
        notes = "新增使用提示命令 / Added a tip command"
    manifest = encode({
        "meta": {
            "category": "productivity" if focus else "development" if native else "appearance",
            "author": "CLI-Manager Examples", "minHost": "1.5.4",
            "keywords": [plugin, "示例"], "changelog": notes,
        },
        "id": f"example.{plugin}", "name": f"Example · {plugin.title()}",
        "version": version, "contributes": contributes, "apiVersion": 1, "type": kind, "target": target,
        "description": description, "entry": entry, "permissions": [],
        "files": {entry: hashlib.sha256(data).hexdigest()},
    })
    suffix = "" if version == "1.0.0" else f"-{version}"
    package = output / f"example.{plugin}{suffix}.fdplug"
    with ZipFile(package, "x", compression=ZIP_DEFLATED) as archive:
        archive.writestr("manifest.json", manifest)
        archive.writestr(entry, data)
        if key:
            signature = base64.b64encode(key.sign(manifest)).decode("ascii")
            archive.writestr("signature.json", encode({"signature": signature}))
    if key:
        public = key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
        print(base64.b64encode(public).decode("ascii"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="directory for the new .fdplug")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--focus", action="store_true", help="build a declarative status indicator")
    group.add_argument("--native", action="store_true", help="build the native demo and print its one-use public key")
    group.add_argument("--catalog", action="store_true", help="build resources and two releases of the focus plugin")
    args = parser.parse_args()
    build(args.output, args.native, args.focus)
    if args.catalog:
        build(args.output, False, True)
        build(args.output, False, True, "1.1.0")
