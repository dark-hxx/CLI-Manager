"""Run with: python -B plugin-sdk/test_plugin.py"""
import copy
import hashlib
import tempfile
import unittest
from pathlib import Path
from zipfile import ZipFile

from plugin import SDK, check_terminal_reply, encoded, init, pack, prepare
from validation import loads, validate_manifest


def bundled(name):
    """Manifest of a package embedded in the host; its source lives in the plugin repository."""
    with ZipFile(SDK.parent / f"assets/plugins/{name}.fdplug") as package:
        return loads(package.read("manifest.json"))


class PluginTest(unittest.TestCase):
    def setUp(self):
        scratch = SDK.parent / ".codex" if (SDK.parent / ".codex").is_dir() else None
        tmp = tempfile.TemporaryDirectory(dir=scratch)
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def test_data_packages_reproducible_and_exclusive(self):
        for kind in ("declarative", "resource"):
            src = self.root / kind
            init(src, "sample." + kind, kind)
            one = Path(pack(src, self.root / "a", None, False))
            two = Path(pack(src, self.root / "b", "universal", False))
            self.assertEqual(one.read_bytes(), two.read_bytes())
            with ZipFile(one) as package:
                self.assertEqual(set(package.namelist()), {"manifest.json", "main.json"})
                m = loads(package.read("manifest.json"))
                validate_manifest(m)
                self.assertEqual(m["files"]["main.json"], hashlib.sha256(package.read("main.json")).hexdigest())
            with self.assertRaises(ValueError):
                pack(src, one.parent, None, False)
            with self.assertRaises(ValueError):
                init(src, "sample.other", kind)

    def test_generated_native_is_standalone(self):
        src = self.root / "native"
        init(src, "sample.tool", "native")
        self.assertTrue((src / "sdk/src/lib.rs").is_file())
        self.assertTrue((src / "sdk/src/component.rs").is_file())
        self.assertIn('"sample.tool"', (src / "src/main.rs").read_text("utf8"))
        for target, suffix in [("windows-x64", ".exe"), ("darwin-arm64", ""), ("darwin-x64", "")]:
            manifest, _ = prepare(src, target)
            self.assertEqual(manifest["entry"], "bin/plugin" + suffix)

    def test_panel_mounts_without_status_bar(self):
        src = self.root / "panel"
        init(src, "sample.panel", "native", panel=True)
        m, _ = prepare(src, "windows-x64")
        c = m["contributes"]
        self.assertNotIn("statusBar", c)
        cmd, menu = c["commands"][0], c["menus"][0]
        for key in m["requires"]:
            with self.assertRaises(ValueError):
                validate_manifest({**m, "requires": [k for k in m["requires"] if k != key]})
        for change in ({"type": "shell"}, {"panel": "../path"}, {"activation": "always"},
                       {"presentation": "webview"}, {"reuse": "multiple"}, {"args": []}):
            with self.assertRaises(ValueError):
                invalid = {**cmd, "action": {**cmd["action"], **change}}
                validate_manifest({**m, "contributes": {**c, "commands": [invalid]}})
        for patch in ({"command": "missing"}, {"order": True}, {"order": 2**31},
                      {"location": "toolbar"}, {"defaultVisible": 0}):
            with self.assertRaises(ValueError):
                validate_manifest({**m, "contributes": {**c, "menus": [{**menu, **patch}]}})
        for patch in ({"commands": [{**cmd, "icon": "invalid"}]}, {"menus": [menu, menu]}):
            with self.assertRaises(ValueError):
                validate_manifest({**m, "contributes": {**c, **patch}})

    def test_capability_and_permission_declarations(self):
        src = self.root / "host"
        init(src, "sample.context", "native", True)
        m, _ = prepare(src, "windows-x64")
        validate_manifest({**m, "optional": ["future.some.v2", "agent.activity.v1"]})
        for patch in [{"permissions": []}, {"requires": ["agent.activity.v1"]},
                      {"optional": ["host.context.v1"]}, {"requires": ["future/v2"]},
                      {"meta": {"minHost": "1.2.0", "maxHost": "1.2.0-rc.1"}}]:
            with self.assertRaises(ValueError):
                validate_manifest({**m, **patch})

    def test_conversation_view_needs_its_capability(self):
        m = bundled("cli-manager.conversation")
        validate_manifest(m)
        c = m["contributes"]
        command = c["commands"][0]
        for patch in ({"requires": ["commands.v2"]},
                      {"requires": ["commands.v2"], "optional": ["terminal.conversation.v1"]},
                      {"contributes": {**c, "commands": [{**command, "confirm": True}]}},
                      {"contributes": {**c, "commands": [{**command, "action": {"view": "other"}}]}}):
            with self.assertRaises(ValueError):
                validate_manifest({**m, **patch})

    def test_theme_packs_are_color_only_and_readable(self):
        good = bundled("cli-manager.themes")
        self.assertEqual(len(good["contributes"]["themes"]), 26)
        validate_manifest(good)

        def broken(change):
            m = copy.deepcopy(good)
            change(m, m["contributes"]["themes"][0])
            with self.assertRaises(ValueError):
                validate_manifest(m)
        for change in (
            lambda m, t: t["colors"].update(text="#e0ddd0"),
            lambda m, t: t["colors"].update(panel="red"),
            lambda m, t: t["colors"].update(shadow="#000000"),
            lambda m, t: t["colors"].pop("primary"),
            lambda m, t: t.update(appearance="dark"),
            lambda m, t: t.update(css="*{}"),
            lambda m, t: t["terminal"]["ansi"].pop(),
            lambda m, t: m["contributes"]["themes"].append(t),
            lambda m, t: m.update(requires=[]),
            lambda m, t: m.update(requires=[], optional=["ui.themes.v1"]),
        ):
            broken(change)

    def test_package_transfer_must_be_required_with_panel(self):
        src = self.root / "component"
        init(src, "sample.packages", "native", True)
        m, _ = prepare(src, "windows-x64")
        panel = ["ui.panel.v1"]
        for cap in ("component.package.v1", "runtime.component.v2"):
            validate_manifest({**m, "requires": m["requires"] + panel + [cap]})
            for patch in ({"requires": m["requires"] + [cap]}, {"optional": [cap]},
                          {"requires": panel + [cap]}):
                with self.assertRaises(ValueError):
                    validate_manifest({**m, **patch})

    def test_native_dashboard_can_bind_without_terminal_commands(self):
        src = self.root / "panel"
        init(src, "sample.panel", "native", True)
        m, _ = prepare(src, "windows-x64")
        binding = m["requires"] + ["workspace.binding.v1"]
        validate_manifest({**m, "requires": binding + ["ui.panel.v1", "workspace.projects.v1"]})
        with self.assertRaises(ValueError):
            validate_manifest({**m, "requires": binding})

    def test_terminal_template_requires_explicit_confirmation_and_capability(self):
        src = self.root / "terminal"
        with self.assertRaises(ValueError):
            init(src, "sample.console", "declarative", terminal=True)
        init(src, "sample.console", "native", terminal=True)
        self.assertTrue((src / "sdk/src/terminal.rs").is_file())
        manifest, _ = prepare(src, "windows-x64")
        self.assertEqual(manifest["requires"], ["terminal.provider.v1"])
        self.assertEqual(manifest["permissions"], [])
        command = manifest["contributes"]["commands"][0]
        self.assertEqual(command["action"], "terminal")
        for patch in [{"requires": []}, {"requires": [], "optional": manifest["requires"]},
                      {"permissions": ["terminal.provider"]}, {"contributes": {}, "meta": {}},
                      {"type": "declarative", "target": "universal", "entry": "main.json",
                       "files": {"main.json": "0" * 64}}]:
            with self.assertRaises(ValueError):
                validate_manifest({**manifest, **patch})
        for wrong in [False, 1, "yes"]:
            command["confirm"] = wrong
            with self.assertRaises(ValueError):
                validate_manifest(manifest)
        del command["confirm"]
        with self.assertRaises(ValueError):
            validate_manifest(manifest)

    def test_terminal_smoke_frames(self):
        hello = b"H\0\0\0\0"
        exit_ok = b"X\0\0\0\4\0\0\0\0"
        check_terminal_reply(hello)
        check_terminal_reply(hello + b"C\0\0\0\1\0O\0\0\0\1!" + exit_ok)
        for bad in [b"", hello + hello, hello + b"C\0\0\0\1\2", hello + b"O\0\0\0\0",
                    hello + b"O\0\0\0\1", hello + exit_ok * 2, hello + b"X"]:
            with self.assertRaises(ValueError):
                check_terminal_reply(bad)

    def test_form_settings(self):
        src = self.root / "form"
        init(src, "sample.form", "native", True)
        m, _ = prepare(src, "windows-x64")
        fields = {s["key"]: s for s in m["contributes"]["settings"]}
        for field, invalid in (("detail", "other"), ("scale", 101), ("scale", True), ("scale", 201)):
            value = fields[field]["default"]
            fields[field]["default"] = invalid
            with self.assertRaises(ValueError):
                validate_manifest(m)
            fields[field]["default"] = value
        validate_manifest(m)

    def test_localized_labels_and_symbols(self):
        src = self.root / "localized"
        init(src, "sample.localized", "native", True)
        m, _ = prepare(src, "windows-x64")
        self.assertEqual(m["meta"]["locales"]["zh-CN"]["command.greet"], "查看宿主信息")
        self.assertEqual(m["meta"]["icon"], "activity")
        self.assertTrue(m["contributes"]["commands"][1]["confirm"])
        m["contributes"]["commands"][1]["confirm"] = "yes"
        with self.assertRaises(ValueError):
            validate_manifest(m)
        m["contributes"]["commands"][1]["confirm"] = True
        for meta in ({"icon": "../test.svg"}, {"locales": {"en-US": {"setting.host.agentActivity": "safe"}}},
                     {"locales": {"zh-CN": {"command.unknown": "test"}}}, {"locales": {"en": {}}}):
            with self.assertRaises(ValueError):
                validate_manifest({**m, "meta": meta})
        path = src / "locales" / "zh-CN.json"
        for invalid in [b'{"name":"one","name":"two"}', b" " * 65537]:
            path.write_bytes(invalid)
            with self.assertRaises(ValueError):
                prepare(src, "windows-x64")

    def test_refuses_ambiguous_or_unsafe_template(self):
        with self.assertRaises(ValueError):
            loads('{"id":1,"id":2}')
        for pid in ("bad", "bad..id", "../path", "demo.aux", "Demo.upper"):
            with self.assertRaises(ValueError):
                init(self.root / "bad", pid, "resource")
        src = self.root / "valid"
        init(src, "sample.tool", "declarative")
        m, _ = prepare(src, None)
        for patch in [
            {"files": {**m["files"], "MAIN.JSON": "0" * 64}},
            {"files": {**m["files"], "../leak": "0" * 64}},
            {"version": "1.0.0-00"}, {"permissions": ["read"]},
            {"meta": {"issues": "https://example.org/a/b"}},
            {"contributes": {"statusBar": {"command": "missing", "text": "oops"}}},
            {"contributes": {"commands": [{"id": "test", "title": "test", "action": "native"}]}},
        ]:
            with self.assertRaises(ValueError):
                validate_manifest({**m, **patch})
        (src / "payload/main.json").write_bytes(encoded([]))
        with self.assertRaises(ValueError):
            prepare(src, None)


if __name__ == "__main__":
    unittest.main()
