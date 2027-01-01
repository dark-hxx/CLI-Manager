"""Offline release tests; no GitHub credentials or API calls."""
import base64
from copy import deepcopy
from pathlib import Path
import sys
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import zipfile

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

sys.path.insert(0, str(Path(__file__).resolve().parent))
import store
import publish


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        origin = patch.object(publish, "SOURCE_REPOSITORY", "demo/source")
        origin.start()
        self.addCleanup(origin.stop)
        scratch = store.ROOT.parent / ".codex"
        scratch.mkdir(exist_ok=True)
        tmp = tempfile.TemporaryDirectory(dir=scratch)
        self.addCleanup(tmp.cleanup)
        self.root = root = Path(tmp.name)
        override = patch.object(store, "ROOT", root)
        override.start()
        self.addCleanup(override.stop)
        plugin = root / "plugins" / "demo.cards"
        (plugin / "payload").mkdir(parents=True)
        (plugin / "payload/cards.json").write_bytes(b"{}")
        template = {"id": "demo.cards", "version": "1.0.0", "type": "declarative", "name": "Cards",
                    "apiVersion": 1, "entry": "cards.json"}
        (plugin / "plugin.json").write_bytes(store.encode(template))
        (root / "revoked.json").write_bytes(b"[]")
        (root / "catalog.json").write_bytes(store.encode({"demo.cards": {}}))
        self.inputs = root / "inputs"
        self.outputs = root / "signed"
        self.key = Ed25519PrivateKey.generate()
        self.public = self.key.public_key()
        store.build("universal", self.inputs)
        self.asset = next(self.inputs.iterdir())
        self.tag = "plugins-123-1"

    def sign(self):
        store.sign(self.inputs, self.outputs, self.key, self.tag, 1001)

    def test_extended_commands_cannot_replace_the_legacy_index(self):
        self.sign()
        index = self.outputs / "index.json"
        payload = store.loads(base64.b64decode(store.loads(index.read_bytes())["payload"]))
        payload["entries"][0]["manifest"]["requires"] = ["commands.v2"]
        data = store.encode(payload)
        index.write_bytes(store.encode({"payload": store.b64(data), "signature": store.b64(self.key.sign(data))}))
        with patch.object(publish, "STABLE", "plugin-store-v1"), patch.object(publish, "gh") as gh, \
                self.assertRaisesRegex(ValueError, "commands.v2"):
            publish.publish(self.outputs, "local", self.tag, 1001, False, self.public,
                            repository=publish.SOURCE_REPOSITORY)
        gh.assert_not_called()

    def test_only_declared_platforms_and_plugins_can_be_signed(self):
        native = self.root / "plugins" / "demo.native"
        native.mkdir()
        (native / "plugin.json").write_bytes(store.encode({
            "id": "demo.native", "version": "1.0.0", "type": "native", "name": "Sample", "apiVersion": 1
        }))
        path = self.root / "catalog.json"
        path.write_bytes(store.encode({"demo.native": {"targets": ["windows-x64"]}}))
        self.assertEqual(list(store.sources()), ["demo.native-1.0.0-windows-x64.fdplug"])
        with self.assertRaisesRegex(ValueError, "missing or extra"):
            self.sign()
        for invalid in ([], ["universal"], ["darwin"], ["windows-x64"] * 2):
            path.write_bytes(store.encode({"demo.native": {"targets": invalid}}))
            with self.assertRaisesRegex(ValueError, "targets"):
                store.sources()
        with self.assertRaisesRegex(ValueError, "example"):
            store.source_folder("demo.native", {"example": "../other"})

    def test_locale_inputs_are_reviewed_before_signing(self):
        folder = self.root / "plugins" / "demo.cards" / "locales"
        folder.mkdir()
        path = folder / "zh-CN.json"
        path.write_bytes(store.encode({"name": "卡片"}))
        self.inputs = self.root / "localized"
        store.build("universal", self.inputs)
        template = next(iter(store.sources().values()))
        self.assertEqual(template["meta"]["locales"]["zh-CN"]["name"], "卡片")
        package = next(self.inputs.iterdir())
        store.inspect(package, template)
        path.write_bytes(store.encode({"name": "修改"}))
        with self.assertRaises(ValueError):
            store.inspect(package, next(iter(store.sources().values())))

    def test_signed_snapshot_and_serial(self):
        self.sign()
        raw = (self.outputs / "index.json").read_bytes()
        doc = publish.verify(raw, self.public)
        path = self.outputs / self.asset.name
        item, = doc["entries"]
        self.assertEqual(item["sha256"], store.digest(path.read_bytes()))
        with zipfile.ZipFile(path) as z:
            proof = store.loads(z.read("signature.json"))
            self.public.verify(base64.b64decode(proof["signature"]), z.read("manifest.json"))
        with self.assertRaises(InvalidSignature):
            publish.verify(raw, Ed25519PrivateKey.generate().public_key())
        with self.assertRaisesRegex(ValueError, "rollback"):
            publish.compare(doc, doc)
        newer = dict(doc, serial=2001)
        publish.compare(doc, newer)
        with self.assertRaisesRegex(ValueError, "lost revocation"):
            publish.compare(dict(doc, revoked=[{"id": "demo.foo", "version": "1.0.0"}]), newer)
        changed = deepcopy(newer)
        changed["entries"][0]["manifest"]["name"] = "Changed"
        with self.assertRaisesRegex(ValueError, "bump"):
            publish.compare(doc, changed)

    def test_refuse_unreviewed_content_even_with_valid_hash(self):
        with zipfile.ZipFile(self.asset) as z:
            m = store.loads(z.read("manifest.json"))
        m["files"]["cards.json"] = store.digest(b'{"extra":true}')
        with zipfile.ZipFile(self.asset, "w") as z:
            z.writestr("manifest.json", store.encode(m))
            z.writestr("cards.json", b'{"extra":true}')
        with self.assertRaisesRegex(ValueError, "reviewed source"):
            self.sign()

    def test_native_rebuild_requires_new_version_only_if_payload_changed(self):
        entry = {"asset": "demo.tool-1.0.0-windows-x64.fdplug", "sha256": "a" * 64,
                 "manifest": {"type": "native", "files": {"bin/plugin.exe": "b" * 64}}}
        old = {"serial": 1, "entries": [entry], "revoked": []}
        new = dict(deepcopy(old), serial=2)
        new["entries"][0]["sha256"] = "c" * 64
        publish.compare(old, new)
        new["entries"][0]["manifest"]["files"]["bin/plugin.exe"] = "d" * 64
        with self.assertRaisesRegex(ValueError, "bump"):
            publish.compare(old, new)

    def test_revoke_and_extra_entries(self):
        with zipfile.ZipFile(self.asset, "a") as z:
            z.writestr("../escape", b"")
        with self.assertRaisesRegex(ValueError, "unexpected archive"):
            self.sign()
        (self.root / "revoked.json").write_bytes(b'[{"id":"demo.cards","version":"1.0.0"}]')
        with self.assertRaisesRegex(ValueError, "revoked"):
            store.sources()

    def test_changed_manifest_or_missing_target(self):
        with zipfile.ZipFile(self.asset) as z:
            m = store.loads(z.read("manifest.json"))
        with zipfile.ZipFile(self.asset, "w") as z:
            z.writestr("manifest.json", store.encode(dict(m, name="Other")))
            z.writestr("cards.json", b"{}")
        with self.assertRaisesRegex(ValueError, "unreviewed manifest"):
            self.sign()
        self.asset.rename(self.root / "missing.fdplug")
        with self.assertRaisesRegex(ValueError, "missing"):
            self.sign()

    def legacy_index(self):
        payload = store.encode({"schema": 1, "serial": 1, "entries": [], "revoked": []})
        return store.encode({"payload": store.b64(payload), "signature": store.b64(self.key.sign(payload))})

    def test_corrupt_readback_never_updates_pointer(self):
        self.sign()
        with patch.object(publish, "gh", side_effect=[b"reviewed", self.legacy_index(), b"corrupt"]), \
                patch.object(publish, "create") as create:
            with self.assertRaisesRegex(ValueError, "published bytes differ"):
                publish.publish(self.outputs, "reviewed", self.tag, 1001, True, self.public,
                                repository=publish.SOURCE_REPOSITORY)
            self.assertEqual([c.args[0] for c in create.call_args_list], [self.tag])

    def test_failed_index_replacement_restores_previous_snapshot_without_clobber(self):
        self.sign()
        previous = (self.outputs / "index.json").read_bytes()
        next_tag = "plugins-456-1"
        updated = self.root / "next"
        store.sign(self.inputs, updated, self.key, next_tag, 2001)
        restored = []

        def mock_gh(*args):
            if args[0] == "api":
                return b"reviewed"
            if args[:2] == ("release", "create"):
                return b""
            if args[:2] == ("release", "download"):
                if args[2] == publish.STABLE:
                    return previous
                return (updated / args[args.index("--pattern") + 1]).read_bytes()
            if args[:3] == ("release", "upload", publish.STABLE):
                if "--clobber" in args:
                    raise subprocess.CalledProcessError(1, "gh")
                restored.append(Path(args[-1]).read_bytes())
                return b""
            self.fail("unexpected command")

        with patch.object(publish, "gh", mock_gh), self.assertRaises(subprocess.CalledProcessError):
            publish.publish(updated, "reviewed", next_tag, 2001, False, self.public,
                            repository=publish.SOURCE_REPOSITORY)
        self.assertEqual(restored, [previous])

    def test_first_publication_checks_head_and_releases(self):
        self.sign()
        def mock_gh(*args):
            if args[0] == "api":
                return b"reviewed"
            if args[:2] == ("release", "create"):
                self.assertIn(args[2], (self.tag, "plugin-store-v2"))
                self.assertIn("--latest=false", args)
                self.assertIn("--prerelease", args)
                return b""
            if args[:2] == ("release", "download"):
                if args[2] == "plugin-store-v1":
                    return self.legacy_index()
                return (self.outputs / args[args.index("--pattern") + 1]).read_bytes()
            self.fail("unexpected workflow command")

        with patch.object(publish, "gh", mock_gh):
            with self.assertRaisesRegex(ValueError, "advanced"):
                publish.publish(self.outputs, "old", self.tag, 1001, True, self.public,
                                repository=publish.SOURCE_REPOSITORY)
            publish.publish(self.outputs, "reviewed", self.tag, 1001, True, self.public,
                            repository=publish.SOURCE_REPOSITORY)

    def test_source_must_be_explicit_and_match_workflow(self):
        for source in ("", "other/source"):
            with patch.object(publish, "SOURCE_REPOSITORY", source), patch.dict("os.environ", {
                    "GITHUB_REPOSITORY": "demo/source", "GITHUB_REF": "refs/heads/clim-gpui",
                    "GITHUB_EVENT_NAME": "workflow_dispatch"}, clear=True), patch.object(publish, "gh") as gh:
                with self.assertRaises(ValueError):
                    publish.main()
                gh.assert_not_called()

    def test_target_cannot_be_inferred_or_redirected(self):
        env = {"GITHUB_REPOSITORY": publish.SOURCE_REPOSITORY, "GITHUB_REF": "refs/heads/clim-gpui",
               "GITHUB_EVENT_NAME": "workflow_dispatch"}
        with patch.object(publish, "gh") as gh:
            for invalid in ("", "owner/repo.git", "host/owner/repo", "https://github.com/org/repo",
                            "../repo", "owner/..", "owner/repo?query=1", "-owner/repo"):
                with self.assertRaisesRegex(ValueError, "owner/name"):
                    publish.publish(self.outputs, "local", self.tag, 1001, False, self.public,
                                    repository=invalid)
            with patch.dict("os.environ", dict(env, PLUGIN_STORE_REPOSITORY="org/store",
                                             CONFIRM_REPOSITORY="org/other"), clear=True), \
                    self.assertRaisesRegex(ValueError, "not confirmed"):
                publish.main()
            with patch.dict("os.environ", dict(env, PLUGIN_STORE_REPOSITORY="org/store",
                                             CONFIRM_REPOSITORY="org/store"), clear=True), \
                    self.assertRaisesRegex(ValueError, "authorization"):
                publish.main()
            gh.assert_not_called()
        self.sign()
        with patch.object(publish, "gh", side_effect=[b"reviewed", b"other/repo"]), \
                self.assertRaisesRegex(ValueError, "renamed"):
            publish.publish(self.outputs, "reviewed", self.tag, 1001, False, self.public,
                            repository="org/store")

    def test_separate_repository_pins_its_own_commit_and_only_moves_its_index(self):
        self.sign()
        destination = "new-owner/plugin-market"
        tip = "a" * 40
        current = self.legacy_index()
        writes = []

        def mock_gh(*args):
            nonlocal current
            if args[0] == "api":
                return {f"repos/{publish.SOURCE_REPOSITORY}/git/ref/heads/clim-gpui": b"reviewed",
                        f"repos/{destination}": destination.encode(),
                        f"repos/{destination}/commits/HEAD": tip.encode()}[args[1]]
            self.assertEqual(args[args.index("--repo") + 1], destination)
            if args[:2] == ("release", "download"):
                if args[2] == publish.STABLE:
                    return current
                self.assertEqual(args[2], self.tag)
                return (self.outputs / args[args.index("--pattern") + 1]).read_bytes()
            writes.append(args[:3])
            if args[:2] == ("release", "create"):
                self.assertEqual(args[args.index("--target") + 1], tip)
                self.assertIn(f"{publish.SOURCE_REPOSITORY}@reviewed", args[args.index("--notes") + 1])
            else:
                self.assertIn("--clobber", args)
                current = Path(args[args.index("--clobber") - 1]).read_bytes()
            return b""

        with patch.object(publish, "gh", mock_gh):
            publish.publish(self.outputs, "reviewed", self.tag, 1001, False, self.public,
                            repository=destination)
        self.assertEqual(writes, [("release", "create", self.tag), ("release", "upload", publish.STABLE)])
        self.assertEqual(current, (self.outputs / "index.json").read_bytes())


if __name__ == "__main__":
    unittest.main()
