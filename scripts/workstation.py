#!/usr/bin/env python3
"""Run a command in a verified Chipwise snapshot on the NixOS workstation."""

import argparse
from contextlib import contextmanager
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import shlex
import shutil
import signal
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import uuid


HOST = "gvickers@nixos.local"
SSH = ["ssh", "-F", "/dev/null", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes",
       "-o", "IdentityAgent=none", "-o", "ConnectTimeout=10", "-i",
       str(Path.home() / ".ssh/codex_ed25519"), HOST]
CACHE_NAME = "chipwise-workstation"
CACHE_LIMIT = 64 * 1024**3
MIN_FREE = 96 * 1024**3
HEADER_LIMIT = 4 * 1024**2


def git(root, *args, input=None):
    return subprocess.check_output(["git", "-C", str(root), *args], input=input)


def path_list(output):
    return {os.fsdecode(name) for name in output.split(b"\0") if name}


def relative_path(name):
    path = PurePosixPath(name)
    if (not path.parts or path.is_absolute() or path.as_posix() != name
            or any(part in {"..", ".git"} for part in path.parts)):
        raise ValueError(f"Expected a repository-relative file path, got {name!r}")
    return path


def selected_files(root, additions):
    tracked = set()
    for entry in git(root, "ls-files", "--stage", "-z").split(b"\0"):
        if not entry:
            continue
        flags, name = entry.split(b"\t", 1)
        mode, _, stage = flags.split()
        if stage != b"0" or mode == b"160000":
            raise ValueError(f"Cannot snapshot unmerged index entries or submodules: {os.fsdecode(name)!r}")
        tracked.add(os.fsdecode(name))
    explicit = set(additions)
    if explicit:
        for name in explicit:
            relative_path(name)
        untracked = path_list(git(root, "--literal-pathspecs", "ls-files", "--others",
                                  "--exclude-standard", "-z", "--", *sorted(explicit)))
        for name in explicit:
            if name not in untracked or name == "cam/spikes" or name.startswith("cam/spikes/"):
                raise ValueError(f"--add must name an individual unignored source file: {name!r}")
    return tracked, explicit


def capture_file(root, name):
    path = relative_path(name)
    if any((root / parent).is_symlink() for parent in path.parents):
        return None
    file = root / path
    try:
        mode = file.lstat().st_mode
    except (FileNotFoundError, NotADirectoryError):
        return None
    if stat.S_ISLNK(mode):
        return "link", 0o777, os.readlink(file)
    if stat.S_ISDIR(mode):
        return None
    if not stat.S_ISREG(mode):
        raise ValueError(f"Source is neither a regular file nor a symlink: {name!r}")
    return "file", mode & 0o777, file.read_bytes()


def descriptor(kind, mode, content):
    identity = hashlib.sha256(content).hexdigest() if kind == "file" else content
    return [kind, mode, identity]


def write_sources(root, additions, output):
    tracked, explicit = selected_files(root, additions)
    manifest = {}
    with tarfile.open(fileobj=output, mode="w:gz", compresslevel=3) as archive:
        for name in sorted(tracked | explicit):
            captured = capture_file(root, name)
            if captured is None:
                if name in explicit:
                    raise ValueError(f"Explicit source file disappeared: {name!r}")
                continue
            kind, mode, content = captured
            info = tarfile.TarInfo(name)
            info.mode = mode
            manifest[name] = descriptor(kind, mode, content)
            if kind == "file":
                info.size = len(content)
                archive.addfile(info, io.BytesIO(content))
            else:
                info.type = tarfile.SYMTYPE
                info.linkname = content
                archive.addfile(info)
    return manifest


def write_history(root, output):
    head = git(root, "rev-parse", "HEAD").decode().strip()
    main = subprocess.run(["git", "-C", str(root), "rev-parse", "--verify", "--quiet",
                           "refs/remotes/origin/main"], stdout=subprocess.PIPE, check=False)
    if main.returncode not in {0, 1}:
        raise subprocess.CalledProcessError(main.returncode, main.args)
    main = main.stdout.decode().strip()
    boundaries = ([head] if not main else subprocess.run(
        ["git", "-C", str(root), "merge-base", "--all", head, main], stdout=subprocess.PIPE,
        check=False).stdout.decode().split())
    if boundaries:
        commits = git(root, "rev-list", head, *([main] if main else []), "--not", *boundaries)
    else:
        boundaries = [head, main]
        commits = b""
    stops = "\n".join(boundaries) + "\n"
    objects = git(root, "rev-list", "--objects", "--no-object-names", "--no-walk", "--stdin",
                  input=commits + stops.encode())
    subprocess.run(["git", "-C", str(root), "pack-objects", "--stdout"], input=objects,
                   stdout=output, check=True)
    return head, main, stops


def snapshot(root, args, output):
    with tempfile.TemporaryFile() as history, tempfile.TemporaryFile() as sources:
        head, main, stops = write_history(root, history)
        manifest = write_sources(root, args.add, sources)
        if git(root, "rev-parse", "HEAD").decode().strip() != head:
            raise ValueError("HEAD changed during capture. Retry from a stable checkout.")
        header = json.dumps(dict(head=head, main=main, shallow=stops, pack=history.tell(),
                                 manifest=manifest, command=args.command)).encode() + b"\n"
        if len(header) >= HEADER_LIMIT:
            raise ValueError("Source manifest exceeds the workstation runner limit")
        output.write(header)
        for part in (history, sources):
            part.seek(0)
            shutil.copyfileobj(part, output)
        output.seek(0)


def unpack_sources(root, stream):
    with tarfile.open(fileobj=stream, mode="r|gz") as archive:
        for entry in archive:
            path = root / relative_path(entry.name)
            for parent in path.relative_to(root).parents:
                if (root / parent).is_symlink():
                    raise ValueError(f"Archive path crosses a symbolic link: {entry.name!r}")
            path.parent.mkdir(parents=True, exist_ok=True)
            if entry.issym():
                path.symlink_to(entry.linkname)
            elif entry.isfile():
                with path.open("xb") as out:
                    shutil.copyfileobj(archive.extractfile(entry), out)
                path.chmod(entry.mode & 0o777)
            else:
                raise ValueError(f"Invalid archive entry: {entry.name!r}")


def verify_sources(root, expected):
    actual = {}
    directories = set()
    for directory, dirs, files in os.walk(root):
        parent = Path(directory)
        for name in list(dirs):
            if parent == root and name == ".git":
                dirs.remove(name)
            elif (parent / name).is_symlink():
                dirs.remove(name)
                files.append(name)
            else:
                directories.add((parent / name).relative_to(root).as_posix())
        for name in files:
            relative = (parent / name).relative_to(root).as_posix()
            actual[relative] = descriptor(*capture_file(root, relative))
    expected_dirs = {str(parent) for name in expected for parent in PurePosixPath(name).parents}
    expected_dirs.discard(".")
    if actual != expected or directories != expected_dirs:
        different = sorted(name for name in actual.keys() | expected.keys()
                           if actual.get(name) != expected.get(name))
        different.extend(sorted(directories ^ expected_dirs))
        raise ValueError(f"Workstation source manifest differs at {different[:12]!r}")
    digest = hashlib.sha256(json.dumps(actual, sort_keys=True).encode()).hexdigest()
    print(f"Verified workstation source: {len(actual)} files, sha256={digest}", flush=True)


def restore_git(root, header, stream):
    subprocess.run(["git", "init", "--quiet", "--template=", str(root)], check=True)
    with tempfile.TemporaryFile(dir=root.parent) as pack:
        remaining = header["pack"]
        while remaining:
            chunk = stream.read(min(remaining, 1024**2))
            if not chunk:
                raise ValueError("Incomplete Git object pack")
            pack.write(chunk)
            remaining -= len(chunk)
        pack.seek(0)
        subprocess.run(["git", "-C", str(root), "index-pack", "--stdin"], stdin=pack,
                       stdout=subprocess.DEVNULL, check=True)
    (root / ".git/shallow").write_text(header["shallow"])
    head = header["head"]
    git(root, "update-ref", "--no-deref", "HEAD", head)
    if header["main"]:
        git(root, "update-ref", "refs/remotes/origin/main", header["main"])
    git(root, "read-tree", head)
    if git(root, "rev-parse", "HEAD").decode().strip() != head:
        raise ValueError("Workstation HEAD differs from the source snapshot")


def copy_vendored_inputs(root):
    # The project fetcher validates each copy against the incoming pins and its full source stamp.
    seeds = root.parent / "vendor-seeds"
    pinned = json.loads((root / "cam/upstream-sources.json").read_text())
    for pin in pinned.values():
        path = relative_path(pin["materialized_path"])
        if path.parent != PurePosixPath("vendor"):
            raise ValueError(f"Unexpected project vendor path: {path}")
        seed = seeds / path.name
        stamp = seed / ".chipwise-source.json"
        expected = {key: pin[key] for key in ("repository", "commit", "git_tree", "patches")}
        if not stamp.is_file() or not expected.items() <= json.loads(stamp.read_text()).items():
            raise ValueError(f"Missing or outdated workstation vendor seed {seed}; see docs/integration.md")
        shutil.copytree(seed, root / "cam" / path, symlinks=True)


def guard_target(target):
    if target.exists():
        size = int(subprocess.check_output(["du", "-sb", "--", str(target)]).split()[0])
        if size > CACHE_LIMIT:
            print(f"Clearing owned workstation Cargo target at {size / 1024**3:.1f} GiB", flush=True)
            shutil.rmtree(target)


def restore_timestamps(root, manifest, previous, now):
    # Cargo compares source mtimes with its build start time. Retain an mtime only
    # for a byte- and mode-identical file in the immediately preceding snapshot.
    timestamps = {}
    for name, entry in manifest.items():
        old_entry, old_time = previous.get(name, (None, None))
        timestamp = old_time if old_entry == entry else now
        os.utime(root / name, ns=(timestamp, timestamp), follow_symlinks=False)
        timestamps[name] = [entry, timestamp]
    return timestamps


@contextmanager
def build_timestamps(root, target, manifest):
    stamp = root.parent / "timestamps.json"
    now = time.time_ns()
    try:
        previous = json.loads(stamp.read_text())
    except (FileNotFoundError, json.JSONDecodeError):
        previous = {}
    prior_files = previous.get("files", {})
    pins = "cam/upstream-sources.json"
    pins_changed = prior_files.get(pins, (None,))[0] != manifest.get(pins)
    # If the wall clock moved backward, Cargo's older build timestamps may be
    # newer than a changed file. A killed runner has no completed stamp either.
    # A new vendor seed can also contain source files with older mtimes.
    if target.exists() and (now <= previous.get("finished", now) or pins_changed):
        shutil.rmtree(target)
        prior_files = {}
    stamp.unlink(missing_ok=True)
    timestamps = restore_timestamps(root, manifest, prior_files, now)
    yield
    unchanged = {}
    for name, recorded in timestamps.items():
        captured = capture_file(root, name)
        if (captured is not None and descriptor(*captured) == recorded[0]
                and (root / name).lstat().st_mtime_ns == recorded[1]):
            unchanged[name] = recorded
    pending = stamp.with_suffix(".pending")
    pending.write_text(json.dumps(dict(finished=max(now, time.time_ns()), files=unchanged)))
    pending.replace(stamp)


@contextmanager
def workstation_slot():
    import fcntl

    lane = Path.home() / ".cache" / CACHE_NAME
    lane.mkdir(parents=True, exist_ok=True, mode=0o700)
    if lane.is_symlink():
        raise ValueError(f"The workstation cache must be a private directory: {lane}")
    with (lane / "lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print("Waiting for the workstation build slot", flush=True)
            fcntl.flock(lock, fcntl.LOCK_EX)
        source = lane / "source"
        target = lane / "target"
        scratch = lane / "scratch"
        if target.is_symlink():
            raise ValueError(f"The workstation target must be a private directory: {target}")
        try:
            for path in (source, scratch):
                if path.exists():
                    shutil.rmtree(path)
            guard_target(target)
            if shutil.disk_usage(lane).free < MIN_FREE:
                raise ValueError("Workstation runner requires at least 96 GiB free before a build")
            scratch.mkdir(mode=0o700)
            yield source, target, scratch
        finally:
            for path in (source, scratch):
                if path.exists():
                    shutil.rmtree(path)
            guard_target(target)


def run_workstation(stream):
    header = json.loads(stream.readline(HEADER_LIMIT))
    with workstation_slot() as (root, target, scratch):
        restore_git(root, header, stream)
        unpack_sources(root, stream)
        verify_sources(root, header["manifest"])
        target_link = root / "target"
        if os.path.lexists(target_link):
            raise ValueError("The snapshot path 'target' is reserved for the workstation Cargo cache")
        tracked = path_list(git(root, "ls-files", "-z"))
        additions = header["manifest"].keys() - tracked
        if additions:
            git(root, "--literal-pathspecs", "add", "-N", "--force", "--pathspec-from-file=-",
                "--pathspec-file-nul", input=b"".join(os.fsencode(name) + b"\0" for name in sorted(additions)))
        print(f"Workstation HEAD {header['head']}", flush=True)
        copy_vendored_inputs(root)
        # Some project tests locate native binaries relative to the checkout.
        target_link.symlink_to(target, target_is_directory=True)
        env = {**os.environ, "TMPDIR": str(scratch), "CARGO_TARGET_DIR": str(target), "CARGO_BUILD_JOBS": "8",
               "RUST_TEST_THREADS": "8", "NEXTEST_TEST_THREADS": "8", "RAYON_NUM_THREADS": "2"}
        shell = ["nix", "develop", "--no-update-lock-file", f"git+{root.as_uri()}", "-c"]
        subprocess.run([*shell, "env", "GIT_ALLOW_PROTOCOL=file", "python",
                        "cam/scripts/fetch_camlib.py"], cwd=root, stdin=subprocess.DEVNULL,
                       env=env, check=True)
        with build_timestamps(root, target, header["manifest"]):
            status = subprocess.run(["nice", "-n", "10", *shell, *header["command"]], cwd=root,
                                    stdin=subprocess.DEVNULL, env=env).returncode
        return status if status >= 0 else 128 - status


def interrupt(signum, _frame):
    raise SystemExit(128 + signum)


def client():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--add", action="append", default=[], metavar="PATH",
                        help="include an individual untracked source path, relative to the repository")
    parser.add_argument("--timeout", type=int, default=7200, metavar="SECONDS",
                        help="maximum workstation lifetime, including lock wait (default 7200)")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if not args.command or args.command.pop(0) != "--" or not args.command:
        parser.error("provide -- COMMAND [ARG ...]")
    if not 1 <= args.timeout <= 21600:
        parser.error("--timeout must be between 1 and 21600 seconds")
    root = Path(os.fsdecode(git(Path.cwd(), "rev-parse", "--show-toplevel")).rstrip("\n"))
    unit = f"chipwise-workstation-{uuid.uuid4().hex[:12]}"
    worker = Path(__file__).read_text()
    remote = (shlex.join(["systemd-run", "--user", "--pipe", "--wait", "--collect", "--quiet",
                          f"--unit={unit}", f"--property=RuntimeMaxSec={args.timeout}s",
                          "--property=TimeoutStopSec=30s", "--property=KillMode=control-group"])
              + ' --setenv="PATH=$PATH" "$(command -v python3)" ' + shlex.join(["-c", worker, "--remote"]))
    with tempfile.TemporaryFile() as payload:
        snapshot(root, args, payload)
        print(f"NixOS workstation unit {unit}", file=sys.stderr, flush=True)
        return subprocess.run([*SSH, shlex.join(["bash", "-lc", remote])], stdin=payload).returncode


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--remote"]:
            signal.signal(signal.SIGTERM, interrupt)
            sys.exit(run_workstation(sys.stdin.buffer))
        sys.exit(client())
    except subprocess.CalledProcessError as error:
        print(f"Workstation runner step failed with status {error.returncode}", file=sys.stderr)
        sys.exit(error.returncode)
    except (OSError, ValueError, tarfile.TarError) as error:
        print(f"Workstation runner: {error}", file=sys.stderr)
        sys.exit(1)
