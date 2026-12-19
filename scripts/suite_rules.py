#!/usr/bin/env python3
"""Time the suite and check additions to the slow tier. See docs/integration.md.

usage: scripts/suite_rules.py slow-list [--base REF]

Preflight compares the slow list with the merge base. New entries require
a matching allowance in scripts/slow-tests.allow.json. Unused allowances fail.

Rust test durations come from nextest. The full check reports the Rust build
separately. CHIPWISE_ENFORCE_TEST_LIMIT=1 and CHIPWISE_ENFORCE_SUITE_CAP=1
enable the respective limits when host load allows timing comparisons.
"""
import argparse
import json
import os
import subprocess
import sys
import xml.etree.ElementTree as ElementTree
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SLOW_LIST = ROOT / "scripts" / "slow-tests.txt"
SLOW_ALLOWANCES = ROOT / "scripts" / "slow-tests.allow.json"

SUITE_CAP = 300.0
SUITE_CAP_ENFORCED = False
TEST_BUDGET = float(os.environ.get("CHIPWISE_TEST_BUDGET", "5"))
TEST_LIMIT = float(os.environ.get("CHIPWISE_GATE_TEST_LIMIT", "60"))
TEST_LIMIT_ENFORCED = False


def parse_slow_list(text):
    """(package, test function) pairs from the text of the slow list."""
    tests = []
    for line in text.splitlines():
        line = line.split("#", 1)[0].strip()
        if line:
            package, name = line.split()
            tests.append((package, name))
    return tests


def slow_allowances(path=SLOW_ALLOWANCES):
    """(package, test function) pairs someone approved adding to the slow list."""
    entries = json.loads(path.read_text()) if path.exists() else []
    for entry in entries:
        missing = [key for key in ("package", "test", "reason", "approved_by") if not str(entry.get(key, "")).strip()]
        if missing:
            raise ValueError(f"{path.name}: {entry} lacks {', '.join(missing)}")
    return [(entry["package"], entry["test"]) for entry in entries]


def slow_list_problems(now, before, allowed):
    """Why this slow list may not land: lines it gained, and allowances for nothing."""
    problems = [
        f"{package} {name} was added to scripts/slow-tests.txt. Reproduce the"
        " behaviour on a coupon or at a lower level (docs/integration.md)."
        for package, name in sorted(set(now) - set(before) - set(allowed))]
    problems += [
        f"scripts/slow-tests.allow.json allows {package} {name}, which is not on the slow list. Remove the entry."
        for package, name in sorted(set(allowed) - set(now))]
    return problems


def slow_list_at(base):
    """The slow list at the merge base with `base`; None when git cannot say."""
    try:
        fork = subprocess.run(["git", "merge-base", "HEAD", base], cwd=ROOT, capture_output=True, text=True,
                              check=True).stdout.strip()
        shown = subprocess.run(["git", "show", f"{fork}:scripts/slow-tests.txt"], cwd=ROOT, capture_output=True,
                               text=True)
    except (OSError, subprocess.CalledProcessError):
        return None
    # A base from before the slow list existed had no slow tests.
    return parse_slow_list(shown.stdout) if shown.returncode == 0 else []


def slower_than(junit, seconds):
    """(seconds, package, test) for the tests over `seconds` in a nextest JUnit report, slowest first."""
    if not junit.exists():
        return []
    found = []
    for case in ElementTree.parse(junit).iter("testcase"):
        taken = float(case.get("time") or 0)
        if taken > seconds:
            package = (case.get("classname") or "").split("::")[0]
            found.append((taken, package, case.get("name", "").rsplit("::", 1)[-1]))
    return sorted(found, reverse=True)


def host_load():
    """(one-minute load, the load above which wall times are not enforced)."""
    limit = float(os.environ.get("CHIPWISE_TIME_MAX_LOAD") or os.cpu_count() or 1)
    try:
        return os.getloadavg()[0], limit
    except OSError:
        return 0.0, limit


def per_test_verdict(over_budget, load, max_load, enforced, budget=TEST_BUDGET, limit=TEST_LIMIT, shown=20):
    """(report lines, passed) for the gate tests over the per-test budget."""
    if not over_budget:
        return [], True
    total = sum(seconds for seconds, _, _ in over_budget)
    lines = [f"{len(over_budget)} gate test(s) took over the {budget:.0f} s budget, {total:.0f} s in all"
             " (docs/integration.md). Slowest:"]
    lines += [f"  {seconds:7.1f} s  {package} {name}" for seconds, package, name in over_budget[:shown]]
    if len(over_budget) > shown:
        lines.append(f"  and {len(over_budget) - shown} more")
    over_limit = [test for test in over_budget if test[0] > limit]
    if not over_limit:
        return lines, True
    lines.append(f"{len(over_limit)} of them took over the {limit:.0f} s limit:")
    lines += [f"  {seconds:7.1f} s  {package} {name}" for seconds, package, name in over_limit]
    if not enforced:
        lines.append("Reported only: the limit is not enforced yet (scripts/suite_rules.py).")
        return lines, True
    if load > max_load:
        lines.append(f"Not enforced: the host's load is {load:.1f}, above {max_load:.0f}. Run again on a quieter host.")
        return lines, True
    lines.append("The gate fails on these. Look for a smaller equivalent check on a coupon or at a"
                 " lower level.")
    return lines, False


def suite_time_verdict(seconds, slow_count, load, max_load, enforced, cap=SUITE_CAP, build=None):
    """(report line, passed) for one full check's test time, its Rust build left out, against the cap."""
    margin = cap - seconds
    built = "" if build is None else f" Rust build {build:.0f} s, outside the cap."
    line = (f"SUITE TIME {seconds:.0f} s of the {cap:.0f} s cap: "
            + (f"under by {margin:.0f} s" if margin >= 0 else f"OVER by {-margin:.0f} s")
            + f".{built} Slow tier still outside the suite: {slow_count} test(s). Host load {load:.1f}.")
    if margin >= 0:
        return line, True
    if not enforced:
        return line + " Reported only: the cap is not enforced yet (scripts/suite_rules.py).", True
    if load > max_load:
        return line + f" Not enforced: the load is above {max_load:.0f}. Run again on a quieter host.", True
    return line + " The check fails. Check the slowest tests (docs/integration.md).", False


def suite_cap_enforced():
    return SUITE_CAP_ENFORCED or os.environ.get("CHIPWISE_ENFORCE_SUITE_CAP") == "1"


def limit_enforced():
    return TEST_LIMIT_ENFORCED or os.environ.get("CHIPWISE_ENFORCE_TEST_LIMIT") == "1"


def check_slow_list(base):
    before = slow_list_at(base)
    if before is None:
        print(f"Cannot read the slow list at the merge base with {base}, so cannot show it did not grow."
              " Fetch it or pass --base.", file=sys.stderr)
        return 1
    now = parse_slow_list(SLOW_LIST.read_text())
    problems = slow_list_problems(now, before, slow_allowances())
    for problem in problems:
        print(problem, file=sys.stderr)
    if not problems:
        print(f"Slow list: {len(now)} test(s), {len(before)} at the merge base with {base}; none added without an allowance.")
    return 1 if problems else 0


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("check", choices=("slow-list",))
    parser.add_argument("--base", default="origin/main", help="what the change is measured against")
    args = parser.parse_args(argv)
    return check_slow_list(args.base)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
