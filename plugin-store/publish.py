"""Publish verified snapshots from reviewed sources to an explicit GitHub repository."""
import base64
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey

sys.path.insert(0, str(Path(__file__).resolve().parent))
from store import INDEX_BOUND, PACKAGE_BOUND, digest, loads, regular, require, revocations, sources

SOURCE_REPOSITORY = os.environ.get("PLUGIN_SOURCE_REPOSITORY", "")
STABLE = "plugin-store-v2"
LEGACY = "plugin-store-v1"


def gh(*args):
    return subprocess.check_output(["gh", *args])


def check_repository(repository):
    require(re.fullmatch(r"[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?/[A-Za-z0-9_.-]{1,100}", repository)
            and repository.split("/")[1] not in (".", "..") and not repository.lower().endswith(".git"),
            "expected a GitHub repository in owner/name form")


def download(repository, tag, name):
    return gh("release", "download", tag, "--repo", repository, "--pattern", name, "--output", "-")


def create(tag, files, repository, target, sha):
    gh("release", "create", tag, "--repo", repository, "--target", target, "--prerelease", "--latest=false",
       "--title", tag, "--notes", f"Plugin store · source {SOURCE_REPOSITORY}@{sha}", *map(str, files))


def verify(raw, public):
    require(len(raw) <= INDEX_BOUND, "oversized index")
    envelope = loads(raw)
    payload = base64.b64decode(envelope["payload"], validate=True)
    public.verify(base64.b64decode(envelope["signature"], validate=True), payload)
    doc = loads(payload)
    require(doc["schema"] == 1 and len(doc["entries"]) <= 256 and 0 < doc["serial"] < 2**63,
            "unsupported catalog")
    revocations(doc["revoked"])
    return doc


def compare(old, new):
    require(new["serial"] > old["serial"], "refusing catalog rollback or replay")
    require(revocations(old["revoked"]) <= revocations(new["revoked"]), "lost revocation")
    published = {e["asset"]: e["manifest"] for e in old["entries"]}
    for entry in new["entries"]:
        existing = published.get(entry["asset"])
        require(existing is None or existing == entry["manifest"],
                "release contents changed; bump the plugin version")


def publish(directory, sha, tag, serial, bootstrap, public, *, repository):
    check_repository(SOURCE_REPOSITORY)
    check_repository(repository)
    # Inputs include neither user-selected URL nor paths from unverified archives.
    raw = (directory / "index.json").read_bytes()
    new = verify(raw, public)
    # Older clients deserialize every manifest before checking capabilities.
    # Even a single commands.v2 package would invalidate their entire catalog.
    require(STABLE == "plugin-store-v2" or not any("commands.v2" in entry["manifest"].get("requires", [])
                    for entry in new["entries"]),
            "commands.v2 requires a separate catalog; refusing to break plugin-store-v1")
    expected = sources()
    require(new["serial"] == serial and len(new["entries"]) == len(expected)
            and {e["asset"] for e in new["entries"]} == set(expected), "wrong snapshot or serial")
    assets = [directory / "index.json"]
    for entry in new["entries"]:
        path = directory / entry["asset"]
        require(entry["tag"] == tag and regular(path) == entry["size"] <= PACKAGE_BOUND
                and digest(path.read_bytes()) == entry["sha256"], "snapshot mismatch")
        assets.append(path)
    require(gh("api", f"repos/{SOURCE_REPOSITORY}/git/ref/heads/clim-gpui",
               "--jq", ".object.sha").decode().strip() == sha,
            "branch advanced during approval: run again from the new tip")
    target = sha
    if repository != SOURCE_REPOSITORY:
        # A separate release repository does not contain the reviewed source commit.
        name = gh("api", f"repos/{repository}", "--jq", ".full_name").decode().strip()
        require(name == repository, "release repository moved or renamed; check the configured target")
        target = gh("api", f"repos/{repository}/commits/HEAD", "--jq", ".sha").decode().strip()
        require(re.fullmatch("[0-9a-f]{40}", target), "release repository needs an initial commit")
    previous = None
    if bootstrap:
        require(STABLE != LEGACY, "cannot bootstrap over the legacy catalog")
        compare(verify(download(repository, LEGACY, "index.json"), public), new)
    else:
        previous = download(repository, STABLE, "index.json")
        compare(verify(previous, public), new)
    # Never replace old snapshot assets. Only advance the current index after all downloads match.
    create(tag, assets, repository, target, sha)
    for path in assets:
        require(download(repository, tag, path.name) == path.read_bytes(), "published bytes differ")
    if bootstrap:
        create(STABLE, assets[:1], repository, target, sha)
    else:
        require(download(repository, STABLE, "index.json") == previous, "index changed during upload")
        try:
            gh("release", "upload", STABLE, "--repo", repository, str(assets[0]), "--clobber")
        except subprocess.CalledProcessError:
            # --clobber can delete the old asset before failing. Restore only into an empty slot.
            with tempfile.TemporaryDirectory() as d:
                original = Path(d) / "index.json"
                original.write_bytes(previous)
                gh("release", "upload", STABLE, "--repo", repository, str(original))
            raise
    require(download(repository, STABLE, "index.json") == raw, "index readback failed: inspect both Releases")


def main():
    env = os.environ
    check_repository(SOURCE_REPOSITORY)
    require(env.get("GITHUB_REPOSITORY") == SOURCE_REPOSITORY and env.get("GITHUB_REF") == "refs/heads/clim-gpui"
            and env.get("GITHUB_EVENT_NAME") == "workflow_dispatch", "unexpected publication context")
    repository = env.get("PLUGIN_STORE_REPOSITORY", "")
    check_repository(repository)
    require(env.get("CONFIRM_REPOSITORY") == repository, "release repository was not confirmed")
    require(env.get("GH_TOKEN"), "missing release repository authorization")
    public = Ed25519PublicKey.from_public_bytes(base64.b64decode(env["CLI_MANAGER_PLUGIN_PUBLIC_KEY"], validate=True))
    attempt = int(env["GITHUB_RUN_ATTEMPT"])
    publish(Path("signed"), env["GITHUB_SHA"], f"plugins-{int(env['GITHUB_RUN_ID'])}-{attempt}",
            int(env["GITHUB_RUN_NUMBER"]) * 1000 + attempt, env["BOOTSTRAP"] == "true", public,
            repository=repository)


if __name__ == "__main__":
    main()
