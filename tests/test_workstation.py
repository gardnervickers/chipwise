"""Focused checks for the workstation source snapshot protocol."""

import argparse
from importlib.util import module_from_spec, spec_from_file_location
import io
import json
import os
from pathlib import Path
import subprocess
import tarfile

import pytest


RUNNER = Path(__file__).resolve().parents[1] / "scripts" / "workstation.py"
SPEC = spec_from_file_location("workstation", RUNNER)
workstation = module_from_spec(SPEC)
SPEC.loader.exec_module(workstation)


def git(path, *args, input=None):
    return subprocess.check_output(["git", "-C", str(path), *args], input=input).strip()


def fixture_commit(path, message, *parents):
    args = [part for parent in parents for part in ("-p", parent)]
    tree = git(path, "write-tree").decode()
    return git(path, "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
               "commit-tree", tree, *args, "-m", message).decode()


def test_snapshot_preserves_dirty_tree_and_merge_base(tmp_path):
    source = tmp_path / "local"
    source.mkdir()
    git(source, "init", "--quiet")
    (source / ".gitignore").write_text("scratch/\n")
    (source / "changed").write_text("base\n")
    (source / "removed").touch()
    git(source, "add", "--", ".gitignore", "changed", "removed")
    base = fixture_commit(source, "base")
    (source / "branch").touch()
    git(source, "add", "--", "branch")
    head = fixture_commit(source, "head", base)
    git(source, "update-ref", "HEAD", head)
    git(source, "update-ref", "refs/remotes/origin/main", base)

    (source / "changed").write_text("working contents\n")
    (source / "changed").chmod(0o751)
    (source / "removed").unlink()
    (source / "new script").write_text("explicit addition\n")
    (source / "new link").symlink_to("new script")
    (source / "other").touch()
    (source / "scratch").mkdir()
    (source / "scratch" / "ignored").touch()
    (source / "cam" / "spikes").mkdir(parents=True)
    (source / "cam" / "spikes" / "excluded").touch()
    old_index = (source / ".git/index").read_bytes()
    args = argparse.Namespace(add=["new script", "new link"], command=["true"])

    payload = io.BytesIO()
    workstation.snapshot(source, args, payload)
    header = json.loads(payload.readline())
    target = tmp_path / "remote"
    workstation.restore_git(target, header, payload)
    workstation.unpack_sources(target, payload)
    workstation.verify_sources(target, header["manifest"])

    assert git(target, "rev-parse", "HEAD").decode() == head
    assert git(target, "merge-base", "HEAD", "origin/main").decode() == base
    assert git(target, "show", "HEAD:changed") == b"base"
    assert (target / "changed").read_text() == "working contents\n"
    assert (target / "changed").stat().st_mode & 0o777 == 0o751
    assert (target / "new link").readlink() == Path("new script")
    assert (target / "new link").read_text() == "explicit addition\n"
    assert not (target / "removed").exists()
    assert not (target / "other").exists()
    assert not (target / "scratch").exists()
    assert not (target / "cam").exists()
    assert (source / ".git/index").read_bytes() == old_index

    for name in ("changed", "absent", "scratch/ignored", "cam/spikes/excluded", "../outside", ".git"):
        with pytest.raises(ValueError):
            workstation.selected_files(source, [name])


@pytest.mark.parametrize("alteration", ["content", "mode", "link", "extra-file", "extra-dir", "missing"])
def test_manifest_rejects_transfer_mismatches(tmp_path, alteration):
    script = tmp_path / "script"
    script.write_bytes(b"input")
    script.chmod(0o751)
    link = tmp_path / "link"
    link.symlink_to("script")
    manifest = {
        "script": workstation.descriptor("file", 0o751, b"input"),
        "link": workstation.descriptor("link", 0o777, "script"),
    }
    if alteration == "content":
        script.write_bytes(b"other")
    elif alteration == "mode":
        script.chmod(0o640)
    elif alteration == "link":
        link.unlink()
        link.symlink_to("other")
    elif alteration == "extra-file":
        (tmp_path / "other").touch()
    elif alteration == "extra-dir":
        (tmp_path / "other").mkdir()
    else:
        script.unlink()

    with pytest.raises(ValueError, match="source manifest differs"):
        workstation.verify_sources(tmp_path, manifest)


def test_extraction_does_not_follow_a_symlink_parent(tmp_path):
    payload = io.BytesIO()
    with tarfile.open(fileobj=payload, mode="w:gz") as archive:
        link = tarfile.TarInfo("symlink")
        link.type = tarfile.SYMTYPE
        link.linkname = ".."
        archive.addfile(link)
        archive.addfile(tarfile.TarInfo("symlink/unsafe"), io.BytesIO())
    payload.seek(0)
    with pytest.raises(ValueError, match="crosses a symbolic link"):
        workstation.unpack_sources(tmp_path, payload)
    assert not (tmp_path.parent / "unsafe").exists()


def test_timestamp_reuse_follows_identity_and_detects_mutation(tmp_path):
    source = tmp_path / "source"
    source.mkdir()
    path = source / "build-input"
    path.write_bytes(b"original")
    manifest = {"build-input": workstation.descriptor("file", path.stat().st_mode & 0o777, b"original")}
    target = tmp_path / "target"

    with workstation.build_timestamps(source, target, manifest):
        target.mkdir()
        first = path.stat().st_mtime_ns
    with workstation.build_timestamps(source, target, manifest):
        assert target.is_dir()
        assert path.stat().st_mtime_ns == first
        path.write_bytes(b"modified by command")

    path.write_bytes(b"original")
    os.utime(path, ns=(first, first))
    with workstation.build_timestamps(source, target, manifest):
        assert path.stat().st_mtime_ns > first
    with pytest.raises(RuntimeError):
        with workstation.build_timestamps(source, target, manifest):
            raise RuntimeError("simulated cancellation")
    with workstation.build_timestamps(source, target, manifest):
        assert not target.exists()
