"""Run the locked Rust tests and expose failing names/locations on GitHub Checks."""
import os
import re
import subprocess
import sys


def annotations(lines):
    # Keep raw assertion values, paths from fixtures and credentials out of
    # public annotations. Only accept Rust symbols and repository source paths.
    failures = {}
    name = None
    for line in lines:
        if match := re.fullmatch(r"test ([\w:]+) \.\.\. FAILED", line):
            failures[match[1]] = ("", "")
        if match := re.fullmatch(r"---- ([\w:]+) stdout ----", line):
            name = match[1]
            failures.setdefault(name, ("", ""))
        if name not in failures:
            continue
        location, detail = failures[name]
        if match := re.search(r"panicked at (src[/\\][\w./\\-]+\.rs):(\d+):(\d+)", line):
            path = match[1].replace("\\", "/")
            location = f"file={path},line={match[2]},col={match[3]},"
            detail = f" at {path}:{match[2]}:{match[3]}"
        elif match := re.search(r"(?:os error |code: )(\d+)\b", line):
            if "OS error" not in detail:
                detail += f" (OS error {match[1]})"
        failures[name] = location, detail
    for test, (location, detail) in failures.items():
        yield f"::error {location}title=Rust test failed::{test}{detail}"


def forward(output):
    for raw in output:
        sys.stdout.buffer.write(raw)
        sys.stdout.buffer.flush()
        yield raw.decode("utf-8", errors="replace").rstrip()


def main():
    command = ["cargo", "test", "--workspace", "--locked", "--", "--color=never", *sys.argv[1:]]
    env = os.environ.copy()
    if os.name == "nt":
        # Hosted runners can supply an 8.3 alias (RUNNER~1). Production CLI
        # writes deliberately reject aliases; use the real fixture directory.
        for key in ("TMP", "TEMP"):
            if env.get(key):
                env[key] = os.path.realpath(env[key], strict=True)
    with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as process:
        messages = list(annotations(forward(process.stdout)))
    if process.returncode:
        for message in messages:
            print(message, flush=True)
    return process.returncode


if __name__ == "__main__":
    sys.exit(main())
