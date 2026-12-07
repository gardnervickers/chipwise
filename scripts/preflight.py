#!/usr/bin/env python3
"""Catch the cheap gate failures in about two minutes, before handing a branch off.

usage: scripts/preflight.sh [--bless] [--list]

The full gate (scripts/check.sh) takes 10+ minutes and most of its reds have
been stale goldens and ratchets that fail in seconds. Preflight runs exactly
those, against the whole workspace, so a change in one crate that moves a
golden owned by another (a new setting reaches operation-kinds.json, the
inspector golden, cutting_capture, ...) shows up here:

1. crate layering (scripts/check_crate_layers.py);
2. a build of every Rust test binary in the workspace, so compile errors in
   any crate's tests surface;
3. every contract test: Rust tests that pin a golden file (they honour
   UPDATE_GOLDEN=1), an allowlist ratchet (*.allow.json) or the list of
   toolpath kinds (they read the strategy specs, the registry's kinds or the
   workbench manifest's toolpathKinds, so a new kind moves them; one that
   also plans a job stays in the gate). They are found by scanning the
   sources, so a new one joins preflight without a list to keep. Tests listed
   in scripts/slow-tests.txt stay out;
4. every Node test (web-next, workbench, Fusion dashboards), about 3 s.

--bless regenerates every golden in one go: the Rust contract tests run with
UPDATE_GOLDEN=1, then the Node tests (the inspector golden reads the
operation-kinds fixture the Rust step just wrote), then a normal preflight
confirms the result and lists the changed files. Review that diff before
committing: a golden that moved for a reason you did not intend is a bug, not
a fixture to refresh. Ratchet allowlists are never rewritten.

--list prints the contract tests and exits.

Preflight does not replace the gate; the lane still runs scripts/check.sh.
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import check  # noqa: E402
import rust_tests  # noqa: E402

# A Rust source that mentions one of these holds contract tests.
MARKERS = ("UPDATE_GOLDEN", ".allow.json", "check_golden(")
# A test whose own body mentions one of these enumerates the toolpath kinds.
# Matched per test, because the same files hold tests that plan whole jobs;
# a kind-list test that goes on to wait for a job's plan is left to the gate.
KIND_MARKERS = re.compile(r"\bspecs\(\)|\.kinds\(\)|/api/next/kinds|toolpathKinds")
PLANS_A_JOB = re.compile(r"\.plan\(")
TEST_ATTR = re.compile(r"#\[(?:tokio::)?test(?:\([^)]*\))?\]")
TEST_FN = re.compile(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(")
BRACE = re.compile(r"[{}]")


def test_names(source):
    """Names of the test functions in one Rust source."""
    names = []
    for match in TEST_ATTR.finditer(source):
        rest = source[match.end():]
        # Skip further attributes (#[ignore], #[cfg(...)]) up to the fn.
        function = TEST_FN.search(rest)
        if function and "#[ignore" not in rest[:function.start()]:
            names.append(function.group(1))
    return names


def test_bodies(source):
    """(name, body) of the test functions in one Rust source."""
    tests = []
    attributes = list(TEST_ATTR.finditer(source))
    for match, following in zip(attributes, [*attributes[1:], None]):
        # A body never runs past the next test, whatever its braces do.
        rest = source[match.end():following.start() if following else len(source)]
        function = TEST_FN.search(rest)
        if not function or "#[ignore" in rest[:function.start()]:
            continue
        body = rest[function.end():]
        depth = 0
        for brace in BRACE.finditer(body):
            depth += 1 if brace.group() == "{" else -1
            if depth == 0:
                body = body[:brace.end()]
                break
        tests.append((function.group(1), body))
    return tests


def contract_tests(root=ROOT):
    """(package, test function) pairs for every golden, ratchet or kind-list test."""
    slow = set(rust_tests.slow_tests())
    found = set()
    for path in sorted((root / "crates").glob("*/**/*.rs")):
        if "target" in path.parts:
            continue
        source = path.read_text(errors="replace")
        package = path.relative_to(root / "crates").parts[0]
        if any(marker in source for marker in MARKERS):
            found.update((package, name) for name in test_names(source))
        if KIND_MARKERS.search(source):
            found.update((package, name) for name, body in test_bodies(source)
                         if KIND_MARKERS.search(body) and not PLANS_A_JOB.search(body))
    return sorted(found - slow)


def node_tests():
    tests = []
    for pattern in (*check.WORKBENCH_TESTS, "tests/dashboard_*.test.cjs"):
        tests.extend(sorted(str(path.relative_to(ROOT)) for path in ROOT.glob(pattern)))
    return tests


def rust_command(tests, nextest):
    if nextest:
        jobs = os.environ.get("CHIPWISE_TEST_JOBS") or os.environ.get("RUST_TEST_THREADS") or "8"
        return ["cargo", "nextest", "run", "--locked", "--cargo-profile", "ci", "--profile", "ci",
                "--test-threads", jobs, "--workspace", "--no-tests=fail",
                "-E", rust_tests.slow_filter(tests)]
    # Without nextest: libtest takes several substring filters at once. They
    # may also pick up a few same-named tests elsewhere, which only adds time.
    names = sorted({name for _, name in tests})
    return ["cargo", "test", "--locked", "--profile", "ci", "--workspace", "--tests", "--no-fail-fast",
            "--", *names]


class Run:
    def __init__(self):
        self.timings = []
        self.failed = []

    def step(self, name, command, env=None):
        print(f"== {name}", flush=True)
        started = time.monotonic()
        result = subprocess.run(command, cwd=ROOT, env={**os.environ, **(env or {})})
        seconds = time.monotonic() - started
        self.timings.append((name, seconds))
        if result.returncode:
            self.failed.append(name)
            print(f"!! {name} failed after {seconds:.0f} s", flush=True)
        return result.returncode == 0

    def report(self):
        print("\nPreflight timings (seconds)")
        for name, seconds in self.timings:
            print(f"  {name:<44} {seconds:7.1f}")
        print(f"  {'Total':<44} {sum(s for _, s in self.timings):7.1f}", flush=True)


def preflight(tests, nextest, bless=False):
    run = Run()
    env = {"UPDATE_GOLDEN": "1"} if bless else {}
    label = " (UPDATE_GOLDEN=1)" if bless else ""
    run.step("Check crate layers", ["python3", "scripts/check_crate_layers.py"])
    run.step(f"Rust contract tests{label}", rust_command(tests, nextest),
             {"RAYON_NUM_THREADS": os.environ.get("RAYON_NUM_THREADS", "2"), **env})
    run.step(f"Node tests{label}", ["node", "--test", *node_tests()], env)
    run.report()
    return run.failed


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bless", action="store_true", help="regenerate every golden, then confirm")
    parser.add_argument("--list", action="store_true", help="print the contract tests and exit")
    args = parser.parse_args(argv)
    tests = contract_tests()
    if args.list:
        for package, name in tests:
            print(f"{package} {name}")
        return 0
    for name in ("CARGO_BUILD_JOBS", "RUST_TEST_THREADS"):
        os.environ.setdefault(name, "4")
    nextest = rust_tests.has_nextest()
    print(f"{len(tests)} contract tests; runner: {'cargo-nextest' if nextest else 'cargo test'}", flush=True)
    if args.bless:
        preflight(tests, nextest, bless=True)
        print("\nGoldens written; confirming with a normal preflight.\n", flush=True)
    failed = preflight(tests, nextest)
    if args.bless:
        changed = subprocess.run(["git", "status", "--short", "--", "crates", "cam"], cwd=ROOT,
                                 capture_output=True, text=True).stdout
        print("\nChanged after bless (review before committing):\n" + (changed or "  nothing\n"))
    if failed:
        print("Preflight failed: " + ", ".join(failed), file=sys.stderr)
        if not args.bless:
            print("If only goldens differ and the change is intended: scripts/preflight.sh --bless",
                  file=sys.stderr)
        return 1
    print("Preflight passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
