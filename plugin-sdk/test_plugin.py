"""Run with: python -B plugin-sdk/test_plugin.py"""
import hashlib
import tempfile
import unittest
from pathlib import Path
from zipfile import ZipFile

from plugin import SDK, encoded, init, pack, prepare
from validation import loads, validate_manifest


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
        self.assertIn('"sample.tool"', (src / "src/main.rs").read_text("utf8"))
        for target, suffix in [("windows-x64", ".exe"), ("darwin-arm64", ""), ("darwin-x64", "")]:
            manifest, _ = prepare(src, target)
            self.assertEqual(manifest["entry"], "bin/plugin" + suffix)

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
