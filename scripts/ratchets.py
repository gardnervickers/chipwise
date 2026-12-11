#!/usr/bin/env python3
"""Run every allowance ratchet in seconds, before each handoff.

usage: scripts/ratchets.sh [--list]

A ratchet scans the sources against an allowance file (*.allow.json): the
kind and setting literals, the standard trig calls, the stock model's names
and the strategies' private stock types. About half of the landing rounds on
9 December went red, nearly all on these, each after a 10 to 20 minute round
trip; here they fail in seconds, so every handoff runs them (AGENTS.md
"Tests").

The Rust ratchets are the test binaries under crates/*/tests/ that read an
allowance file. They are built alone, which compiles only their crates'
libraries, usually already built by the worker's focused tests. The Node
ratchets are the workbench tests that read one. Both are found by scanning,
so a new ratchet joins without a list to keep.

A count over its allowance needs the literal or call removed. A count under
it only needs the allowance lowered, which the lane also does on landing.
"""
import argparse
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import rust_tests  # noqa: E402

RUST_MARKER = ".allow.json"
NODE_MARKER = re.compile(r"\.allow\b")
NODE_TESTS = ("cam/*/tests/*.test.mjs",)


def rust_ratchets(root=ROOT):
    """(package, test binary) for every crates/<package>/tests/<binary>.rs that reads an allowance file."""
    found = []
    for path in sorted((root / "crates").glob("*/tests/*.rs")):
        if RUST_MARKER in path.read_text(errors="replace"):
            found.append((path.parts[-3], path.stem))
    return found


def node_ratchets(root=ROOT):
    """Repository-relative Node test files that read an allowance file."""
    return [str(path.relative_to(root)) for pattern in NODE_TESTS for path in sorted(root.glob(pattern))
            if NODE_MARKER.search(path.read_text(errors="replace"))]


def rust_command(ratchets, nextest, profile="quick"):
    packages = [arg for package in sorted({package for package, _ in ratchets}) for arg in ("-p", package)]
    binaries = [arg for _, binary in ratchets for arg in ("--test", binary)]
    if nextest:
        return ["cargo", "nextest", "run", "--locked", "--cargo-profile", profile, "--profile", "ci",
                *packages, *binaries]
    return ["cargo", "test", "--locked", "--profile", profile, *packages, *binaries]


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--list", action="store_true", help="print the ratchets and exit")
    args = parser.parse_args(argv)
    rust, node = rust_ratchets(), node_ratchets()
    if args.list:
        for package, binary in rust:
            print(f"{package} {binary}")
        for path in node:
            print(path)
        return 0
    env = {**os.environ, "RAYON_NUM_THREADS": os.environ.get("RAYON_NUM_THREADS", "2")}
    failed = []
    # Workers build with the quick profile; the lane sets CHIPWISE_CARGO_PROFILE=ci.
    profile = os.environ.get("CHIPWISE_CARGO_PROFILE", "quick")
    for name, command in (("Rust ratchets", rust_command(rust, rust_tests.has_nextest(), profile)),
                          ("Node ratchets", ["node", "--test", *node])):
        print(f"== {name}", flush=True)
        if subprocess.run(command, cwd=ROOT, env=env).returncode:
            failed.append(name)
    if failed:
        print("Ratchets failed: " + ", ".join(failed), file=sys.stderr)
        return 1
    print("Ratchets passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
