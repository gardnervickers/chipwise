#!/usr/bin/env python3
"""Run Rust tests for the given Cargo package selection.

usage: scripts/rust_tests.py [--tier gate|slow|all] (--workspace | -p NAME ...)

With cargo-nextest (in the dev shell) every test runs in its own process and
tests from all binaries run side by side, so one slow binary no longer holds up
the rest. Doctests, which nextest does not run, follow with `cargo test --doc`.
Without nextest the gate tier falls back to `cargo test`.

Tiers: the tests listed in scripts/slow-tests.txt form the slow tier, which
runs after a batch lands on main (docs/integration.md). `gate` (the default)
runs everything else, `slow` runs only the slow tier and `all` runs both.

Parallelism: CHIPWISE_TEST_JOBS tests at once (default RUST_TEST_THREADS, else
8; 4 for the slow tier), each with a rayon pool of RAYON_NUM_THREADS threads
(default 2; 4 for the slow tier). CHIPWISE_TEST_PARTITION (a nextest
--partition value such as count:1/2) runs one share of the selected tests, so
a tier can be split across hosts. Tests that
build their own pools, and the wall-clock budget gates in scripts/timing.sh,
are unaffected.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ElementTree
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROFILE = ("--profile", "ci")
SLOW_TESTS = ROOT / "scripts" / "slow-tests.txt"
# Gate tests slower than this belong in the slow tier (docs/integration.md).
GATE_TEST_LIMIT = float(os.environ.get("CHIPWISE_GATE_TEST_LIMIT", "60"))


def slow_tests(path=SLOW_TESTS):
    """Return (package, test function) pairs from the slow-tier list."""
    tests = []
    for line in path.read_text().splitlines():
        line = line.split("#", 1)[0].strip()
        if line:
            package, name = line.split()
            tests.append((package, name))
    return tests


def slow_filter(tests):
    """A nextest filterset matching exactly the listed test functions."""
    return " | ".join(f"(package({package}) & test(/(^|::){name}$/))" for package, name in tests)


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


def commands(selection, tier, nextest, tests):
    if not nextest:
        if tier != "gate":
            raise SystemExit("the slow tier needs cargo-nextest; run inside `nix develop`")
        skips = [arg for _, name in tests for arg in ("--skip", name)]
        return [("cargo", "test", "--locked", *PROFILE, *selection, "--", *skips)]
    jobs = os.environ.get("CHIPWISE_TEST_JOBS") or (
        "4" if tier == "slow" else os.environ.get("RUST_TEST_THREADS") or "8")
    profile = "slow" if tier == "slow" else "ci"
    run = ["cargo", "nextest", "run", "--locked", "--cargo-profile", "ci", "--profile", profile,
           "--test-threads", jobs, *selection]
    if os.environ.get("CHIPWISE_TEST_PARTITION"):
        # Split one tier across hosts, e.g. count:1/2 here and count:2/2 on another.
        run += ["--partition", os.environ["CHIPWISE_TEST_PARTITION"]]
    if tier == "gate":
        run += ["-E", f"not ({slow_filter(tests)})"]
    elif tier == "slow":
        # Selected packages without a slow test would make nextest report "no tests to run".
        run += ["-E", slow_filter(tests), "--no-tests=pass"]
    result = [tuple(run)]
    if tier != "slow":
        docs = doc_selection(selection)
        if docs:
            result.append(("cargo", "test", "--locked", *PROFILE, "--doc", *docs))
    return result


def slow_gate_tests(junit, limit=GATE_TEST_LIMIT):
    """(seconds, package, test) for gate tests over the limit in a nextest JUnit report."""
    if not junit.exists():
        return []
    found = []
    for case in ElementTree.parse(junit).iter("testcase"):
        seconds = float(case.get("time") or 0)
        if seconds > limit:
            package = (case.get("classname") or "").split("::")[0]
            found.append((seconds, package, case.get("name", "").rsplit("::", 1)[-1]))
    return sorted(found, reverse=True)


def report_slow_gate_tests(junit):
    """Name gate tests that break the slow-tier rule, so the gate does not creep."""
    slow = slow_gate_tests(junit)
    if not slow:
        return
    print(f"\n{len(slow)} gate test(s) took over {GATE_TEST_LIMIT:.0f} s. Speed them up or move them to"
          " scripts/slow-tests.txt (paste these lines):", flush=True)
    for seconds, package, name in slow:
        print(f"{package} {name}  # {seconds:.0f}", flush=True)


def main(argv):
    parser = argparse.ArgumentParser(usage=__doc__.splitlines()[2].removeprefix("usage: "))
    parser.add_argument("--tier", choices=("gate", "slow", "all"), default="gate")
    args, selection = parser.parse_known_args(argv)
    if not selection:
        print(__doc__, file=sys.stderr)
        return 2
    env = os.environ.copy()
    # The slow tier runs fewer, heavier tests, so each gets a bigger pool.
    env.setdefault("RAYON_NUM_THREADS", "4" if args.tier == "slow" else "2")
    for command in commands(selection, args.tier, has_nextest(), slow_tests()):
        print("+ " + " ".join(command), flush=True)
        result = subprocess.run(command, cwd=ROOT, env=env)
        if command[:3] == ("cargo", "nextest", "run") and args.tier == "gate":
            report_slow_gate_tests(Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
                                   / "nextest" / "ci" / "junit.xml")
        if result.returncode:
            return result.returncode
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
