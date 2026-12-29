"""Offline v1 manifest checks shared by the SDK and the release signer."""
import json
import re
import stat
from pathlib import PurePosixPath
from urllib.parse import urlsplit


TARGETS = {
    "windows-x64": "x86_64-pc-windows-msvc",
    "darwin-arm64": "aarch64-apple-darwin",
    "darwin-x64": "x86_64-apple-darwin",
}
NUMBER = r"(?:0|[1-9][0-9]*)"
PRE = rf"(?:{NUMBER}|[0-9A-Za-z-]*[A-Za-z-][0-9A-Za-z-]*)"
VERSION = re.compile(
    rf"({NUMBER})\.({NUMBER})\.({NUMBER})(?:-{PRE}(?:\.{PRE})*)?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)
CONTROL = re.compile(r"[\x00-\x1f\x7f-\x9f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def loads(raw):
    def unique(pairs):
        value = dict(pairs)
        require(len(value) == len(pairs), "duplicate JSON key")
        return value

    def invalid(_):
        raise ValueError("non-finite number")

    return json.loads(raw.decode("utf8") if isinstance(raw, bytes) else raw,
                      object_pairs_hook=unique, parse_constant=invalid)


def fields(value, mandatory, optional=""):
    require(isinstance(value, dict), "expected object")
    require(set(mandatory.split()) <= value.keys() <= set((mandatory + " " + optional).split()),
            f"expected fields {mandatory}; optional {optional}")


def label(text, maximum):
    return (isinstance(text, str) and text.strip() and len(text.encode()) <= maximum
            and not CONTROL.search(text))


def part(name):
    return (re.fullmatch(r"[a-zA-Z0-9_.-]{1,64}", name) and not name.endswith(".")
            and not re.fullmatch(r"AUX|CON|PRN|NUL|(?:COM|LPT)[0-9]", name.split(".")[0].upper()))


def validate_id(name):
    require(isinstance(name, str) and len(name) <= 96 and "." in name and name == name.lower()
            and all(part(s) and s[0].isalnum() for s in name.split(".")), "invalid plugin id")


def version(value):
    match = isinstance(value, str) and len(value) <= 64 and VERSION.fullmatch(value)
    require(match and all(int(s) < 2**64 for s in match.groups()), "invalid semantic version")


def paths(files):
    names = {"manifest.json": None, "signature.json": None}
    require(isinstance(files, dict), "invalid files")
    for path, digest in files.items():
        require(isinstance(path, str) and len(path) <= 180 and path.count("/") < 12
                and all(part(s) for s in path.split("/")), "invalid package path")
        require(isinstance(digest, str) and re.fullmatch("[0-9a-f]{64}", digest), "invalid SHA-256")
        for parent in PurePosixPath(path).parents:
            if parent.parts:
                require(names.setdefault(str(parent).lower(), parent) == parent, "directory collision")
        require(path.lower() not in names, "file collision")
        names[path.lower()] = None
    require(len(names) <= 512, "too many package entries including directories and signature")


ICONS = ("package", "terminal", "folder", "code", "branch", "palette", "layers",
         "bot", "zap", "server", "activity", "settings")
MOUNTS = ("plugin-card", "plugin-menu", "palette")
THEME_COLORS = ("background sidebar navigation panel raised border hover pressed text secondary muted "
                "accent active primary primaryHover onPrimary error success info")
SYNTAX_COLORS = "keyword type function number string comment property operator"


def contrast(a, b):
    def luminance(color):
        rgb = [int(color[i:i + 2], 16) / 255 for i in (1, 3, 5)]
        r, g, b = (v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4 for v in rgb)
        return 0.2126 * r + 0.7152 * g + 0.0722 * b
    low, high = sorted((luminance(a), luminance(b)))
    return (high + 0.05) / (low + 0.05)


def themes(items):
    """The host derives omitted colors and repeats these checks on the result."""
    def colors(table, mandatory, optional=""):
        fields(table, mandatory, optional)
        require(all(isinstance(c, str) and re.fullmatch("#[0-9A-Fa-f]{6}", c) for c in table.values()),
                "theme colors use #rrggbb")

    require(isinstance(items, list) and len(items) <= 64, "invalid or too many themes")
    seen = set()
    for item in items:
        fields(item, "id title appearance colors", "description syntax terminal")
        name = item["id"]
        require(isinstance(name, str) and re.fullmatch(r"[A-Za-z0-9._-]{1,48}", name) and name not in seen,
                "invalid or duplicate theme id")
        seen.add(name)
        require(label(item["title"], 120) and (item.get("description", "") == "" or label(item["description"], 360)),
                "invalid theme title")
        table = item["colors"]
        colors(table, "background text primary", THEME_COLORS)
        colors(item.get("syntax", {}), "", SYNTAX_COLORS)
        light = contrast(table["background"], "#000000") > contrast(table["background"], "#ffffff")
        require(item["appearance"] == ("light" if light else "dark"),
                "theme appearance must match its background")
        surfaces = [table[k] for k in ("background", "panel", "sidebar") if k in table]
        for key, minimum in (("text", 4.5), ("secondary", 3), ("muted", 2.5)):
            require(key not in table or all(contrast(table[key], s) >= minimum for s in surfaces),
                    f"theme {name}: {key} is hard to read")
        require(contrast(table.get("onPrimary", "#ffffff"), table["primary"]) >= 3 or "onPrimary" not in table,
                f"theme {name}: button label is hard to read")
        if "terminal" in item:
            palette = item["terminal"]
            fields(palette, "background foreground cursor selection ansi")
            ansi = palette["ansi"]
            require(isinstance(ansi, list) and len(ansi) == 16, "terminal themes need 16 ANSI colors")
            colors({**{k: v for k, v in palette.items() if k != "ansi"}, **{str(i): c for i, c in enumerate(ansi)}},
                   "background foreground cursor selection", " ".join(map(str, range(16))))
            require(contrast(palette["foreground"], palette["background"]) >= 4.5,
                    f"theme {name}: terminal text is hard to read")


def contributions(data, kind):
    fields(data, "", "commands menus settings statusBar themes")
    themes(data.get("themes", []))
    commands = data.get("commands", [])
    settings = data.get("settings", [])
    menus = data.get("menus", [])
    status = data.get("statusBar")
    require(all(isinstance(v, list) for v in (commands, settings, menus)), "invalid contributions")
    require(kind != "resource" or not (commands or settings or menus or status),
            "resource plugins cannot register actions")
    require(len(commands) <= 24 and len(settings) <= 24 and len(menus) <= 8, "too many contributions")

    def register(key, keys):
        require(isinstance(key, str) and re.fullmatch(r"[A-Za-z0-9._-]{1,48}", key)
                and key not in keys, "invalid or duplicate contribution key")
        keys.add(key)

    keys, ids, locations = set(), set(), set()
    switches = set()
    for item in settings:
        fields(item, "key title default", "description group options min max step")
        name, value = item["key"], item["default"]
        register(name, keys)
        require(label(item["title"], 144), "invalid setting title")
        for field, maximum in (("group", 96), ("description", 360)):
            require(item.get(field, "") == "" or label(item[field], maximum), "invalid setting " + field)
        if name == "host.agentActivity":
            require(kind == "native" and value is False and not item.get("description") and not item.get("group"),
                    "activity is opt-in and native only")
        options = item.get("options", [])
        require(isinstance(options, list), "invalid options")
        if type(value) is int:
            lo, hi, step = item.get("min"), item.get("max"), item.get("step", 1)
            require(kind == "native" and not options and all(type(n) is int for n in (lo, hi, step))
                    and -1_000_000 <= lo < hi <= 1_000_000 and lo <= value <= hi and step > 0
                    and (hi - lo) % step == 0 and (value - lo) % step == 0, "invalid integer range")
        else:
            require(not {"min", "max", "step"}.intersection(item), "range requires integer default")
            if type(value) is bool:
                require(not options, "boolean setting cannot declare options")
                switches.add(name)
            else:
                require(kind == "native" and isinstance(value, str) and 2 <= len(options) <= 16,
                        "invalid enum default or option count")
                seen = set()
                for option in options:
                    fields(option, "value title")
                    register(option["value"], seen)
                    require("." not in option["value"] and label(option["title"], 120), "invalid option")
                require(value in seen, "enum default not among options")
    for item in commands:
        fields(item, "id title action", "confirm icon")
        require("icon" not in item or item["icon"] in ICONS, "unknown command icon")
        require(type(item.get("confirm", False)) is bool, "invalid command confirmation")
        register(item["id"], ids)
        require(label(item["title"], 120), "invalid command title")
        op = item["action"]
        if op == "terminal":
            require(kind == "native" and item.get("confirm") is True,
                    "terminal commands require a native plugin and confirm=true")
        elif isinstance(op, dict) and op.get("type") == "open-panel":
            fields(op, "type panel presentation reuse activation")
            require(kind == "native" and isinstance(op["panel"], str)
                    and re.fullmatch(r"[A-Za-z0-9._-]{1,48}", op["panel"])
                    and op["presentation"] == "panel" and op["reuse"] in ("singleton", "new")
                    and op["activation"] in ("manual", "onDemand"), "invalid panel action")
        elif op == "native":
            require(kind == "native", "native action requires native plugin")
        elif isinstance(op, dict) and "view" in op:
            require(op == {"view": "conversation"} and not item.get("confirm"), "invalid view action")
        else:
            require(isinstance(op, dict) and len(op) == 1
                    and (label(op.get("notify"), 360)
                         or (isinstance(op.get("toggle"), str) and op["toggle"] in switches and op["toggle"] != "host.agentActivity")), "invalid action")
    for item in menus:
        fields(item, "location command", "defaultVisible order")
        order = item.get("order", 0)
        require(type(order) is int and -(2**31) <= order < 2**31
                and type(item.get("defaultVisible", True)) is bool, "invalid menu options")
        pair = item["location"], item["command"]
        require(pair[0] in ("terminal.context", "file.context", *MOUNTS) and isinstance(pair[1], str)
                and pair[1] in ids and pair not in locations, "invalid menu")
        locations.add(pair)
    if status is not None:
        fields(status, "text command", "setting offText")
        setting, off = status.get("setting"), status.get("offText")
        require(label(status["text"], 60) and isinstance(status["command"], str)
                and status["command"] in ids and ((setting is None and off is None) or
                (isinstance(setting, str) and setting in switches and label(off, 60))), "invalid status bar")


def plain(path, directory=False):
    info = path.lstat()
    require(not (getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT),
            f"refusing reparse point: {path}")
    require(stat.S_ISDIR(info.st_mode) if directory else
            stat.S_ISREG(info.st_mode) and info.st_nlink == 1, f"refusing link or special file: {path}")
    return info.st_size


def merge_locales(root, m):
    folder = root / "locales"
    if not folder.exists() and not folder.is_symlink():
        return
    plain(folder, True)
    meta = m.setdefault("meta", {})
    require(isinstance(meta, dict) and "locales" not in meta, "use either locales/ or meta.locales")
    data = {}
    for src in folder.iterdir():
        require(src.name in ("zh-CN.json", "en-US.json") and plain(src) <= 64 * 1024,
                "unsupported or oversized locale file")
        data[src.stem] = loads(src.read_bytes())
    require(data, "empty locales directory")
    meta["locales"] = data


def presentation(meta, c):
    require(meta.get("icon", "") in ("", *ICONS), "unknown plugin icon")
    translations = meta.get("locales", {})
    fields(translations, "", "zh-CN en-US")
    limits = {"name": 192, "description": 2048}
    for command in c.get("commands", []):
        limits["command." + command["id"]] = 120
        if isinstance(command["action"], dict) and "notify" in command["action"]:
            limits["notify." + command["id"]] = 360
    for item in c.get("settings", []):
        if item["key"] != "host.agentActivity":
            limits["setting." + item["key"]] = 144
            if item.get("description"):
                limits["settingDesc." + item["key"]] = 360
            if item.get("group"):
                limits["settingGroup." + item["key"]] = 96
            for option in item.get("options", []):
                limits["option." + item["key"] + "." + option["value"]] = 120
    for item in c.get("themes", []):
        limits["theme." + item["id"]] = 120
        limits["themeDesc." + item["id"]] = 360
    if c.get("statusBar"):
        limits["status.text"] = 60
        if "offText" in c["statusBar"]:
            limits["status.offText"] = 60
    for table in translations.values():
        require(isinstance(table, dict) and all(label(v, limits.get(k, 0)) for k, v in table.items()),
                "invalid or undeclared translation")


def metadata(meta, files):
    fields(meta, "", "author category keywords changelog license repository issues minHost maxHost screenshot icon locales")
    for key, size in (("author", 120), ("license", 96)):
        require(meta.get(key, "") == "" or label(meta[key], size), "invalid " + key)
    require(meta.get("category", "") in ("", "development", "productivity", "appearance", "system",
                                          "vcs", "ai", "other"), "invalid category")
    words = meta.get("keywords", [])
    require(isinstance(words, list) and len(words) <= 16 and all(label(w, 64) for w in words),
            "invalid keywords")
    notes = meta.get("changelog", "")
    require(isinstance(notes, str) and len(notes.encode()) <= 4096
            and all(not line or label(line, 4096) for line in notes.replace("\r\n", "\n").split("\n")),
            "invalid changelog")
    for field in ("repository", "issues"):
        link = meta.get(field, "")
        if link != "":
            require(label(link, 320) and link.startswith("https://github.com/")
                    and len([s for s in urlsplit(link).path.split("/") if s]) >= 2, "invalid GitHub link")
    if meta.get("minHost", "") != "":
        version(meta["minHost"])
    if meta.get("maxHost", "") != "":
        version(meta["maxHost"])
        if meta.get("minHost"):
            require(precedence(meta["minHost"]) <= precedence(meta["maxHost"]), "invalid host range")
    shot = meta.get("screenshot", "")
    require(isinstance(shot, str) and (not shot or (shot.endswith(".png") and shot in files)),
            "invalid screenshot")


def precedence(text):
    core, _, pre = text.split("+")[0].partition("-")
    parts = [(0, int(i)) if i.isdecimal() else (1, i) for i in pre.split(".")]
    return tuple(map(int, core.split("."))), not pre, parts


def capabilities(m):
    required, optional = m.get("requires", []), m.get("optional", [])
    require(type(required) is list and type(optional) is list and len(required) + len(optional) <= 24,
            "invalid capabilities")
    seen = set()
    for item in required + optional:
        require(isinstance(item, str) and len(item) <= 64 and item not in seen and
                re.fullmatch(r"[a-z0-9-]+(?:\.[a-z0-9-]+)*\.v[1-9][0-9]*", item)
                and int(item.rsplit(".v", 1)[1]) <= 65535, "invalid or duplicate capability")
        seen.add(item)
    data = m.get("contributes", {})
    commands = data.get("commands", [])
    panels = any(isinstance(c["action"], dict) and c["action"].get("type") == "open-panel"
                 for c in commands)
    extended = panels or any("icon" in c for c in commands) or any(
        x["location"] in MOUNTS or "order" in x or "defaultVisible" in x for x in data.get("menus", []))
    require("commands.v2" not in optional and (not extended or "commands.v2" in required),
            "extended commands require commands.v2")
    require(not panels or {"host.services.v1", "ui.panel.v1"} <= set(required),
            "panel actions require panel and host services")
    provider = any(c["action"] == "terminal" for c in commands)
    chat = any(isinstance(c["action"], dict) and "view" in c["action"] for c in commands)
    require("terminal.conversation.v1" not in optional and (not chat or "terminal.conversation.v1" in required)
            and (m["type"] != "resource" or "terminal.conversation.v1" not in seen),
            "conversation views require terminal.conversation.v1")
    require("ui.themes.v1" not in optional and (not data.get("themes") or "ui.themes.v1" in required),
            "theme packs require ui.themes.v1")
    require("ui.panel.live.v1" not in seen or "ui.panel.v1" in seen, "live panels require ui.panel.v1")
    require("ui.panel.v1" not in seen or "host.services.v1" in seen, "panel requires host services")
    require("workspace.binding.v1" not in seen or
            (m["type"] == "native" and (provider or "ui.panel.v1" in seen)),
            "binding requires a native panel or terminal")
    require("workspace.projects.v1" not in seen or {"workspace.binding.v1", "ui.panel.v1"} <= seen, "projects require binding and panel")
    require("component.package.v1" not in seen or {"component.package.v1", "ui.panel.v1", "host.services.v1"} <= set(required), "component packages require a panel and services")
    require("runtime.component.v2" not in seen or {"runtime.component.v2","ui.panel.v1","host.services.v1"} <= set(required), "local services require a panel and services")
    require("runtime.component.v1" not in seen or "ui.panel.v1" in seen, "components require a panel")
    require("ui.panel.dashboard.v1" not in seen or "ui.panel.live.v1" in seen, "dashboard requires live panels")
    require("ui.panel.path.v1" not in seen or "ui.panel.live.v1" in seen, "path picker requires live panels")
    require("ui.panel.inline.v1" not in seen or {"ui.panel.inline.v1", "ui.panel.dashboard.v1"} <= set(required),
            "inline interactions require a mandatory dashboard")
    require("workspace.selection.v1" not in seen or {"workspace.selection.v1", "workspace.projects.v1",
            "ui.panel.inline.v1"} <= set(required), "workspace selection requires mandatory projects and inline panels")
    require("terminal.provider.v1" not in optional and ("terminal.provider.v1" in required) == provider,
            "terminal commands and required terminal.provider.v1 must be declared together")
    require(m["type"] == "native" or not seen.intersection({"agent.activity.v1", "host.context.v1", "host.services.v1"}),
            "native capabilities on data-only plugin")
    require("ui.presentation.v1" not in seen or "host.context.v1" in seen, "presentation requires host context")
    require("events.agent.v1" not in seen or {"host.context.v1", "agent.activity.v1"} <= seen,
            "event subscription requires host context and agent activity")
    expected = ["agent.activity"] if "agent.activity.v1" in seen else []
    require(m.get("permissions", []) == expected, "unsupported or mismatched permission")
    for item in m.get("contributes", {}).get("settings", []):
        require(item["key"] != "host.agentActivity" or not seen or expected, "declare activity permission")


def validate_manifest(m):
    fields(m, "id name version type target apiVersion entry files",
           "description permissions meta contributes requires optional")
    validate_id(m["id"])
    version(m["version"])
    require(type(m["apiVersion"]) is int and m["apiVersion"] == 1,
            "v1 requires apiVersion=1")
    require(label(m["name"], 192) and (m.get("description", "") == "" or label(m["description"], 2048)),
            "invalid name or description")
    kind, entry, target = m["type"], m["entry"], m["target"]
    require(kind in ("native", "resource", "declarative"), "invalid plugin type")
    require(isinstance(target, str) and (target in TARGETS or (kind != "native" and target == "universal")),
            "invalid target")
    paths(m["files"])
    require(isinstance(entry, str) and entry in m["files"], "missing entry")
    if kind == "native":
        require(entry.startswith("bin/") and (target != "windows-x64" or entry.endswith(".exe")),
                "invalid native entry")
    else:
        require(entry.endswith(".json"), "expected JSON entry")
    contributions(m.get("contributes", {}), kind)
    capabilities(m)
    metadata(m.get("meta", {}), m["files"])
    presentation(m.get("meta", {}), m.get("contributes", {}))
