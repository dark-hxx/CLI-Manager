"""Collect license and notice files from the locked Windows dependency graph."""

import json
import struct
import subprocess
import sys
from pathlib import Path


def package_dir(package):
    return Path(package["manifest_path"]).parent


def notices(package, standard):
    copies = [
        file.read_text(encoding="utf-8-sig").strip()
        for file in sorted(package_dir(package).iterdir())
        if file.is_file()
        and file.name.lower().startswith(("license", "licence", "notice", "copyright", "copying", "unlicense"))
    ]
    if copies:
        return copies

    # Some crates omit the workspace license in their crates.io archive.
    # Serde ships the unmodified, generic Apache and MIT license texts.
    license_id = package["license"] or ""
    if "Apache-2.0" in license_id.replace("/", " OR ").split(" OR "):
        return [standard["APACHE"]]
    if license_id == "MIT":
        if (package["name"], package["version"]) == ("taffy", "0.16.1"):
            # DioxusLabs/taffy d0ab9cf7344d702d2d24774d31e5237bde989c14, LICENSE.
            return [
                "Copyright (c) 2018 Visly Inc.\nCopyright (c) 2026 Taffy Authors\n\n"
                + standard["MIT"]
            ]
        if (package["name"], package["version"]) == ("seahash", "4.1.0"):
            return ["Copyright (c) " + ", ".join(package["authors"]) + "\n\n" + standard["MIT"]]
    raise ValueError(f"Check license manually: {package['id']}")


def main(destination, executable, version):
    with executable.open("rb") as stream:
        stream.seek(0x3C)
        stream.seek(struct.unpack("<I", stream.read(4))[0])
        if stream.read(6) != b"PE\0\0\x64\x86":
            raise ValueError("Packaging requires a Windows x64 executable")
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--offline", "--format-version", "1",
        "--filter-platform", "x86_64-pc-windows-msvc",
    ]))
    if executable.name != "cli-manager.exe":
        raise ValueError("Expected cli-manager.exe from Cargo")
    if not any(p["id"] in metadata["workspace_members"] and p["name"] == "cli-manager"
               and p["version"] == version for p in metadata["packages"]):
        raise ValueError("Executable does not match CLI-Manager package version")
    packages = [p for p in metadata["packages"] if p["id"] not in metadata["workspace_members"]]
    serde_dir = package_dir(next(p for p in packages if p["name"] == "serde"))
    standard = {kind: (serde_dir / f"LICENSE-{kind}").read_text(encoding="utf-8").strip()
                for kind in ("APACHE", "MIT")}
    lines = [
        "CLI-Manager — Third-party notices",
        (Path(__file__).resolve().parents[1] / "assets" / "THIRD-PARTY.txt").read_text(encoding="utf-8"),
        "Windows x64 Rust dependencies, including build tools. Source archives are linked below.",
        "",
    ]
    texts = {}
    for package in sorted(packages, key=lambda p: p["id"]):
        name, version = package["name"], package["version"]
        refs = [texts.setdefault(text, len(texts) + 1) for text in notices(package, standard)]
        lines.extend([
            f"{name} {version} — {package['license']} — " + ", ".join(f"[{r}]" for r in refs),
            f"Source: https://crates.io/api/v1/crates/{name}/{version}/download",
            "",
        ])
    for text, number in texts.items():
        lines.extend([f"===== [{number}] =====", text, ""])
    destination.write_text("\n".join(lines), encoding="utf-8")
    print(f"{len(packages)} dependencies, {len(texts)} license and notice texts")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3])
