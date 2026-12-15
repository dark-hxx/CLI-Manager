#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
Session Start Hook - Inject structured context
"""
from __future__ import annotations

# IMPORTANT: Suppress all warnings FIRST
import warnings
warnings.filterwarnings("ignore")

import json
import hashlib
import os
import re
import shlex
import subprocess
import sys
from datetime import datetime, timezone
import tempfile
from io import StringIO
from pathlib import Path
from typing import BinaryIO, Iterator


def _normalize_windows_shell_path(path_str: str) -> str:
    """Normalize Unix-style shell paths to real Windows paths.

    On Windows, shells like Git Bash / MSYS2 / Cygwin may report paths like
    `/d/Users/...` or `/cygdrive/d/Users/...`. `Path.resolve()` will misinterpret
    these as `D:/d/Users...` on drive D: (or similar), breaking repo root
    detection.

    This function is intentionally conservative: it only rewrites patterns that
    unambiguously represent a drive letter mount.
    """
    if not isinstance(path_str, str) or not path_str:
        return path_str

    # Only relevant on Windows; keep other platforms untouched.
    if not sys.platform.startswith("win"):
        return path_str

    p = path_str.strip()

    # Already a Windows drive path (C:\... or C:/...)
    if re.match(r"^[A-Za-z]:[\/]", p):
        return p

    # MSYS/Git-Bash style: /c/Users/... or /d/Work/...
    m = re.match(r"^/([A-Za-z])/(.*)", p)
    if m:
        drive, rest = m.group(1).upper(), m.group(2)
        rest = rest.replace('/', '\\')
        return f"{drive}:\\{rest}"

    # Cygwin style: /cygdrive/c/Users/...
    m = re.match(r"^/cygdrive/([A-Za-z])/(.*)", p)
    if m:
        drive, rest = m.group(1).upper(), m.group(2)
        rest = rest.replace('/', '\\')
        return f"{drive}:\\{rest}"

    # WSL mounted drive (sometimes leaked into env): /mnt/c/Users/...
    m = re.match(r"^/mnt/([A-Za-z])/(.*)", p)
    if m:
        drive, rest = m.group(1).upper(), m.group(2)
        rest = rest.replace('/', '\\')
        return f"{drive}:\\{rest}"

    return path_str


MAX_CONTEXT_CHARS = 4000

RUNTIME_STATUS_VERSION = 1
_LAST_PROJECT_DIR: Path | None = None


def _resolve_project_dir(start: Path) -> Path:
    """Use the same nearest-project/Git boundary as recording and recall."""
    current = start.resolve()
    while True:
        trellis = current / ".trellis"
        if trellis.is_dir() and not trellis.is_symlink():
            return current
        marker = current / ".git"
        if marker.exists():
            return current if marker.is_file() or (marker / "HEAD").is_file() else start.resolve()
        if current == current.parent:
            return start.resolve()
        current = current.parent


def _antigravity_install_dir() -> Path | None:
    script = Path(__file__).absolute()
    if script.parts[-4:] == (".agents", "hooks", "mini-trellis", "session-start.py"):
        return script.parents[3]
    return None


def _workspace_dir(value: object) -> Path | None:
    if not isinstance(value, str) or not value:
        return None
    try:
        path = Path(_normalize_windows_shell_path(value))
        if path.is_absolute() and path.is_dir():
            return path.resolve()
    except (OSError, RuntimeError, ValueError):
        pass
    return None


def _antigravity_project_dir(install_dir: Path, hook_input: dict) -> Path | None:
    owner = install_dir.resolve()
    if not Path(__file__).resolve().is_relative_to(owner):
        return None
    paths = hook_input.get("workspacePaths")
    if not isinstance(paths, list) or not paths:
        return None
    workspaces: list[Path] = []
    for value in paths:
        workspace = _workspace_dir(value)
        if workspace is None:
            return None
        workspaces.append(workspace)

    # Newer agy supplies cwd. Older payloads identify only the mounted folders.
    cwd = hook_input.get("cwd")
    if cwd is not None and cwd != "":
        current = _workspace_dir(cwd)
        if (
            current is None
            or not any(current.is_relative_to(workspace) for workspace in workspaces)
            or _resolve_project_dir(current) != owner
        ):
            return None
    elif {_resolve_project_dir(workspace) for workspace in workspaces} != {owner}:
        return None
    return owner

# Force UTF-8 on stdin/stdout/stderr on Windows. Default codepage there is
# cp936 / cp1252 / etc. — non-ASCII content (Chinese task names, prd snippets)
# both in stdin (hook payload from host CLI) and stdout (our emitted blocks)
# raises UnicodeDecodeError / UnicodeEncodeError. Equivalent to `python -X utf8`
# but applied per-stream so we don't depend on host CLI's command wiring.
if sys.platform.startswith("win"):
    import io as _io
    for _stream_name in ("stdin", "stdout", "stderr"):
        _stream = getattr(sys, _stream_name, None)
        if _stream is None:
            continue
        if hasattr(_stream, "reconfigure"):
            try:
                _stream.reconfigure(encoding="utf-8", errors="replace")  # type: ignore[union-attr]
            except Exception:
                pass  # Optional Windows stream setup; keep hook startup non-fatal.
        elif hasattr(_stream, "detach"):
            try:
                setattr(sys, _stream_name, _io.TextIOWrapper(_stream.detach(), encoding="utf-8", errors="replace"))
            except Exception:
                pass  # Optional Windows stream setup; keep hook startup non-fatal.



def should_skip_injection() -> bool:
    """Check if any platform's non-interactive flag is set, or if Trellis
    hooks are explicitly disabled via TRELLIS_HOOKS=0 / TRELLIS_DISABLE_HOOKS=1.
    """
    if os.environ.get("TRELLIS_HOOKS") == "0":
        return True
    if os.environ.get("TRELLIS_DISABLE_HOOKS") == "1":
        return True
    non_interactive_vars = [
        "CLAUDE_NON_INTERACTIVE",
        "QODER_NON_INTERACTIVE",
        "FACTORY_NON_INTERACTIVE",
        "CURSOR_NON_INTERACTIVE",
        "GEMINI_NON_INTERACTIVE",
        "KIRO_NON_INTERACTIVE",
        "COPILOT_NON_INTERACTIVE",
        "TRAE_NON_INTERACTIVE",
        "ZCODE_NON_INTERACTIVE",
    ]
    return any(os.environ.get(var) == "1" for var in non_interactive_vars)


def read_file(path: Path, fallback: str = "") -> str:
    try:
        return path.read_text(encoding="utf-8")
    except (FileNotFoundError, PermissionError):
        return fallback


def _repo_relative(repo_root: Path, path: Path) -> str:
    try:
        return path.relative_to(repo_root).as_posix()
    except ValueError:
        return str(path)


def _run_git(repo_root: Path, args: list[str]) -> str:
    try:
        result = subprocess.run(
            ["git", *args],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=3,
            cwd=str(repo_root),
        )
    except (subprocess.TimeoutExpired, FileNotFoundError, PermissionError):
        return ""
    if result.returncode != 0:
        return ""
    return result.stdout.strip()


def _format_git_state(repo_root: Path) -> str:
    branch = _run_git(repo_root, ["branch", "--show-current"]) or "(detached)"
    dirty_lines = [
        line for line in _run_git(repo_root, ["status", "--porcelain"]).splitlines()
        if line.strip()
    ]
    dirty_text = "clean" if not dirty_lines else f"dirty {len(dirty_lines)} paths"
    return f"Git: branch {branch}; {dirty_text}."


# Several hosts export CLAUDE_PROJECT_DIR as a compatibility alias. Prefer
# their own keys for both platform identification and project state.
PROJECT_DIR_ENV = {
    "ZCODE_PROJECT_DIR": "zcode",
    "CURSOR_PROJECT_DIR": "cursor",
    "CODEX_PROJECT_DIR": "codex",
    "CODEBUDDY_PROJECT_DIR": "codebuddy",
    "FACTORY_PROJECT_DIR": "droid",
    "GEMINI_PROJECT_DIR": "gemini",
    "QODER_PROJECT_DIR": "qoder",
    "KIRO_PROJECT_DIR": "kiro",
    "COPILOT_PROJECT_DIR": "copilot",
    "TRAE_PROJECT_DIR": "trae",
    "CLAUDE_PROJECT_DIR": "claude",
}


def _detect_platform(input_data: dict) -> str | None:
    if _antigravity_install_dir() is not None:
        return "antigravity"
    if isinstance(input_data.get("cursor_version"), str):
        return "cursor"
    if ".trae" in Path(sys.argv[0]).parts or (
        os.environ.get("TRAE_ENV_FILE") and os.environ.get("TRAE_PROJECT_DIR")
    ):
        return "trae"
    for env_name, platform in PROJECT_DIR_ENV.items():
        if os.environ.get(env_name):
            return platform
    script_parts = set(Path(sys.argv[0]).parts)
    if ".claude" in script_parts:
        return "claude"
    if ".cursor" in script_parts:
        return "cursor"
    if ".codex" in script_parts:
        return "codex"
    if ".gemini" in script_parts:
        return "gemini"
    if ".qoder" in script_parts:
        return "qoder"
    if ".codebuddy" in script_parts:
        return "codebuddy"
    if ".factory" in script_parts:
        return "droid"
    if ".kiro" in script_parts:
        return "kiro"
    if ".trae" in script_parts:
        return "trae"
    if ".zcode" in script_parts:
        return "zcode"
    return None


def _resolve_context_key(trellis_dir: Path, input_data: dict, platform: str | None) -> str | None:
    scripts_dir = trellis_dir / "scripts"
    if str(scripts_dir) not in sys.path:
        sys.path.insert(0, str(scripts_dir))
    from common.active_task import resolve_context_key  # type: ignore[import-not-found]

    return resolve_context_key(input_data, platform=platform, allow_environment_context=platform not in {"antigravity", "trae"})


def _persist_context_key_for_bash(context_key: str | None, env_name: str = "CLAUDE_ENV_FILE") -> None:
    """Expose Trellis session identity to later shell commands.

    Claude Code and Trae SessionStart hooks can append exports to their native
    env file; those variables reach shell tools in the same conversation. Without
    this bridge, `task.py start` has hook stdin during SessionStart but no
    session identity when the AI later runs it as a normal shell command.

    CLAUDE_ENV_FILE is user-owned (conda init, proxy settings, ...) and the host
    shell sources it for every command, so an unconditional append grows it
    without bound — one line per SessionStart forever. Skip the write when the
    *last* existing TRELLIS_CONTEXT_ID export already assigns this value. Last
    wins in shell, so only the final assignment describes the effective state:
    "the value appears somewhere in the file" would wrongly skip after a switch
    A -> B -> A, leaving the shell on B.
    """
    if not context_key:
        return
    env_file = os.environ.get(env_name)
    if not env_file:
        return
    export_line = f"export TRELLIS_CONTEXT_ID={shlex.quote(context_key)}"
    try:
        if _last_context_key_export(env_file) == export_line:
            return
        with open(env_file, "a", encoding="utf-8") as handle:
            handle.write(f"{export_line}\n")
    except OSError:
        pass  # Optional shell bridge; keep session-start non-fatal.


def _last_context_key_export(env_file: str) -> str | None:
    """Return the last `export TRELLIS_CONTEXT_ID=` line in env_file, if any.

    A missing file means "no previous export" (the caller then creates it).
    `errors="replace"` matters: a user env file with non-UTF-8 bytes would
    otherwise raise UnicodeDecodeError, which is a ValueError — not an OSError —
    and would escape the caller's non-fatal guard.
    """
    last_export = None
    try:
        with open(env_file, "r", encoding="utf-8", errors="replace") as handle:
            for raw_line in handle:
                stripped = raw_line.strip()
                if stripped.startswith("export TRELLIS_CONTEXT_ID="):
                    last_export = stripped
    except FileNotFoundError:
        return None
    return last_export


def run_script(script_path: Path, context_key: str | None = None) -> str:
    try:
        if script_path.suffix == ".py":
            # Add PYTHONIOENCODING to force UTF-8 in subprocess
            env = os.environ.copy()
            env["PYTHONIOENCODING"] = "utf-8"
            if context_key:
                env["TRELLIS_CONTEXT_ID"] = context_key
            cmd = [sys.executable, "-W", "ignore", str(script_path)]
        else:
            env = os.environ.copy()
            if context_key:
                env["TRELLIS_CONTEXT_ID"] = context_key
            cmd = [str(script_path)]

        result = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=5,
            cwd=script_path.parent.parent.parent,
            env=env,
        )
        return result.stdout if result.returncode == 0 else "No context available"
    except (subprocess.TimeoutExpired, FileNotFoundError, PermissionError):
        return "No context available"


def _load_trellis_config(trellis_dir: Path, input_data: dict) -> tuple:
    """Load Trellis config for session-start decisions.

    Returns:
        (is_mono, packages_dict, spec_scope, task_pkg, default_pkg)
    """
    scripts_dir = trellis_dir / "scripts"
    if str(scripts_dir) not in sys.path:
        sys.path.insert(0, str(scripts_dir))

    try:
        from common.config import get_default_package, get_packages, get_spec_scope, is_monorepo  # type: ignore[import-not-found]
        from common.active_task import resolve_active_task  # type: ignore[import-not-found]

        repo_root = trellis_dir.parent
        is_mono = is_monorepo(repo_root)
        packages = get_packages(repo_root) or {}
        scope = get_spec_scope(repo_root)

        # Get active task's package
        task_pkg = None
        platform = _detect_platform(input_data)
        current = resolve_active_task(
            repo_root, input_data, platform, allow_environment_context=platform != "antigravity",
        ).task_path
        if current:
            task_json = repo_root / current / "task.json"
            if task_json.is_file():
                try:
                    data = json.loads(task_json.read_text(encoding="utf-8"))
                    if isinstance(data, dict):
                        tp = data.get("package")
                        if isinstance(tp, str) and tp:
                            task_pkg = tp
                except (json.JSONDecodeError, OSError):
                    pass  # Optional package metadata; fall back to default scope.

        default_pkg = get_default_package(repo_root)
        return is_mono, packages, scope, task_pkg, default_pkg
    except Exception:
        return False, {}, None, None, None


def _check_legacy_spec(trellis_dir: Path, is_mono: bool, packages: dict) -> str | None:
    """Check for legacy spec directory structure in monorepo.

    Returns warning message if legacy structure detected, None otherwise.
    """
    if not is_mono or not packages:
        return None

    spec_dir = trellis_dir / "spec"
    if not spec_dir.is_dir():
        return None

    # Check for legacy flat spec dirs (spec/backend/, spec/frontend/ with index.md)
    has_legacy = False
    for legacy_name in ("backend", "frontend"):
        legacy_dir = spec_dir / legacy_name
        if legacy_dir.is_dir() and (legacy_dir / "index.md").is_file():
            has_legacy = True
            break

    if not has_legacy:
        return None

    # Check which packages are missing spec/<pkg>/ directory
    missing = [
        name for name in sorted(packages.keys())
        if not (spec_dir / name).is_dir()
    ]

    if not missing:
        return None  # All packages have spec dirs

    if len(missing) == len(packages):
        return (
            f"[!] Legacy spec structure detected: found `spec/backend/` or `spec/frontend/` "
            f"but no package-scoped `spec/<package>/` directories.\n"
            f"Monorepo packages: {', '.join(sorted(packages.keys()))}\n"
            f"Please reorganize: `spec/backend/` -> `spec/<package>/backend/`"
        )
    return (
        f"[!] Partial spec migration detected: packages {', '.join(missing)} "
        f"still missing `spec/<pkg>/` directory.\n"
        f"Please complete migration for all packages."
    )


def _resolve_spec_scope(
    is_mono: bool,
    packages: dict,
    scope,
    task_pkg: str | None,
    default_pkg: str | None,
) -> set | None:
    """Resolve which packages should have their specs injected.

    Returns:
        Set of package names to include, or None for full scan.
    """
    if not is_mono or not packages:
        return None  # Single-repo: full scan

    if scope is None:
        return None  # No scope configured: full scan

    if isinstance(scope, str) and scope == "active_task":
        if task_pkg and task_pkg in packages:
            return {task_pkg}
        if default_pkg and default_pkg in packages:
            return {default_pkg}
        return None  # Fallback to full scan

    if isinstance(scope, list):
        valid = set()
        for entry in scope:
            if entry in packages:
                valid.add(entry)
            else:
                print(
                    f"Warning: spec_scope contains unknown package: {entry}, ignoring",
                    file=sys.stderr,
                )

        if valid:
            # Warn if active task is out of scope
            if task_pkg and task_pkg not in valid:
                print(
                    f"Warning: active task package '{task_pkg}' is out of configured spec_scope",
                    file=sys.stderr,
                )
            return valid

        # All entries invalid: fallback chain
        print(
            "Warning: all spec_scope entries invalid, falling back to task/default/full",
            file=sys.stderr,
        )
        if task_pkg and task_pkg in packages:
            return {task_pkg}
        if default_pkg and default_pkg in packages:
            return {default_pkg}
        return None  # Full scan

    return None  # Unknown scope type: full scan


def _collect_spec_index_paths(trellis_dir: Path, allowed_pkgs: set | None) -> list[str]:
    paths: list[str] = []
    guides_index = trellis_dir / "spec" / "guides" / "index.md"
    if guides_index.is_file():
        paths.append(".trellis/spec/guides/index.md")

    spec_dir = trellis_dir / "spec"
    if not spec_dir.is_dir():
        return paths

    for sub in sorted(spec_dir.iterdir()):
        if not sub.is_dir() or sub.name.startswith(".") or sub.name == "guides":
            continue

        index_file = sub / "index.md"
        if index_file.is_file():
            paths.append(f".trellis/spec/{sub.name}/index.md")
            continue

        if allowed_pkgs is not None and sub.name not in allowed_pkgs:
            continue
        for nested in sorted(sub.iterdir()):
            if not nested.is_dir():
                continue
            nested_index = nested / "index.md"
            if nested_index.is_file():
                paths.append(f".trellis/spec/{sub.name}/{nested.name}/index.md")

    return paths


def _session_id_from_hook(
    hook_input: dict,
    keys: tuple[str, ...] = ("session_id", "sessionId", "sessionID", "conversationId", "conversation_id"),
) -> str | None:
    """Return the session id the host put on SessionStart stdin.

    Field names match `resolve_context_key`. An empty or missing value stays
    missing — the hook does not substitute the newest session on disk.
    """
    for key in keys:
        value = hook_input.get(key)
        if isinstance(value, str):
            trimmed = value.strip()
            if trimmed:
                return trimmed
    return None


def _build_compact_current_state(
    trellis_dir: Path,
    spec_index_paths: list[str],
) -> str:
    repo_root = trellis_dir.parent
    lines: list[str] = []

    try:
        from common.paths import get_active_journal_file, get_developer, count_lines  # type: ignore[import-not-found]
    except Exception:
        get_active_journal_file = None  # type: ignore[assignment]
        get_developer = None  # type: ignore[assignment]
        count_lines = None  # type: ignore[assignment]

    developer = get_developer(repo_root) if get_developer else None
    lines.append(f"Developer: {developer or '(not initialized)'}")
    lines.append(_format_git_state(repo_root))

    if get_active_journal_file and count_lines:
        journal = get_active_journal_file(repo_root)
        if journal:
            lines.append(
                f"Journal: {_repo_relative(repo_root, journal)}, {count_lines(journal)} / 2000 lines."
            )

    try:
        from common.knowledge_catalog import knowledge_catalog  # type: ignore[import-not-found]
    except ModuleNotFoundError:
        # An inherited hook can run in an older initialized checkout.
        lines.append("Open .trellis/index.md if present, or the relevant .trellis/spec/ index.")
    else:
        entry = knowledge_catalog(repo_root, spec_index_paths)
        if entry:
            lines.append(entry)

    return "\n".join(lines)


def _write_runtime_status(trellis_dir: Path, platform: str | None, status: str, output_chars: int = 0, error_category: str | None = None, context_key: str | None = None, content_hash: str | None = None, source: str | None = None) -> None:
    """Write bounded diagnostic metadata; injected text is never persisted."""
    try:
        host = {"claude": "claude-code"}.get(platform or "", platform or "unknown")
        target = trellis_dir / ".runtime" / "hooks" / f"{host}.json"
        if not target.resolve().is_relative_to(trellis_dir.parent.resolve()):
            raise OSError("hook diagnostics escape the project")
        target.parent.mkdir(parents=True, exist_ok=True)
        payload = {"schema": 1, "platform": host, "last_hook_at": datetime.now(timezone.utc).isoformat(), "last_status": status, "last_output_chars": max(0, int(output_chars))}
        if error_category: payload["last_error_category"] = error_category
        if content_hash: payload["last_content_hash"] = content_hash
        if source: payload["last_source"] = source
        with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=target.parent,
                                         prefix=".hook-", delete=False) as handle:
            temp = Path(handle.name)
            handle.write(json.dumps(payload, sort_keys=True) + "\n")
        try:
            os.replace(temp, target)
        finally:
            temp.unlink(missing_ok=True)
    except (OSError, TypeError, ValueError):
        print("mini-trellis: hook diagnostic write failed (state-write)", file=sys.stderr)


def _main_impl():
    antigravity_dir = _antigravity_install_dir()
    if should_skip_injection():
        if antigravity_dir is not None:
            print("{}", flush=True)
        return

    try:
        hook_input = json.loads(sys.stdin.read())
        if not isinstance(hook_input, dict):
            hook_input = {}
    except (json.JSONDecodeError, ValueError):
        hook_input = {}

    platform = _detect_platform(hook_input)
    # Native host input must not select an inherited outer agent's workspace.
    if antigravity_dir is not None:
        project_dir = _antigravity_project_dir(antigravity_dir, hook_input)
        if project_dir is None:
            print("{}", flush=True)
            return
    else:
        project_dir = None
        for var, env_platform in PROJECT_DIR_ENV.items():
            if platform in {"cursor", "trae"} and env_platform != platform:
                continue
            val = os.environ.get(var)
            if val:
                project_dir = Path(_normalize_windows_shell_path(val)).resolve()
                break
        if project_dir is None:
            project_dir = Path(_normalize_windows_shell_path(hook_input.get("cwd", "."))).resolve()
        project_dir = _resolve_project_dir(project_dir)

    trellis_dir = project_dir / ".trellis"
    if not trellis_dir.is_dir() or trellis_dir.is_symlink():
        # An independent, uninitialized project must not borrow parent state
        # or become initialized merely because an inherited hook ran here.
        if antigravity_dir is not None:
            print("{}", flush=True)
        return
    global _LAST_PROJECT_DIR
    _LAST_PROJECT_DIR = project_dir
    if platform == "antigravity":
        native_id = _session_id_from_hook(hook_input, ("conversationId", "conversation_id"))
        hook_input = {
            "conversationId": native_id or os.environ.get("ANTIGRAVITY_CONVERSATION_ID", "").strip(),
            "transcriptPath": hook_input.get("transcriptPath"),
            "hookEventName": hook_input.get("hookEventName", "SessionStart"),
        }
    context_key = _resolve_context_key(trellis_dir, hook_input, platform)
    # Missing identity fails open. compact/clear/resume always deliver again.
    context_dir = trellis_dir / ".runtime" / "context" / (platform or "unknown")
    status_path = None
    if context_key:
        context_hash = hashlib.sha256(context_key.encode("utf-8")).hexdigest()[:24]
        status_path = context_dir / f"{context_hash}.json"
    if status_path and not status_path.resolve().is_relative_to(trellis_dir):
        status_path = None
    if platform in {"antigravity", "trae"}:
        if hook_input.get("hookEventName") == "PreInvocation":
            if status_path is None or _pending_antigravity_checkpoint(
                hook_input.get("transcriptPath"), _read_context_state(status_path)
            ) is None:
                print("{}", flush=True)
                return

        from common.recording_lock import recording_lock  # type: ignore[import-not-found]
        # Re-read state under a hook-scoped lock so overlapping invocations
        # deliver once without blocking on journal recording.
        with recording_lock(project_dir, timeout=5.0, lock_name=f"{platform}-hook.lock"):
            if platform == "trae":
                _persist_context_key_for_bash(context_key, "TRAE_ENV_FILE")
            _deliver_context(trellis_dir, hook_input, platform, context_key, status_path)
    else:
        _persist_context_key_for_bash(context_key)
        _deliver_context(trellis_dir, hook_input, platform, context_key, status_path)


def _read_context_state(status_path: Path | None) -> dict:
    from common.io import read_json  # type: ignore[import-not-found]
    previous = read_json(status_path) if status_path else None
    return previous if isinstance(previous, dict) else {}


def _save_context_state(path: Path | None, state: dict) -> None:
    if path is None:
        return
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        from common.io import write_json  # type: ignore[import-not-found]
        write_json(path, state)
    except OSError:
        pass  # Optional dedupe metadata.


def _reverse_complete_lines(handle: BinaryIO) -> Iterator[bytes]:
    """Yield newline-terminated records newest first, ignoring an unfinished tail."""
    end = handle.seek(0, os.SEEK_END)
    fragments: list[bytes] = []
    terminated = False
    while end:
        size = min(end, 64 * 1024)
        end -= size
        handle.seek(end)
        block = handle.read(size)
        if len(block) != size:
            return  # The file was truncated during this scan.
        parts = block.split(b"\n")
        for part in reversed(parts[1:]):
            if terminated:
                fragments.append(part)
                yield b"".join(reversed(fragments))
                fragments.clear()
            terminated = True
        if terminated:
            fragments.append(parts[0])
    if terminated:
        yield b"".join(reversed(fragments))


def _pending_antigravity_checkpoint(raw_path: object, previous: dict) -> dict | None:
    if not isinstance(raw_path, str):
        return None
    path = Path(raw_path)
    try:
        if not path.is_absolute() or not path.is_file():
            return None
        with path.open("rb") as handle:
            for line in _reverse_complete_lines(handle):
                try:
                    step = json.loads(line)
                except (ValueError, RecursionError):
                    continue
                if not isinstance(step, dict):
                    continue
                if step.get("type") == "PLANNER_RESPONSE":
                    return None
                if step.get("type") == "CHECKPOINT":
                    index = step.get("step_index")
                    index = index if type(index) is int else None
                    saved_step = previous.get("last_checkpoint_step")
                    if isinstance(index, int) and isinstance(saved_step, int) and index < saved_step:
                        return None
                    digest = hashlib.sha256(line.rstrip(b"\r\n")).hexdigest()[:16]
                    if index == saved_step and digest == previous.get("last_checkpoint_hash"):
                        return None
                    return {"last_checkpoint_step": index, "last_checkpoint_hash": digest}
    except (OSError, ValueError):
        pass
    return None


def _deliver_context(trellis_dir: Path, hook_input: dict, platform: str | None, context_key: str | None, status_path: Path | None):
    previous = _read_context_state(status_path)
    source = hook_input.get("source") if isinstance(hook_input.get("source"), str) else ""
    metadata = previous
    if platform == "antigravity":
        event = hook_input.get("hookEventName", "SessionStart")
        if event == "PreInvocation":
            checkpoint = _pending_antigravity_checkpoint(hook_input.get("transcriptPath"), previous)
            if checkpoint is None:
                print("{}", flush=True)
                return
            metadata = checkpoint
            source = "compact"
        elif event == "SessionStart":
            metadata = {key: previous[key] for key in ("last_checkpoint_step", "last_checkpoint_hash") if key in previous}
            source = "startup"
        else:
            print("{}", flush=True)
            return

    # Load config for scope filtering and legacy detection
    is_mono, packages, scope_config, task_pkg, default_pkg = _load_trellis_config(
        trellis_dir,
        hook_input,
    )
    allowed_pkgs = _resolve_spec_scope(is_mono, packages, scope_config, task_pkg, default_pkg)

    output = StringIO()

    spec_index_paths = _collect_spec_index_paths(trellis_dir, allowed_pkgs)
    if platform in {"codex", "zcode"}:
        remember_command = "$mini-trellis-remember"
    elif platform in {"kiro", "antigravity", "droid", "trae"}:
        remember_command = "/mini-trellis-remember"
    elif platform in {"cursor", "codebuddy"}:
        remember_command = "mini-trellis-remember"
    else:
        remember_command = "/mini-trellis:remember"

    output.write("""<session-context>
mini-trellis SessionStart context. Orient from journal, spec, and research.
</session-context>

""")

    # Legacy migration warning
    legacy_warning = _check_legacy_spec(trellis_dir, is_mono, packages)
    if legacy_warning:
        output.write(f"<migration-warning>\n{legacy_warning}\n</migration-warning>\n\n")

    output.write("<current-state>\n")
    output.write(_build_compact_current_state(trellis_dir, spec_index_paths))
    output.write("\n</current-state>\n\n")

    output.write("<guidelines>\n")
    output.write(
        "Before a design, behavior change or project-specific answer, use the relevant entry above "
        "if you need project knowledge. For remaining gaps use `mini-trellis mem recall <query>`; "
        "expand missing context with `mini-trellis mem read <ref>`. If still insufficient, try one rewrite "
        "using a term from the project. Stop when the evidence suffices.\n"
        f"On a confirmed or corrected rule, run `{remember_command}` unless asked not to save.\n"
    )

    if source == "compact" and platform in {"cursor", "codebuddy", "zcode", "kiro", "trae"}:
        output.write(
            f"This SessionStart follows compact. {platform.title()} conversation history is not read. "
            "Use `mini-trellis mem recall <query>` then `mini-trellis mem read <ref>` for project notes. "
            f"Record durable decisions that were not saved yet with `{remember_command}`.\n"
        )
    elif source == "compact":
        hook_label = (
            "invocation" if platform == "antigravity" and hook_input.get("hookEventName") == "PreInvocation"
            else "SessionStart"
        )
        output.write(f"This {hook_label} follows compact. Details missing from the summary may ")
        session_id = _session_id_from_hook(hook_input)
        if session_id:
            platform_flag = (
                f" --platform {platform}"
                if platform in {"claude", "codex", "opencode", "pi", "droid", "antigravity"}
                else ""
            )
            output.write(
                f"still be in local session {session_id}: use "
                f"`mini-trellis mem context {session_id}{platform_flag}` from this project, or "
                "`mini-trellis mem recall <query> --source history` then `mini-trellis mem read <ref>`. "
                "Record durable decisions that were not saved yet with "
                f"`{remember_command}`.\n"
            )
        else:
            output.write(
                "still be in local session history: use `mini-trellis mem recall <query> --source history`, "
                "then `mini-trellis mem read <ref>` for the original turns. Record durable "
                f"decisions that were not saved yet with `{remember_command}`.\n"
            )
    output.write("</guidelines>\n\n")

    output.write("""<ready>
Context loaded. Use journal, spec, research, and `mini-trellis mem` on demand. Save confirmed reusable knowledge in its topic. Journal entries are optional.
</ready>""")

    context_text = output.getvalue()
    if len(context_text) > MAX_CONTEXT_CHARS:
        tail = context_text[context_text.rindex("<ready>"):]
        marker = "\n[mini-trellis context truncated; open .trellis/index.md or .trellis/spec/]\n"
        head = context_text[: MAX_CONTEXT_CHARS - len(marker) - len(tail)]
        context_text = head.rpartition("\n")[0].rstrip() + marker + tail

    content_hash = hashlib.sha256(context_text.encode("utf-8")).hexdigest()[:24]

    # Kiro SessionStart adds a hook's stdout directly to the
    # conversation context — no JSON envelope. Emit the bare overview text.
    # Conditionally isolated: all other platforms keep the JSON path below.
    if platform == "kiro":
        print(context_text, flush=True)
        _write_runtime_status(trellis_dir, platform, "ok", len(context_text), context_key=context_key, content_hash=content_hash, source=source)
        return

    state = {**metadata, "source": source, "content_hash": content_hash}
    if source == "startup" and context_key and previous.get("source") == source and previous.get("content_hash") == content_hash:
        if state != previous:
            _save_context_state(status_path, state)
        _write_runtime_status(trellis_dir, platform, "deduped", output_chars=0, context_key=context_key, content_hash=content_hash, source=source)
        print("{}", flush=True)
        return

    result: dict[str, object]
    if platform == "antigravity":
        result = {"injectSteps": [{"systemMessage": {"systemMessage": context_text}}]}
    else:
        result = {
            # Claude Code / Qoder / CodeBuddy / Droid / Gemini / Copilot / Trae /
            # ZCode format.
            "hookSpecificOutput": {
                "hookEventName": "SessionStart",
                "additionalContext": context_text,
            },
        }
        # Cursor and the other shared hosts use the top-level compatibility field.
        # Codex's SessionStart contract accepts the nested shape above; leaving the
        # extra field out there avoids an ambiguous duplicate. ZCode already had
        # the same exception for its own parser.
        if platform not in {"codex", "zcode", "codebuddy", "droid", "trae"}:
            result["additional_context"] = context_text
        # Droid otherwise prints the whole injected context in the chat view at
        # every startup; the detailed transcript still keeps it.
        if platform == "droid":
            result["suppressOutput"] = True

    # Output JSON - stdout is already configured for UTF-8
    print(json.dumps(result, ensure_ascii=False), flush=True)
    _write_runtime_status(trellis_dir, platform, "ok", len(context_text), context_key=context_key, content_hash=content_hash, source=source)
    _save_context_state(status_path, state)


if __name__ == "__main__":
    try:
        _main_impl()
    except Exception as exc:
        platform = _detect_platform({})
        project_path = _LAST_PROJECT_DIR
        if platform != "antigravity":
            project = os.environ.get("CLAUDE_PROJECT_DIR") or os.environ.get("CODEX_PROJECT_DIR")
            if project:
                project_path = Path(_normalize_windows_shell_path(project)).resolve()
        if project_path:
            _write_runtime_status(
                project_path / ".trellis" if project_path else Path(".trellis"),
                platform, "error", error_category=type(exc).__name__,
            )
        print(f"mini-trellis SessionStart failed: {type(exc).__name__}", file=sys.stderr)
        raise
