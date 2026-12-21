#!/usr/bin/env python3
"""Run Rust tests for the given Cargo package selection.

usage: scripts/rust_tests.py [--tier gate|slow|all] (--workspace | -p NAME ...)

With cargo-nextest (in the dev shell) every test runs in its own process and
tests from all binaries run side by side, so one slow binary no longer holds up
the rest. Doctests, which nextest does not run, follow with `cargo test --doc`.
Without nextest the gate tier falls back to `cargo test`.

The default gate excludes scripts/slow-tests.txt. The slow tier selects
those tests and the all tier includes both sets. Slow and all also exercise
the full cases in scripts/release-oracles.txt. See docs/integration.md.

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
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import suite_rules  # noqa: E402

PROFILE = ("--profile", "ci")
SLOW_TESTS = ROOT / "scripts" / "slow-tests.txt"
RELEASE_ORACLES = ROOT / "scripts" / "release-oracles.txt"
# No gate test may take longer than this (scripts/suite_rules.py).
GATE_TEST_LIMIT = suite_rules.TEST_LIMIT


def slow_tests(path=SLOW_TESTS):
    """Return (package, test function) pairs from the slow-tier list."""
    return suite_rules.parse_slow_list(path.read_text())


def release_oracles(path=RELEASE_ORACLES):
    """Return (package, test function) pairs of the #[ignore]d release oracles."""
    return suite_rules.parse_slow_list(path.read_text()) if path.exists() else []


# Keep literals intact when masking comments so "//" in an attribute value
# is not mistaken for a comment. Preserve offsets for preflight's body scan.
QUOTED = r'"(?:\\.|[^"\\])*"'
RUST_TEXT = re.compile(
    rf'(?s)r(?P<hashes>#*)".*?"(?P=hashes)|{QUOTED}|'
    r"'(?:\\.|[^'\\\n])'|(?P<comment>//[^\n]*|/\*.*?\*/)")
ATTRIBUTE = re.compile(rf'#\[(?:[^\]"]|{QUOTED})*\]')
DECLARATION = re.compile(
    rf"((?:{ATTRIBUTE.pattern}\s*)+)"
    r"(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(")
TEST_ATTR = re.compile(r"#\[\s*(?:tokio::)?test(?:\([^)]*\))?\s*\]")
IGNORE_ATTR = re.compile(rf"#\[\s*ignore(?:\s*=\s*({QUOTED}))?\s*\]")
RELEASE_ORACLE = "release oracle"


def test_declarations(source):
    """Yield the name, ignore reason and declaration span of explicit Rust tests.

    The reason is None for a test that runs and "" for a bare #[ignore].
    """
    source = RUST_TEXT.sub(
        lambda match: re.sub(r"[^\n]", " ", match[0]) if match["comment"] else match[0],
        source)
    for match in DECLARATION.finditer(source):
        attributes = ATTRIBUTE.findall(match[1])
        if not any(TEST_ATTR.fullmatch(attribute) for attribute in attributes):
            continue
        reason = None
        for attribute in attributes:
            ignore = IGNORE_ATTR.fullmatch(attribute)
            if ignore:
                reason = (ignore[1] or "")[1:-1]
                break
        yield match[2], reason, match.span()


def inventory_problems(root=ROOT, slow=None, oracles=None):
    """What is wrong with the slow list and the release oracles, as lines.

    Each entry must name exactly one test function in its package, since
    nextest selects tests by package and function name. A slow test must run
    (the slow tier does not run ignored tests); a release oracle must be
    #[ignore = "release oracle: ..."] and must not also be a slow test.
    """
    slow = slow_tests() if slow is None else slow
    oracles = release_oracles() if oracles is None else oracles
    found = {}
    for package in {package for package, _ in [*slow, *oracles]}:
        for path in sorted((root / "crates" / package).rglob("*.rs")):
            if "target" in path.relative_to(root / "crates" / package).parts:
                continue
            for name, reason, _ in test_declarations(path.read_text(errors="replace")):
                found.setdefault((package, name), []).append((path.relative_to(root).as_posix(), reason))
    problems = []
    for listing, entries in (("slow-tests.txt", slow), ("release-oracles.txt", oracles)):
        problems += [f"{listing}: {package} {name} is listed twice"
                     for package, name in sorted(set(entries)) if entries.count((package, name)) > 1]
        for package, name in entries:
            hits = found.get((package, name), [])
            if len(hits) != 1:
                where = ", ".join(path for path, _ in hits) or "no test function"
                problems.append(f"{listing}: {package} {name} names {where}, not one test")
                continue
            path, reason = hits[0]
            if listing == "slow-tests.txt" and reason is not None:
                problems.append(f"{listing}: {package} {name} is #[ignore]d in {path}, so no tier runs it")
            if listing == "release-oracles.txt" and not (reason or "").startswith(RELEASE_ORACLE):
                problems.append(f'{listing}: {package} {name} in {path} lacks #[ignore = "{RELEASE_ORACLE}: ..."]')
    problems += [f"release-oracles.txt: {package} {name} is also a slow test"
                 for package, name in sorted(set(slow) & set(oracles))]
    return problems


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


def commands(selection, tier, nextest, tests, oracles=(), *, build_metadata=None):
    if not nextest:
        if tier != "gate":
            raise SystemExit("the slow tier needs cargo-nextest; run inside `nix develop`")
        skips = [arg for _, name in tests for arg in ("--skip", name)]
        return [("cargo", "test", "--locked", *PROFILE, *selection, "--", *skips)]
    jobs = os.environ.get("CHIPWISE_TEST_JOBS") or (
        "4" if tier == "slow" else os.environ.get("RUST_TEST_THREADS") or "8")
    profile = "slow" if tier == "slow" else "ci"
    run = ["cargo", "nextest", "run", "--profile", profile, "--test-threads", jobs]
    if build_metadata is None:
        run += ["--locked", "--cargo-profile", "ci", *selection]
    else:
        run += ["--cargo-metadata", str(build_metadata / "cargo.json"),
                "--binaries-metadata", str(build_metadata / "binaries.json")]
    if os.environ.get("CHIPWISE_TEST_PARTITION"):
        # Split one tier across hosts, e.g. count:1/2 here and count:2/2 on another.
        run += ["--partition", os.environ["CHIPWISE_TEST_PARTITION"]]
    if tier == "gate":
        run += ["-E", f"not ({slow_filter(tests)})"]
    elif tier == "slow":
        # Selected packages without a slow test would make nextest report "no tests to run".
        run += ["-E", slow_filter(tests), "--no-tests=pass"]
    result = [tuple(run)]
    if tier != "gate" and oracles:
        # The release oracles are #[ignore]d, so they need a run of their own.
        oracle_run = ["cargo", "nextest", "run", "--locked", "--cargo-profile", "ci", "--profile", "slow",
                      "--test-threads", jobs, *selection]
        if os.environ.get("CHIPWISE_TEST_PARTITION"):
            oracle_run += ["--partition", os.environ["CHIPWISE_TEST_PARTITION"]]
        result.append((*oracle_run, "--run-ignored", "ignored-only", "-E", slow_filter(oracles),
                       "--no-tests=pass"))
    if tier != "slow":
        docs = doc_selection(selection)
        if docs:
            result.append(("cargo", "test", "--locked", *PROFILE, "--doc", *docs))
    return result


def slow_gate_tests(junit, limit=GATE_TEST_LIMIT):
    """(seconds, package, test) for gate tests over the limit in a nextest JUnit report."""
    return suite_rules.slower_than(junit, limit)


def report_gate_test_times(junit):
    """Name the gate tests over the per-test budget; False when one is over the hard limit."""
    lines, passed = suite_rules.per_test_verdict(suite_rules.slower_than(junit, suite_rules.TEST_BUDGET),
                                                *suite_rules.host_load(), suite_rules.limit_enforced())
    if lines:
        print("\n" + "\n".join(lines), flush=True)
    return passed


def main(argv):
    parser = argparse.ArgumentParser(usage=__doc__.splitlines()[2].removeprefix("usage: "))
    parser.add_argument("--tier", choices=("gate", "slow", "all"), default="gate")
    parser.add_argument("--build-metadata", type=Path, help=argparse.SUPPRESS)
    args, selection = parser.parse_known_args(argv)
    if not selection:
        print(__doc__, file=sys.stderr)
        return 2
    if args.build_metadata is not None and (args.tier != "gate" or selection != ["--workspace"]):
        parser.error("prebuilt test metadata requires the workspace gate")
    env = os.environ.copy()
    # The slow tier runs fewer, heavier tests, so each gets a bigger pool.
    env.setdefault("RAYON_NUM_THREADS", "4" if args.tier == "slow" else "2")
    nextest = args.build_metadata is not None or has_nextest()
    for command in commands(selection, args.tier, nextest, slow_tests(), release_oracles(),
                            build_metadata=args.build_metadata):
        print("+ " + " ".join(command), flush=True)
        result = subprocess.run(command, cwd=ROOT, env=env)
        within_limit = True
        if command[:3] == ("cargo", "nextest", "run") and args.tier == "gate":
            within_limit = report_gate_test_times(Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
                                                  / "nextest" / "ci" / "junit.xml")
        if result.returncode:
            return result.returncode
        if not within_limit:
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
