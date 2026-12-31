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
        self.shared_key = self.base + r"\Classic"
        self.legacy_key = self.base + r"\LegacyUninstall"
        self.start = root / "Start" / "CLI-Manager.lnk"
        self.desktop = root / "Desktop.lnk"
        self.target = root / "测试 目录"
        self.setup = root / f"CLI-Manager_{VERSION}_x64-setup.exe"

    def build(self, binary):
        source = ROOT / "packaging"
        script = (source / "windows.nsi").read_text(encoding="utf-8")
        for field, value in [
            ("REGKEY", self.key),
            ("SHARED_REGKEY", self.shared_key),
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

    def install(self, flags="", success=True):
        # NSIS consumes the entire final unquoted argument including spaces.
        result = subprocess.run(f'"{self.setup}" /S {flags} /D={self.target}', timeout=45)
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
                assert current_marker.read_bytes() == b"CLI-Manager"
            for path, arg in [(r"\shell", "%1"), (r"\Background\shell", "%V")]:
                value = self.read("", r"\Explorer" + path + r"\CLI-Manager-GPUI\command")
                assert value == f'"{self.target}\\cli-manager.exe" --open-terminal "{arg}\\."', value

    def uninstall(self):
        exe = self.target / "uninstall.exe"
        assert self.read("InstallLocation") == str(self.target)
        subprocess.run(f'"{exe}" /S _?={self.target}', check=True, timeout=45)
        exe.unlink(missing_ok=True)
        assert not self.read("InstallLocation") and not (self.target / "cli-manager.exe").exists()
        assert not (self.target / MARKET.name).exists()
        for path in (r"\shell", r"\Background\shell"):
            assert not self.read("", r"\Explorer" + path + r"\CLI-Manager-GPUI\command")

    def cleanup(self):
        # Delete empty QA parents only, never application keys.
        for suffix in (r"\Explorer\Background\shell", r"\Explorer\Background", r"\Explorer\shell", r"\Explorer", ""):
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

    # A classic installation may use a quoted path. Never write its key or verb.
    classic = qa.root / "Classic"
    classic.mkdir()
    exe = classic / "cli-manager.exe"
    exe.write_bytes(b"classic")
    verb = r"\Explorer\shell\CLI-Manager\command"
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, qa.shared_key, 0,
                            winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
        winreg.SetValueEx(key, "InstallLocation", 0, winreg.REG_SZ, f'"{classic}"')
        winreg.SetValueEx(key, "DisplayVersion", 0, winreg.REG_SZ, "1.5.4")
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, qa.base + verb, 0,
                            winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
        winreg.SetValueEx(key, "", 0, winreg.REG_SZ, f'"{exe}"')

    # A classic-only registration cannot redirect a fresh install.
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, qa.shared_key, 0,
                        winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
        winreg.SetValueEx(key, "InstallLocation", 0, winreg.REG_SZ, f'"{qa.target}"')
        qa.install(success=False)
        assert not qa.read("InstallLocation")
        winreg.SetValueEx(key, "InstallLocation", 0, winreg.REG_SZ, f'"{classic}"')

    # Simulate a prior FarDock-branded install at this same location.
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
    old_verb = r"\Explorer\shell\FarDock\command"
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, qa.base + old_verb, 0,
                            winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
        winreg.SetValueEx(key, "", 0, winreg.REG_SZ, f'"{qa.target}\\cli-manager.exe" --open-terminal "%1\\."')
    qa.install("/UPDATE")
    assert qa.read("", old_verb) is None
    assert qa.read("InstallLocation") == str(qa.target)
    assert qa.read("InstallLocation", r"\LegacyUninstall") is None
    assert legacy_marker.read_bytes() == b"FarDock" and not current_marker.exists()
    qa.uninstall()

    assert qa.read("InstallLocation", r"\Classic") == f'"{classic}"'
    assert qa.read("", verb) == f'"{exe}"' and exe.read_bytes() == b"classic"
    for key in (qa.base + verb, qa.base + verb.rsplit("\\", 1)[0], qa.shared_key):
        winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER, key, winreg.KEY_WOW64_64KEY)

    # A GPUI 1.5.15 registration instead: both its marker and payload must match.
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, qa.shared_key, 0,
                            winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY) as key:
        winreg.SetValueEx(key, "InstallLocation", 0, winreg.REG_SZ, str(qa.target))
        winreg.SetValueEx(key, "DisplayVersion", 0, winreg.REG_SZ, "1.5.15")
        winreg.SetValueEx(key, "MarketPayload", 0, winreg.REG_DWORD, 1)
    legacy_marker.write_bytes(b"invalid")
    qa.install("/UPDATE", success=False)
    assert qa.read("InstallLocation", r"\Classic") == str(qa.target)
    legacy_marker.write_bytes(b"FarDock")
    qa.install("/UPDATE")
    assert qa.read("InstallLocation", r"\Classic") is None
    qa.uninstall()

    # Distinct current and legacy paths are ambiguous; reject without mutation.
    qa.install()
    qa.legacy_write(qa.root / "other-install")
    qa.install("/UPDATE", success=False)
    assert qa.read("InstallLocation") == str(qa.target)
    assert qa.read("InstallLocation", r"\LegacyUninstall") == str(qa.root / "other-install")
    qa.uninstall()
    winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER, qa.legacy_key, winreg.KEY_WOW64_64KEY)

    # Malformed legacy records with no path are not silently ignored.
    qa.legacy_write("")
    qa.install("/UPDATE", success=False)
    winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER, qa.legacy_key, winreg.KEY_WOW64_64KEY)

    qa.install("/NS")
    assert not qa.start.exists() and not qa.desktop.exists()
    qa.uninstall()
    qa.desktop.write_bytes(b"not our shortcut")
    qa.install()
    qa.uninstall()
    assert not qa.start.exists() and qa.desktop.read_bytes() == b"not our shortcut"
    assert data.read_bytes() == b"preserve" and inside.exists()
    print("OK: isolated install, legacy migration, duplicate-registration refusal, market payload, Explorer entries, update, shortcuts, uninstall and data retention")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp:
        qa = Sandbox(Path(tmp))
        try:
            smoke(qa)
        finally:
            qa.cleanup()
