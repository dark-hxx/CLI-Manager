"""Invoked with python3 -I. No shell, no paths or commands taken from settings."""
import os
import stat
import subprocess
import sys
import tempfile
import time

relative, action = sys.argv[1:]
if relative not in (".claude/settings.json", ".codex/config.toml", ".codex/hooks.json", ".gemini/antigravity-cli/settings.json",
                    ".kimi-code/config.toml", ".pi/agent/extensions/fardock.ts", ".grok/hooks/fardock.json",
                    ".pi/agent/extensions/cli-manager-hook.ts", ".grok/hooks/cli-manager.json",
                    ".grok/config.toml", ".gemini/config/hooks.json",
                    ".config/opencode/plugins/fardock.js", ".config/opencode/plugins/cli-manager-hook.js"):
    sys.exit(1)
folder, name = os.path.split(relative)
home = os.path.expanduser("~")
if not os.path.isabs(home):
    sys.exit(1)
if action == "home":
    sys.stdout.buffer.write(home.encode("utf-8"))
    sys.exit(0)
os.chdir(home)
missing = False
for part in folder.split("/"):
    try:
        fd = os.open(part, os.O_DIRECTORY | os.O_NOFOLLOW)
    except FileNotFoundError:
        if part not in ("extensions", "hooks", "config", "plugins"):
            raise
        if action != "apply":
            missing = True
            break
        os.mkdir(part, 0o700)
        fd = os.open(part, os.O_DIRECTORY | os.O_NOFOLLOW)
    os.fchdir(fd)
    os.close(fd)


def snapshot():
    if missing:
        return b""
    try:
        fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        return b""
    with os.fdopen(fd, "rb") as f:
        meta = os.fstat(fd)
        if not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1 or not 0 < meta.st_size <= 262144:
            sys.exit(1)
        result = f.read(262145)
        if len(result) != meta.st_size:
            sys.exit(1)
        return result


if action != "apply":
    path = subprocess.check_output(["/usr/bin/wslpath", "-u", action]).rstrip(b"\n")
    if b"\n" in path or not os.access(path, os.X_OK):
        sys.exit(1)
    sys.stdout.buffer.write(path + b"\n" + snapshot())
    sys.exit(0)

stream = sys.stdin.buffer
old = stream.read(int(stream.readline(16)))
new = stream.read(262145)
if not 0 < len(new) <= 262144 or snapshot() != old:
    sys.exit(1)
os.umask(0o077)
if old:
    with open(name + ".fardock-" + str(time.time_ns()) + ".bak", "xb") as backup:
        backup.write(old)
        backup.flush()
        os.fsync(backup.fileno())
tmp = tempfile.NamedTemporaryFile(dir=".", delete=False)
try:
    with tmp:
        tmp.write(new)
        tmp.flush()
        os.fsync(tmp.fileno())
    if snapshot() != old:
        sys.exit(1)
    if old:
        os.replace(tmp.name, name)
    else:
        os.link(tmp.name, name)
    if snapshot() == new:
        sys.stdout.write("ok")
finally:
    if os.path.exists(tmp.name):
        os.unlink(tmp.name)
