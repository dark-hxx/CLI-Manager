"""Windows NSIS regression test; never installs to the user's actual locations."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import uuid
import winreg
import tomllib

ROOT = Path(__file__).resolve().parents[1]
MARKET = ROOT / "packaging/marketplace.json"
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
NSIS = shutil.which("makensis.exe") or next(
    p / "makensis.exe"
    for p in (
        Path(os.environ["ProgramFiles(x86)"]) / "NSIS",
        Path(os.environ["LOCALAPPDATA"]) / "tauri/NSIS",
    )
    if (p / "makensis.exe").exists()
)


class Sandbox:
    def __init__(self, root):
        self.root = root.resolve()
        self.base = "Software\\CLI-ManagerQA_" + uuid.uuid4().hex
        self.key = self.base + r"\Uninstall"
        self.legacy_key = self.base + r"\LegacyUninstall"
        self.start = root / "Start" / "CLI-Manager.lnk"
        self.desktop = root / "Desktop.lnk"
        self.target = root / "测试 目录"
        self.setup = root / f"CLI-Manager_{VERSION}_x64-setup.exe"

    def build(self, binary, delete_data=False):
        source = ROOT / "packaging"
        script = (source / "windows.nsi").read_text(encoding="utf-8")
        # GPUI must keep its own Uninstall/Explorer ID, separate from Tauri's "CLI-Manager".
        assert '!define INSTALL_ID "CLI-Manager-GPUI"' in script
        assert '!define INSTALL_ID "CLI-Manager-GPUI-Dev"' in script
        assert '!define DISPLAY_NAME "${APP} (GPUI)"' in script
        assert '!define INSTALL_ID "CLI-Manager"\n' not in script
        for field, value in [
            ("REGKEY", self.key),
            ("LEGACY_REGKEY", self.legacy_key),
            ("VERB", self.base + r"\Explorer"),
            ("LINK_DIR", self.start.parent),
            ("LINK", self.start),
            ("DESK", self.desktop),
        ]:
            line = next(s for s in script.splitlines() if s.startswith("!define " + field + " "))
            script = script.replace(line, f'!define {field} "{value}"')
        script = script.replace(r"..\assets\app.ico", str(ROOT / "assets/app.ico"))
        script = script.replace("SetCompressor /SOLID lzma", "SetCompressor /SOLID zlib")
        for name in ("integration.nsh", "wizard.nsh"):
            script = script.replace(f'!include "{name}"', (source / name).read_text(encoding="utf-8"))
        if any(s in script for s in ("CurrentVersion\\Uninstall", "$SMPROGRAMS", "$DESKTOP", "Software\\Classes")):
            raise RuntimeError("Installer still references live system locations")
        # A missing or incorrectly quoted /D must never touch a real install.
        guard = "Function " + "$" + "{PREFIX}CheckInstallationPath\n"
        if guard not in script:
            raise RuntimeError("Cannot enforce isolated install location")
        script = script.replace(guard, guard + f'  StrCmp $INSTDIR "{self.target}" 0 invalid\n')
        if delete_data:
            un_init = "Function un.onInit\n"
            if un_init not in script:
                raise RuntimeError("Cannot simulate delete-data confirmation")
            script = script.replace(un_init, un_init + "  StrCpy $DeleteData 1\n")
        test = self.root / "test.nsi"
        test.write_text(script, encoding="utf-8")
        subprocess.run([
            NSIS, "/V2", "/INPUTCHARSET", "UTF8", f"/DVERSION={VERSION}",
            "/DOUTPUT=" + str(self.setup), "/DEXE=" + str(binary),
            "/DNOTICES=" + str(ROOT / "Cargo.toml"), "/DMARKET=" + str(MARKET), test,
        ], check=True, timeout=60)

    def read(self, name, suffix=""):
        try:
            path = self.base + suffix if suffix else self.key
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path, 0,
                                winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
                return winreg.QueryValueEx(key, name)[0]
        except FileNotFoundError:
            return None

    def legacy_write(self, location, version="1.5.14"):
        with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, self.legacy_key, 0,
                                winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
            winreg.SetValueEx(key, "DisplayName", 0, winreg.REG_SZ, "CLI-Manager")
            winreg.SetValueEx(key, "DisplayVersion", 0, winreg.REG_SZ, version)
            winreg.SetValueEx(key, "InstallLocation", 0, winreg.REG_SZ, str(location))

    def write_explorer_verb(self, verb_id, target):
        for path, arg in [(r"\shell", "%1"), (r"\Background\shell", "%V")]:
            base = self.base + r"\Explorer" + path + "\\" + verb_id
            with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, base, 0,
                                    winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
                winreg.SetValueEx(key, "", 0, winreg.REG_SZ, "Open in CLI-Manager")
                winreg.SetValueEx(key, "Icon", 0, winreg.REG_SZ, f'"{target}\\cli-manager.exe"')
            with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, base + r"\command", 0,
                                    winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
                winreg.SetValueEx(key, "", 0, winreg.REG_SZ,
                                  f'"{target}\\cli-manager.exe" --open-terminal "{arg}\\."')

    def delete_explorer_verb(self, verb_id):
        for path in (r"\shell", r"\Background\shell"):
            for suffix in (r"\command", ""):
                try:
                    winreg.DeleteKeyEx(
                        winreg.HKEY_CURRENT_USER,
                        self.base + r"\Explorer" + path + "\\" + verb_id + suffix,
                        winreg.KEY_WOW64_64KEY,
                    )
                except FileNotFoundError:
                    pass

    def install(self, flags="", success=True, pass_d=True):
        # NSIS consumes the entire final unquoted argument including spaces.
        cmd = f'"{self.setup}" /S {flags}'
        if pass_d:
            cmd += f" /D={self.target}"
        result = subprocess.run(cmd, timeout=45)
        assert (result.returncode == 0) == success, result.returncode
        if success:
            assert self.read("InstallLocation") == str(self.target)
            assert self.read("DisplayName") == "CLI-Manager (GPUI)"
            assert self.read("MarketPayload") == 1
            assert (self.target / MARKET.name).read_bytes() == MARKET.read_bytes()
            current_marker = self.target / "data/.cli-manager-install-data"
            legacy_marker = self.target / "data/.fardock-install-data"
            if legacy_marker.exists():
                assert legacy_marker.read_bytes() == b"FarDock" and not current_marker.exists()
            else:
                assert current_marker.read_bytes() in (b"CLI-Manager-GPUI", b"CLI-Manager")
            for path, arg in [(r"\shell", "%1"), (r"\Background\shell", "%V")]:
                value = self.read("", r"\Explorer" + path + r"\CLI-Manager-GPUI\command")
                assert value == f'"{self.target}\\cli-manager.exe" --open-terminal "{arg}\\."', value

    def uninstall(self, legacy=False, keep_other_legacy=False, keep_other_verb=False):
        exe = self.target / "uninstall.exe"
        expected_key = r"\LegacyUninstall" if legacy else ""
        assert self.read("InstallLocation", expected_key) == str(self.target)
        subprocess.run(f'"{exe}" /S _?={self.target}', check=True, timeout=45)
        exe.unlink(missing_ok=True)
        assert not self.read("InstallLocation")
        if not keep_other_legacy:
            assert not self.read("InstallLocation", r"\LegacyUninstall")
        assert not (self.target / "cli-manager.exe").exists()
        assert not (self.target / MARKET.name).exists()
        verbs = ("CLI-Manager-GPUI",) if keep_other_verb else ("CLI-Manager-GPUI", "FarDock")
        for verb_id in verbs:
            for path in (r"\shell", r"\Background\shell"):
                assert not self.read("", r"\Explorer" + path + "\\" + verb_id + r"\command")

    def cleanup(self):
        # Delete empty QA parents only, never application keys.
        for suffix in (
            r"\Explorer\Background\shell\FarDock\command",
            r"\Explorer\Background\shell\FarDock",
            r"\Explorer\Background\shell",
            r"\Explorer\Background",
            r"\Explorer\shell\FarDock\command",
            r"\Explorer\shell\FarDock",
            r"\Explorer\shell",
            r"\Explorer",
            "",
        ):
            try:
                winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER, self.base + suffix, winreg.KEY_WOW64_64KEY)
            except FileNotFoundError:
                pass


def smoke(qa):
    qa.build(Path(os.environ["SystemRoot"]) / "System32/where.exe")
    qa.target.mkdir()
    inside = qa.target / qa.setup.name
    shutil.copy2(qa.setup, inside)
    qa.setup = inside
    unrelated = qa.target / "other.txt"
    unrelated.write_bytes(b"user")
    qa.install(success=False)
    assert unrelated.read_bytes() == b"user" and not qa.read("InstallLocation")
    unrelated.unlink()
    qa.install()
    assert qa.start.exists() and qa.desktop.exists()
    data = qa.target / "data/settings"
    data.write_bytes(b"preserve")
    market = qa.target / MARKET.name
    market.unlink()
    # Simulate upgrading a pre-marketplace installer with an unrelated namesake.
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, qa.key, 0,
                        winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
        winreg.DeleteValue(key, "MarketPayload")
    market.write_bytes(b"unrelated")
    qa.install("/UPDATE", success=False)
    assert market.read_bytes() == b"unrelated"
    market.unlink()
    qa.install("/UPDATE")
    # A replacement must not truncate other names pointing at the same file.
    market.unlink()
    market.hardlink_to(data)
    qa.desktop.unlink()
    qa.install("/UPDATE")
    assert data.read_bytes() == b"preserve" and not market.samefile(data)
    assert not qa.desktop.exists() and qa.start.exists()
    qa.uninstall()
    assert not qa.start.exists() and data.read_bytes() == b"preserve"

    # Simulate a prior FarDock-branded GPUI install at this same location,
    # including its Explorer verbs, and upgrade WITHOUT /D= (interactive / auto-detect).
    qa.install()
    data_dir = qa.target / "data"
    current_marker = data_dir / ".cli-manager-install-data"
    legacy_marker = data_dir / ".fardock-install-data"
    current_marker.unlink()
    legacy_marker.write_bytes(b"FarDock")
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, qa.key, 0,
                        winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
        values = {name: winreg.QueryValueEx(key, name)
                  for name in ("DisplayName", "DisplayVersion", "InstallLocation", "MarketPayload")}
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, qa.legacy_key, 0,
                            winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
        for name, (value, value_type) in values.items():
            winreg.SetValueEx(key, name, 0, value_type, value)
    winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER, qa.key, winreg.KEY_WOW64_64KEY)
    qa.write_explorer_verb("FarDock", qa.target)
    qa.install("/UPDATE", pass_d=False)
    assert qa.read("InstallLocation") == str(qa.target)
    assert qa.read("", r"\LegacyUninstall") is None
    assert legacy_marker.read_bytes() == b"FarDock" and not current_marker.exists()
    for path in (r"\shell", r"\Background\shell"):
        assert qa.read("", r"\Explorer" + path + r"\FarDock\command") is None
    qa.uninstall()

    # Direct uninstall from a legacy FarDock registration (used by maintenance reinstall/remove).
    qa.install()
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, qa.key, 0,
                        winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
        values = {name: winreg.QueryValueEx(key, name)
                  for name in ("DisplayName", "DisplayVersion", "InstallLocation", "MarketPayload")}
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, qa.legacy_key, 0,
                            winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
        for name, (value, value_type) in values.items():
            winreg.SetValueEx(key, name, 0, value_type, value)
    winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER, qa.key, winreg.KEY_WOW64_64KEY)
    qa.write_explorer_verb("FarDock", qa.target)
    qa.uninstall(legacy=True)
    assert legacy_marker.read_bytes() == b"FarDock"

    # Distinct current and legacy GPUI registrations are ambiguous; reject without mutation.
    legacy_target = qa.root / "other-install"
    legacy_data = legacy_target / "data"
    legacy_data.mkdir(parents=True)
    (legacy_data / ".fardock-install-data").write_bytes(b"FarDock")
    qa.install()
    qa.legacy_write(legacy_target)
    qa.install("/UPDATE", success=False)
    qa.install("/UPDATE", success=False, pass_d=False)
    assert qa.read("InstallLocation") == str(qa.target)
    assert qa.read("InstallLocation", r"\LegacyUninstall") == str(legacy_target)
    assert (legacy_data / ".fardock-install-data").read_bytes() == b"FarDock"
    qa.uninstall(keep_other_legacy=True)
    # Conflicting /D against an existing legacy GPUI registration must also be rejected.
    qa.install("/UPDATE", success=False)
    assert qa.read("InstallLocation") is None
    assert qa.read("InstallLocation", r"\LegacyUninstall") == str(legacy_target)
    assert (legacy_data / ".fardock-install-data").read_bytes() == b"FarDock"
    winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER, qa.legacy_key, winreg.KEY_WOW64_64KEY)

    # Early 1.5.14/1.5.15 marker text ("CLI-Manager") is accepted; tampered marker is rejected.
    legacy_marker.unlink()
    current_marker.write_bytes(b"CLI-Manager")
    qa.install()
    qa.uninstall()
    current_marker.write_bytes(b"OtherApp")
    qa.install(success=False)
    current_marker.write_bytes(b"CLI-Manager-GPUI")

    # Unrelated legacy Explorer verb pointing elsewhere must stay untouched.
    qa.write_explorer_verb("FarDock", legacy_target)
    qa.install()
    for path, arg in [(r"\shell", "%1"), (r"\Background\shell", "%V")]:
        other_cmd = qa.read("", r"\Explorer" + path + r"\FarDock\command")
        assert other_cmd == f'"{legacy_target}\\cli-manager.exe" --open-terminal "{arg}\\."', other_cmd
    qa.uninstall(keep_other_verb=True)
    for path, arg in [(r"\shell", "%1"), (r"\Background\shell", "%V")]:
        other_cmd = qa.read("", r"\Explorer" + path + r"\FarDock\command")
        assert other_cmd == f'"{legacy_target}\\cli-manager.exe" --open-terminal "{arg}\\."', other_cmd
    qa.delete_explorer_verb("FarDock")

    # Malformed legacy and current records with no path are not silently ignored.
    qa.legacy_write("")
    qa.install("/UPDATE", success=False)
    winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER, qa.legacy_key, winreg.KEY_WOW64_64KEY)
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, qa.key, 0,
                            winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
        winreg.SetValueEx(key, "DisplayName", 0, winreg.REG_SZ, "CLI-Manager (GPUI)")
    qa.install("/UPDATE", success=False)
    winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER, qa.key, winreg.KEY_WOW64_64KEY)

    qa.install("/NS")
    assert not qa.start.exists() and not qa.desktop.exists()
    qa.uninstall()
    qa.desktop.write_bytes(b"not our shortcut")
    qa.install()
    qa.uninstall()
    assert not qa.start.exists() and qa.desktop.read_bytes() == b"not our shortcut"
    assert data.read_bytes() == b"preserve" and inside.exists()

    # Verify data-deletion uninstall cleanly removes a migrated FarDock data folder
    # without deleting .fardock-install-data prematurely before FinishDataRemoval.
    qa.setup = qa.root / f"CLI-Manager_{VERSION}_x64-delete-setup.exe"
    qa.build(Path(os.environ["SystemRoot"]) / "System32/where.exe", delete_data=True)
    current_marker.unlink()
    legacy_marker.write_bytes(b"FarDock")
    nested = data_dir / "nested"
    nested.mkdir()
    (nested / "item.txt").write_bytes(b"remove-me")
    inside.unlink()
    qa.install()
    qa.uninstall()
    assert not data_dir.exists()
    print("OK: isolated GPUI install, Tauri-safe ID, legacy FarDock auto-detect migration, uninstall and data removal, verb cleanup, dual-registration refusal, marker validation, market payload, update, shortcuts and data retention")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp:
        qa = Sandbox(Path(tmp))
        try:
            smoke(qa)
        finally:
            qa.cleanup()
