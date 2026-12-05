#!/usr/bin/env python3
"""Print one held-out STEP path per part for a review round."""

import argparse
from collections import Counter
import json
from pathlib import Path
import random
import shutil
import sys
import tempfile

from make_variants import PARTS, POOL_DIR, add_seed_arguments, cam_plan, roughing_status, seed


DEFAULT_POOL = Path(__file__).resolve().parents[3] / "heldout"


def pick(pool, round_number, commit):
    rng = random.Random(seed(round_number, commit))
    selected = []
    for part in PARTS:
        candidates = [
            path for path in sorted((pool / POOL_DIR / part).glob("*.step"))
            if path.with_suffix(".job.json").is_file()
            and path.with_suffix(".params.json").is_file()
        ]
        if not candidates:
            raise ValueError(f"No qualified variants for {part}")
        selected.append(rng.choice(candidates).resolve())
    return selected


def check_experimental(cam, steps):
    counts = Counter()
    with tempfile.TemporaryDirectory(prefix="chipwise-variant-review-") as temp:
        for step in steps:
            job = json.loads(step.with_suffix(".job.json").read_text())
            rough = next(
                op for op in job["operations"]
                if op["enabled"] and op["setup"] == "top" and op["kind"] == "roughing"
            )
            settings = rough["overrides"]
            settings["strategy"] = "adaptive_experimental"
            status = roughing_status(cam_plan(cam, step, job, Path(temp)), rough, settings["tool"])
            counts[status] += 1
    print(
        f"Experimental plans: {counts['accepted']}/{len(steps)}. "
        f"Refusals: {counts['refused']}.", file=sys.stderr,
    )
    return counts["accepted"] == len(steps)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    add_seed_arguments(parser)
    parser.add_argument("--pool", type=Path, default=DEFAULT_POOL)
    parser.add_argument(
        "--check-experimental-with", metavar="CHIPWISE_CAM",
        help="fail the round if any selected experimental roughing plan fails",
    )
    args = parser.parse_args()
    try:
        steps = pick(args.pool, args.round, args.commit)
    except ValueError as error:
        parser.error(str(error))
    if args.check_experimental_with:
        cam = shutil.which(args.check_experimental_with)
        if cam is None:
            parser.error("experimental chipwise-cam executable was not found")
        if not check_experimental(cam, steps):
            return 1
    for path in steps:
        print(path)
    return 0


if __name__ == "__main__":
    sys.exit(main())
