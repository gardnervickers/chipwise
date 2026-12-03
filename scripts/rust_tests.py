#!/usr/bin/env python3
"""Run Rust tests for the given Cargo package selection.

usage: scripts/rust_tests.py (--workspace | -p NAME ...)

With cargo-nextest (in the dev shell) every test runs in its own process and
tests from all binaries run side by side, so one slow binary no longer holds up
the rest. Doctests, which nextest does not run, follow with `cargo test --doc`.
Without nextest it falls back to `cargo test`.

Parallelism: CHIPWISE_TEST_JOBS tests at once (default RUST_TEST_THREADS, else
8), each with a rayon pool of RAYON_NUM_THREADS threads (default 2). Tests that
build their own pools, and the wall-clock budget gates in scripts/timing.sh,
are unaffected.
"""
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROFILE = ("--profile", "ci")


def has_nextest():
    if not shutil.which("cargo-nextest"):
        return False
    return subprocess.run(("cargo", "nextest", "--version"), cwd=ROOT,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode == 0


def doc_selection(selection):
    """Drop -p packages without a library target, which `cargo test --doc` rejects."""
    if "--workspace" in selection:
        return list(selection)
    metadata = json.loads(subprocess.check_output(
        ("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"), cwd=ROOT))
    libraries = {package["name"] for package in metadata["packages"]
                 if any(kind in {"lib", "rlib", "proc-macro"}
                        for target in package["targets"] for kind in target["kind"])}
    names = [name for flag, name in zip(selection[::2], selection[1::2]) if flag == "-p"]
    return [arg for name in names if name in libraries for arg in ("-p", name)]


def commands(selection, nextest):
    if not nextest:
        return [("cargo", "test", "--locked", *PROFILE, *selection)]
    jobs = os.environ.get("CHIPWISE_TEST_JOBS") or os.environ.get("RUST_TEST_THREADS") or "8"
    run = [("cargo", "nextest", "run", "--locked", "--cargo-profile", "ci", "--profile", "ci",
            "--test-threads", jobs, *selection)]
    docs = doc_selection(selection)
    return run + ([("cargo", "test", "--locked", *PROFILE, "--doc", *docs)] if docs else [])


def main(argv):
    if not argv:
        print(__doc__, file=sys.stderr)
        return 2
    env = os.environ.copy()
    env.setdefault("RAYON_NUM_THREADS", "2")
    for command in commands(argv, has_nextest()):
        print("+ " + " ".join(command), flush=True)
        result = subprocess.run(command, cwd=ROOT, env=env)
        if result.returncode:
            return result.returncode
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
