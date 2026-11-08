#!/usr/bin/env python3
"""Run the Rust/browser suite, optionally including the frozen legacy baseline."""
import argparse
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--legacy", action="store_true", help="also run existing Python/Fusion and dashboard tests")
    parser.add_argument("--streaming", action="store_true", help="test the active provisional-streaming simulation feature")
    args = parser.parse_args()
    subprocess.run([str(ROOT / "rust/fetch-camlib.sh")], cwd=ROOT, check=True)
    cargo_command = ["cargo", "test", "--workspace", "--release", "--locked"]
    if args.streaming:
        cargo_command.extend(["--features", "step2cam/provisional-streaming"])
    subprocess.run(cargo_command, cwd=ROOT, check=True)
    browser_tests = sorted(str(path) for base in [ROOT / "packages", ROOT / "apps"]
                           if base.is_dir() for path in base.glob("**/*.test.*"))
    browser_tests.extend(str(path) for path in sorted((ROOT / "tests").glob("*.test.mjs")))
    if not browser_tests:
        raise SystemExit("No browser module tests were found")
    # Each file can retain real WASM archives; bound independent file heaps
    # while preserving the tests' own worker/race concurrency.
    subprocess.run(["node", "--test", "--test-concurrency=1", *browser_tests], cwd=ROOT, check=True)
    subprocess.run(["node", "scripts/check-project-contract.mjs"], cwd=ROOT, check=True)
    if args.legacy:
        subprocess.run(["python", "-m", "pytest", "-q"], cwd=ROOT, check=True)
        dashboards = sorted(str(path) for path in (ROOT / "tests").glob("dashboard_*.test.cjs"))
        subprocess.run(["node", "--test", *dashboards], cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
