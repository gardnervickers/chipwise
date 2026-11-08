#!/usr/bin/env python3
"""Fetch exact camlib sources, verify them, and apply the wasm32 patch.

An unexpected or edited vendor tree is preserved and rejected.
"""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
COMMIT = "d05c0df8d74d6b766e1460da4c70010005e676f8"
ARCHIVE_SHA256 = "56888877d54f1b1f687770e173808715d3a05f4299c7f6a52052efa983633922"
DESTINATION = ROOT / "vendor/camlib"
STAMP = ".chipwise-source.json"


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def tree_files(root: Path) -> dict[str, str]:
    return {
        str(path.relative_to(root)): sha256(path)
        for path in sorted(root.rglob("*"))
        if path.is_file() and path.name != STAMP and "target" not in path.relative_to(root).parts
    }


def fetch() -> None:
    provenance = json.loads((ROOT / "upstream-sources.json").read_text())["camlib"]
    if provenance["commit"] != COMMIT or provenance["archive_sha256"] != ARCHIVE_SHA256:
        raise SystemExit("camlib provenance differs from the fetcher's pinned source")
    declared = provenance.get("patches") or [{"path": provenance["patch"]}]
    patch_paths = []
    patches = []
    for entry in declared:
        path = (ROOT / entry["path"]).resolve()
        if not path.is_relative_to(ROOT) or path.suffix != ".patch":
            raise SystemExit("camlib patch must be a repository-local .patch file")
        actual = sha256(path)
        if entry.get("sha256", actual) != actual:
            raise SystemExit(f"camlib patch differs from declared provenance: {entry['path']}")
        patch_paths.append(path)
        patches.append({"path": str(path.relative_to(ROOT)), "sha256": actual})
    patch_hash = hashlib.sha256(json.dumps(patches, sort_keys=True).encode()).hexdigest()
    if DESTINATION.exists():
        try:
            stamp = json.loads((DESTINATION / STAMP).read_text())
        except (OSError, ValueError):
            raise SystemExit(f"{DESTINATION} has no verified source stamp; preserving it. Move it aside before fetching.")
        current = stamp.get("patch_sha256") == patch_hash and stamp.get("patches") == patches
        legacy = len(patches) == 1 and "patches" not in stamp and stamp.get("patch_sha256") == patches[0]["sha256"]
        if stamp.get("commit") != COMMIT or not (current or legacy):
            raise SystemExit(f"{DESTINATION} has a different dependency pin or patch; preserving it. Move it aside before fetching.")
        if stamp.get("files") != tree_files(DESTINATION):
            raise SystemExit(f"{DESTINATION} has local changes; preserving it. Move it aside before fetching.")
        print(f"camlib {COMMIT[:12]} verified")
        return

    DESTINATION.parent.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="camlib-", dir=DESTINATION.parent) as work_dir:
        work = Path(work_dir)
        archive = work / "source.tar.gz"
        cached=os.environ.get("CHIPWISE_CAMLIB_ARCHIVE")
        # Credentials remain within Robo-Gardner's managed helper.
        if cached:
            shutil.copyfile(cached,archive)
        else:
            if shutil.which("robo-gh") is None:
                raise SystemExit("robo-gh is required. Provision with robo-github-setup and sync-robo-github-token.")
            with archive.open("wb") as output:
                subprocess.run(["robo-gh","api",f"repos/stevecad/camlib/tarball/{COMMIT}"],stdout=output,check=True)
        actual = sha256(archive)
        if actual != ARCHIVE_SHA256:
            raise SystemExit(f"camlib archive checksum mismatch: expected {ARCHIVE_SHA256}, received {actual}")
        extracted = work / "source"
        extracted.mkdir()
        with tarfile.open(archive) as bundle:
            bundle.extractall(extracted, filter="data")
        entries = list(extracted.iterdir())
        if len(entries) != 1 or not entries[0].is_dir():
            raise SystemExit("camlib archive has an unexpected directory layout")
        source = entries[0]
        for patch in patch_paths:
            subprocess.run(["patch", "-p1", "--batch", "--forward", "-i", str(patch)], cwd=source, check=True)
        (source / STAMP).write_text(json.dumps({
            "repository": "https://github.com/stevecad/camlib",
            "commit": COMMIT,
            "archive_sha256": ARCHIVE_SHA256,
            "patch_sha256": patch_hash,
            "patches": patches,
            "files": tree_files(source),
        }, sort_keys=True, indent=2) + "\n")
        os.rename(source, DESTINATION)
    print(f"camlib {COMMIT[:12]} fetched and patched")


if __name__ == "__main__":
    try:
        fetch()
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
