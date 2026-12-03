#!/usr/bin/env python3
"""Judge plan budgets on a busy host by pairing candidate runs with main's.

usage:
  scripts/paired_timing.py failures JUNIT OUT    append the failed tests in a nextest JUnit file to OUT
  scripts/paired_timing.py save-base EXPR        keep main's test binaries that hold budget tests
  scripts/paired_timing.py compare FAILED        rerun failed budget tests against the saved base

A wall-clock budget fails on a shared host when other work slows the plan.
Waiting for a quiet host can take forever, so scripts/timing.sh instead runs
each failed budget test alternately from main's saved binary (the base) and
from the candidate under the same load, up to TIMING_PAIRED_ROUNDS times each
(default 3). It stops after a round once the ratio of medians is within half
the tolerance or beyond twice it, so only close calls take every round. The candidate passes when its median wall time is within
TIMING_TOLERANCE (default 0.15) of the base's: it did not make planning
slower, the host did. Both runs must succeed with budgets off, so a real test
failure still fails.

`save-base` runs after a batch lands green on main. It copies the test
binaries that EXPR (a nextest filterset) selects into TIMING_BASE_DIR
(default <target>/timing-base/<commit>), keeping the newest two commits.
"""
import json
import os
import shutil
import statistics
import subprocess
import sys
import time
import xml.etree.ElementTree as ElementTree
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
KEEP = 2


def git(*args):
    return subprocess.check_output(("git", *args), cwd=ROOT, text=True).strip()


def base_root():
    if os.environ.get("TIMING_BASE_DIR"):
        return Path(os.environ["TIMING_BASE_DIR"])
    metadata = json.loads(subprocess.check_output(
        ("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"), cwd=ROOT))
    return Path(metadata["target_directory"]) / "timing-base"


def failures(junit, out):
    """Append `binary_id<TAB>test` for every failed test case."""
    tree = ElementTree.parse(junit)
    with open(out, "a") as handle:
        for case in tree.iter("testcase"):
            if case.find("failure") is not None or case.find("error") is not None:
                handle.write(f"{case.get('classname')}\t{case.get('name')}\n")


def suites(expression):
    """Binaries, working directories and matched tests for a filterset."""
    listing = subprocess.check_output(
        ("cargo", "nextest", "list", "--locked", "--cargo-profile", "ci", "--workspace",
         "--run-ignored", "all", "--message-format", "json", "-E", expression), cwd=ROOT)
    result = {}
    for binary_id, suite in json.loads(listing)["rust-suites"].items():
        tests = [name for name, case in suite.get("testcases", {}).items()
                 if case.get("filter-match", {}).get("status") == "matches"]
        if tests:
            result[binary_id] = {"path": suite["binary-path"], "cwd": suite["cwd"], "tests": tests}
    return result


def save_base(expression):
    commit = git("rev-parse", "HEAD")
    root = base_root()
    target = root / commit
    staging = root / f".{commit}.tmp"
    shutil.rmtree(staging, ignore_errors=True)
    staging.mkdir(parents=True)
    manifest = {}
    for binary_id, suite in suites(expression).items():
        name = binary_id.replace("::", "__").replace("/", "_")
        shutil.copy2(suite["path"], staging / name)
        manifest[binary_id] = {"binary": name, "cwd": suite["cwd"], "tests": suite["tests"]}
    (staging / "manifest.json").write_text(json.dumps(manifest, indent=1, sort_keys=True))
    shutil.rmtree(target, ignore_errors=True)
    staging.rename(target)
    saved = sorted((path for path in root.iterdir() if path.is_dir() and not path.name.startswith(".")),
                   key=lambda path: path.stat().st_mtime, reverse=True)
    for old in saved[KEEP:]:
        shutil.rmtree(old, ignore_errors=True)
    print(f"timing: saved {len(manifest)} base binaries for {commit[:10]} in {target}")


def find_base():
    root = base_root()
    if not root.is_dir():
        return None
    candidates = sorted((path for path in root.iterdir() if (path / "manifest.json").is_file()),
                        key=lambda path: path.stat().st_mtime, reverse=True)
    for path in candidates:
        ancestor = subprocess.run(("git", "merge-base", "--is-ancestor", path.name, "HEAD"),
                                  cwd=ROOT, stderr=subprocess.DEVNULL)
        if ancestor.returncode == 0:
            return path
    return None


def run_once(binary, cwd, test):
    """Wall seconds for one test with budgets off, or None when it fails."""
    env = os.environ.copy()
    for name in ("CHIPWISE_ENFORCE_PLAN_BUDGET", "RAYON_NUM_THREADS"):
        env.pop(name, None)
    started = time.monotonic()
    result = subprocess.run((str(binary), "--exact", test, "--include-ignored", "--test-threads", "1"),
                            cwd=cwd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    elapsed = time.monotonic() - started
    if result.returncode:
        sys.stderr.write(result.stderr[-4000:])
        return None
    return elapsed


def compare(failed_file):
    failed = sorted({tuple(line.split("\t", 1)) for line in Path(failed_file).read_text().splitlines() if line})
    if not failed:
        return 0
    base = find_base()
    if base is None:
        print("timing: no saved base binaries from an ancestor of HEAD")
        return 2
    manifest = json.loads((base / "manifest.json").read_text())
    current = suites(" | ".join(f"(binary_id({binary_id}) & test(={test}))" for binary_id, test in failed))
    rounds = int(os.environ.get("TIMING_PAIRED_ROUNDS", "3"))
    tolerance = float(os.environ.get("TIMING_TOLERANCE", "0.15"))
    print(f"timing: pairing {len(failed)} failed budget tests against main {base.name[:10]}, "
          f"{rounds} rounds, tolerance {tolerance:.0%}")
    status = 0
    for binary_id, test in failed:
        if binary_id not in manifest or test not in manifest[binary_id]["tests"]:
            print(f"timing: {binary_id} {test}: not in the base, so it cannot be paired")
            status = 1
            continue
        if binary_id not in current:
            print(f"timing: {binary_id} {test}: not found in the candidate build")
            status = 1
            continue
        base_binary = base / manifest[binary_id]["binary"]
        candidate = current[binary_id]
        base_times, candidate_times = [], []
        for _ in range(rounds):
            base_times.append(run_once(base_binary, manifest[binary_id]["cwd"], test))
            candidate_times.append(run_once(candidate["path"], candidate["cwd"], test))
            if None in base_times or None in candidate_times:
                break
            # Stop early once the pairs so far are clearly inside or clearly
            # outside the tolerance; only close calls take every round.
            ratio = statistics.median(candidate_times) / statistics.median(base_times)
            if ratio <= 1 + tolerance / 2 or ratio > 1 + 2 * tolerance:
                break
        if None in candidate_times:
            print(f"timing: {binary_id} {test}: FAILED with budgets off")
            status = 1
            continue
        if None in base_times:
            print(f"timing: {binary_id} {test}: base run failed, so it cannot be paired")
            status = 1
            continue
        base_median = statistics.median(base_times)
        candidate_median = statistics.median(candidate_times)
        ratio = candidate_median / base_median
        verdict = "ok" if ratio <= 1 + tolerance else "SLOWER"
        print(f"timing: {binary_id} {test}: candidate {candidate_median:.1f} s, "
              f"main {base_median:.1f} s, ratio {ratio:.2f} {verdict} "
              f"after {len(candidate_times)} rounds")
        if verdict != "ok":
            status = 1
    return status


def main(argv):
    if len(argv) == 3 and argv[0] == "failures":
        failures(argv[1], argv[2])
        return 0
    if len(argv) == 2 and argv[0] == "save-base":
        save_base(argv[1])
        return 0
    if len(argv) == 2 and argv[0] == "compare":
        return compare(argv[1])
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
