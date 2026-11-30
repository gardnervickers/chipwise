#!/usr/bin/env python3
"""Reject commits that change both the G1 extension and a protected core crate."""

import argparse
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
EXTENSION = "crates/chipwise-gate-extension/"
PROTECTED = tuple(
    f"crates/chipwise-{name}/"
    for name in ("geom", "contact", "stockview", "camcore", "kinematics", "post")
)


def git(*args):
    return subprocess.check_output(
        ["git", *args], cwd=ROOT, encoding="utf-8", errors="surrogateescape"
    )


def violations(commit_range):
    for commit_and_parents in git("rev-list", "--parents", commit_range, "--").splitlines():
        commit, *parents = commit_and_parents.split()
        # A merge changes the tree relative to the branch receiving it.
        comparison = [parents[0], commit] if parents else ["--root", commit]
        paths = git(
            "diff-tree", "--no-commit-id", "--name-only", "--no-renames",
            "-r", "-z", *comparison, "--",
        ).split("\0")
        if any(path.startswith(EXTENSION) for path in paths):
            yield from ((commit, path) for path in paths if path.startswith(PROTECTED))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("commit_range", help="Git range to check, e.g. origin/main..HEAD")
    args = parser.parse_args()
    if args.commit_range.startswith("-") or ".." not in args.commit_range:
        parser.error("supply a Git revision range such as origin/main..HEAD")
    try:
        findings = list(violations(args.commit_range))
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"Cannot check gate extension commits: {error}", file=sys.stderr)
        return 1
    for commit, path in findings:
        print(f"{commit}: G1 extension commit also changes {path}", file=sys.stderr)
    return int(bool(findings))


if __name__ == "__main__":
    sys.exit(main())
