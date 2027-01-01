"""Collect license and notice files from the locked target dependency graph."""

import base64
import json
import mmap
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
        # erweixin/RaTeX@9085bdd60c67d5fa1efeb1f46e9b3dcebebf7e54/LICENSE
        # The embedded KaTeX fonts have a separate OFL notice in assets/THIRD-PARTY.txt.
        if (package["repository"] == "https://github.com/erweixin/RaTeX"
                and package["version"] == "0.1.16" and package["name"] in {
                    "ratex-font", "ratex-font-loader", "ratex-katex-fonts", "ratex-layout",
                    "ratex-lexer", "ratex-parser", "ratex-render", "ratex-types", "ratex-unicode-font",
                }):
            return ["MIT License\n\nCopyright (c) erweixin\n\n" + standard["MIT"]]
        if (package["name"], package["version"]) == ("qrcodegen", "1.8.0"):
            # The published crate carries its complete MIT notice only in the Rust header.
            source = (package_dir(package) / "src/lib.rs").read_text(encoding="utf-8")
            header, end, _ = source.partition("*/")
            if (header.startswith("/*") and end and "Copyright (c) Project Nayuki." in header
                    and "Permission is hereby granted" in header and "without warranty" in header):
                return ["\n".join(line.removeprefix(" * ").rstrip() for line in header.splitlines()[1:]).strip()]
        if package["repository"] == "https://github.com/madsmtm/objc2":
            # Repository-level LICENSE.txt at 5237cbf0 and LICENSE.md at d7d2fa23.
            return ["Copyright (c) Steven Sheldon\nContributors: Mads Marquart and the objc2 contributors\n\n"
                    + standard["MIT"]]
        if (package["name"], package["version"]) == ("taffy", "0.16.1"):
            # DioxusLabs/taffy d0ab9cf7344d702d2d24774d31e5237bde989c14, LICENSE.
            return [
                "Copyright (c) 2018 Visly Inc.\nCopyright (c) 2026 Taffy Authors\n\n"
                + standard["MIT"]
            ]
        if (package["name"], package["version"]) == ("seahash", "4.1.0"):
            return ["Copyright (c) " + ", ".join(package["authors"]) + "\n\n" + standard["MIT"]]
    raise ValueError(f"Check license manually: {package['id']}")


def dependencies(target, manifest=None):
    return json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--offline", "--format-version", "1",
        "--filter-platform", target,
        *(["--manifest-path", str(manifest)] if manifest else []),
    ]))


def external(metadata):
    # Path dependencies are this repository's own code.
    return [p for p in metadata["packages"]
            if p["source"] and p["id"] not in metadata["workspace_members"]]


def main(destination, executable, version, target="x86_64-pc-windows-msvc"):
    public = Path(__file__).with_name("market.pub").read_bytes().strip()
    if len(base64.b64decode(public, validate=True)) != 32:
        raise ValueError("Invalid packaging/market.pub")
    with executable.open("rb") as stream:
        with mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as binary:
            if binary.find(public) < 0:
                raise ValueError("Executable lacks the official market key; rebuild before packaging")
            community = Path(__file__).with_name("community.pub").read_bytes().strip()
            if community and binary.find(community) < 0:
                raise ValueError("Executable lacks the community market key; rebuild before packaging")
        if target == "aarch64-apple-darwin":
            label = "macOS arm64"
            if executable.name != "cli-manager" or stream.read(8) != bytes.fromhex("cffaedfe0c000001"):
                raise ValueError("Packaging requires an arm64 Mach-O cli-manager")
        elif target == "x86_64-pc-windows-msvc":
            label = "Windows x64"
            stream.seek(0x3C)
            stream.seek(struct.unpack("<I", stream.read(4))[0])
            if executable.name != "cli-manager.exe" or stream.read(6) != b"PE\0\0\x64\x86":
                raise ValueError("Packaging requires a Windows x64 cli-manager.exe")
        else:
            raise ValueError(f"Unsupported target: {target}")
    metadata = dependencies(target)
    if not any(p["id"] in metadata["workspace_members"] and p["name"] == "cli-manager"
               and p["version"] == version for p in metadata["packages"]):
        raise ValueError("Executable does not match CLI-Manager package version")
    packages = {p["id"]: p for p in external(metadata)}
    # Native plugins embedded in the executable; keep in step with src/plugins/bundled.rs.
    if target == "x86_64-pc-windows-msvc":
        plugin = Path(__file__).resolve().parents[1] / "examples/plugins/clim-remote/Cargo.toml"
        packages.update((p["id"], p) for p in external(dependencies(target, plugin)))
    packages = list(packages.values())
    serde_dir = package_dir(next(p for p in packages if p["name"] == "serde"))
    standard = {kind: (serde_dir / f"LICENSE-{kind}").read_text(encoding="utf-8").strip()
                for kind in ("APACHE", "MIT")}
    lines = [
        "CLI-Manager — Third-party notices",
        (Path(__file__).resolve().parents[1] / "assets" / "THIRD-PARTY.txt").read_text(encoding="utf-8"),
        f"{label} Rust dependencies, including build tools. Source archives are linked below.",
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
    main(Path(sys.argv[1]), Path(sys.argv[2]), *sys.argv[3:])
