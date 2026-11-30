#!/usr/bin/env python3
"""Compare the exact JSON bytes with the optional top-level timing member removed."""

import argparse
import json
from pathlib import Path
import re

TIMING = re.compile(r'^  "timing": ', re.MULTILINE)


def stable_bytes(path: Path) -> str:
    document = path.read_text(encoding="utf-8")
    match = TIMING.search(document)
    if not match:
        return document
    _, end = json.JSONDecoder().raw_decode(document, match.end())
    if document[end] == ",":
        return document[: match.start()] + document[end + 2 :]
    previous_comma = document.rfind(",", 0, match.start())
    if previous_comma < 0:
        return document[: match.start()] + document[end + 1 :]
    return document[:previous_comma] + document[end:]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("first", type=Path)
    parser.add_argument("second", type=Path)
    args = parser.parse_args()
    left = {path.relative_to(args.first) for path in args.first.rglob("*.json")}
    right = {path.relative_to(args.second) for path in args.second.rglob("*.json")}
    if not left or left != right:
        parser.exit(1, f"Different JSON inventories: {sorted(left ^ right)}\n")
    mismatches = [
        name
        for name in sorted(left)
        if stable_bytes(args.first / name) != stable_bytes(args.second / name)
    ]
    if mismatches:
        parser.exit(1, "Different deterministic bytes in " + ", ".join(map(str, mismatches)) + "\n")
    print(f"{len(left)} JSON files byte-identical apart from timing")


if __name__ == "__main__":
    main()
