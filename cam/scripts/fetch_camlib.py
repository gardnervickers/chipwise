#!/usr/bin/env python3
"""Materialize pinned STEP dependencies and optionally the legacy port source."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
STAMP = ".chipwise-source.json"


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def tree_files(root: Path) -> dict[str, str]:
    result = {}
    for directory, dirs, files in os.walk(root):
        dirs[:] = [name for name in dirs if name not in {".git", "target"}]
        files.extend(name for name in dirs if (Path(directory) / name).is_symlink())
        for name in files:
            path = Path(directory) / name
            relative = str(path.relative_to(root))
            if relative == STAMP:
                continue
            if path.is_symlink():
                result[relative] = "symlink:" + os.readlink(path)
            else:
                executable = bool(path.stat().st_mode & stat.S_IXUSR)
                result[relative] = f"{'100755' if executable else '100644'}:{sha256(path)}"
    return result


def git(directory: Path, *args: str) -> str:
    return subprocess.check_output(
        ["git", "-c", "credential.helper=", "-c", "core.autocrlf=false", "-C",
         str(directory), *args],
        env={**os.environ, "GIT_TERMINAL_PROMPT": "0"}, text=True,
    ).strip()


def read_archive(archive: Path, work: Path, expected: str) -> Path:
    actual = sha256(archive)
    if actual != expected:
        raise SystemExit(f"Archive checksum mismatch: expected {expected}, got {actual}")
    extracted = work / "archive"
    extracted.mkdir()
    with tarfile.open(archive) as bundle:
        bundle.extractall(extracted, filter="data")
    entries = list(extracted.iterdir())
    if len(entries) != 1 or not entries[0].is_dir():
        raise SystemExit("Unexpected source archive layout")
    source = entries[0]
    git(source, "init", "-q")
    return source


def checkout(work: Path, pin: dict) -> Path:
    source = work / "source"
    source.mkdir()
    git(source, "init", "-q")
    git(source, "fetch", "--depth", "1", pin["repository"], pin["commit"])
    if (git(source, "rev-parse", "FETCH_HEAD") != pin["commit"]
            or git(source, "rev-parse", "FETCH_HEAD^{tree}") != pin["git_tree"]):
        raise SystemExit(f"Unexpected source commit or tree for {pin['repository']}")
    # Validate Git objects before covering the exact checked-out files in the patched source stamp.
    git(source, "fsck", "--no-reflogs", "--full")
    git(source, "checkout", "--quiet", "--detach", "FETCH_HEAD")
    return source


def fetch(name: str, pin: dict) -> None:
    dest = ROOT / pin["materialized_path"]
    patches = []
    for patch in pin["patches"]:
        path = (ROOT / patch["path"]).resolve()
        if not path.is_relative_to(ROOT) or sha256(path) != patch["sha256"]:
            raise SystemExit(f"{name} patch differs from its pin: {patch['path']}")
        patches.append(path)

    expected = {key: pin[key] for key in ("repository", "commit", "git_tree", "patches")}
    if dest.exists():
        try:
            stamp = json.loads((dest / STAMP).read_text())
            installed = stamp.pop("files")
        except (OSError, ValueError, KeyError) as error:
            raise SystemExit(f"{dest} has no valid source stamp. Move it aside to refetch.") from error
        if stamp != expected or installed != tree_files(dest):
            raise SystemExit(f"{dest} has a different pin or local edits. Move it aside to refetch.")
        print(f"{name} {pin['commit'][:12]} verified")
        return

    dest.parent.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=f"{name}-", dir=dest.parent) as scratch:
        work = Path(scratch)
        archive = work / "source.tar.gz"
        cached = os.environ.get("CHIPWISE_CAMLIB_ARCHIVE") if name == "camlib" else None
        helper = shutil.which("robo-gh") if name == "camlib" else None
        if cached:
            source = read_archive(Path(cached), work, pin["archive_sha256"])
        elif helper:
            endpoint = f"repos/stevecad/camlib/tarball/{pin['commit']}"
            with archive.open("wb") as out:
                process = subprocess.run([helper, "api", endpoint], stdout=out)
            if process.returncode:
                print("robo-gh archive unavailable. Trying the public Git source.", file=sys.stderr)
                source = checkout(work, pin)
            else:
                source = read_archive(archive, work, pin["archive_sha256"])
        else:
            source = checkout(work, pin)
        for patch in patches:
            git(source, "apply", "--whitespace=nowarn", str(patch))
        shutil.rmtree(source / ".git")
        (source / STAMP).write_text(json.dumps(
            {**expected, "files": tree_files(source)}, sort_keys=True, indent=2,
        ) + "\n")
        source.rename(dest)
    print(f"{name} {pin['commit'][:12]} fetched and patched")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port-source", action="store_true",
                        help="also materialize camlib (port source only, not built by the workspace)")
    args = parser.parse_args()
    try:
        for name, pin in json.loads((ROOT / "upstream-sources.json").read_text()).items():
            if name == "camlib":
                print("camlib: port source only, not built by the workspace")
                if not args.port_source:
                    continue
            fetch(name, pin)
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
