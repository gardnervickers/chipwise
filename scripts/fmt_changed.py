#!/usr/bin/env python3
"""Run cargo fmt --check on crates, failing only for the listed files.

Usage: fmt_changed.py -p CRATE [-p CRATE]... -- FILE...

Some crates on main predate consistent formatting. Workers should not have
to reformat files they did not touch, so diffs elsewhere are reported as
advisory and only diffs in the given files fail the check.
"""
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def main(argv):
    if "--" not in argv:
        raise SystemExit(__doc__)
    split = argv.index("--")
    crates, files = argv[:split], {(ROOT / path).resolve() for path in argv[split + 1:]}
    result = subprocess.run(("cargo", "fmt", "--check", *crates), cwd=ROOT,
                            capture_output=True, text=True)
    if result.returncode not in (0, 1):
        sys.stderr.write(result.stderr)
        return result.returncode
    diffs = sorted({Path(match).resolve() for match in
                    re.findall(r"^Diff in (.+?):\d+:", result.stdout, flags=re.MULTILINE)})
    failing = [path for path in diffs if path in files]
    untouched = [path for path in diffs if path not in files]
    if untouched:
        print(f"Formatting differs in {len(untouched)} unchanged files (advisory):")
        for path in untouched:
            print(f"  {path.relative_to(ROOT)}")
    if failing:
        print("Run cargo fmt on these changed files:")
        for path in failing:
            print(f"  {path.relative_to(ROOT)}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
