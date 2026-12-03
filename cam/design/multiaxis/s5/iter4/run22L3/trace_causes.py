#!/usr/bin/env python3
"""Replay the four cause probes and summarize the tracker diagnostics."""

import argparse
from collections import Counter
import csv
import json
import os
from pathlib import Path
import subprocess


CASES = {
    "l": ("l-asymmetric-skin/base", 0, None),
    "n": ("n-short-side-band/base", 0, None),
    "Bracket L0": ("bracket-l0", 0, "bracket"),
    "Mold L11": ("mold-l11", 11, "mold"),
}
CAUSES = ("level_too_deep", "level_too_shallow", "pass_end", "start", "converging_gap")


def read(path):
    return json.loads(path.read_text())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--inputs", type=Path, default=Path("/tmp/s5-run22s2/final/inputs"))
    parser.add_argument("--prior", type=Path, default=Path("/tmp/s5-run22L2"))
    args = parser.parse_args()

    original = args.scratch / "inputs" / "bracket-l0"
    original.mkdir(exist_ok=True, parents=True)
    bracket = Path("target/s5/bracket").resolve()
    for filename in ("level-0.json", "summary.json"):
        dest = original / filename
        if not dest.exists():
            dest.symlink_to(bracket / filename)

    env = {k: v for k, v in os.environ.items() if not k.startswith("S5_")}
    env.update(S5_LEVEL_TRACK="1", S5_TRACE_LEVEL_CAUSES="1", RAYON_NUM_THREADS="4",
               RUST_TEST_THREADS="8", CARGO_BUILD_JOBS="8")
    rows = []
    for label, (key, level, sample) in CASES.items():
        source = original if label == "Bracket L0" else args.inputs / key
        out = args.scratch / key
        out.mkdir(exist_ok=True, parents=True)
        case_env = env.copy()
        if sample:
            case_env["S5_POST_MODEL"] = str(Path("target/s5") / sample / "posted-model.json")
        with (out / "plan.log").open("wb") as log:
            subprocess.run([args.binary.resolve(), "plan", source, out, "--fronts", "wavefront"],
                           env=case_env, stdout=log, stderr=subprocess.STDOUT, check=True, timeout=300)
        name = f"level-{level}-after.json"
        plan = read(out / name)
        prior = (args.prior / "full-bracket/1" if label == "Bracket L0" else
                 args.prior / "step4/level-track" / key / "1")
        baseline = read(prior / name)
        for field in ("after_path", "pass_tags", "lead_tags", "gaps", "path_exceptions", "fallbacks"):
            if plan[field] != baseline[field]:
                raise ValueError(f"{label}: trace changed archived {field}")
        radius = read(source / f"level-{level}.json")["tool_radius"]
        trace = plan["wavefront"]["level_track"]
        for event in ("leftovers", "local_drops"):
            counts = Counter()
            areas = Counter()
            for attempt in trace["pass_log"]:
                for record in attempt[event]:
                    cause = record["trace"]["cause"]
                    counts[cause] += 1
                    areas[cause] += record["trace"]["area_radius2"] * radius ** 2
            if event == "leftovers" and counts.total() != trace["leftover_stretches"]:
                raise ValueError(f"{label}: leftover count mismatch")
            for cause in CAUSES:
                rows.append((label, event, cause, counts[cause], f"{areas[cause]:.6f}"))
        print(f"{label}: trace preserved archived motion, tags and gaps", flush=True)

    with args.output.open("w", newline="") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(("case", "event", "cause", "count", "estimated_area_mm2"))
        writer.writerows(rows)


if __name__ == "__main__":
    main()
