#!/usr/bin/env python3
"""Replay a sample prefix for the family-selector stop gate."""

import argparse
import csv
import json
import os
from pathlib import Path
import subprocess


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[5]
FAMILIES = ("poisson", "wall", "auto")


def read(path):
    return json.loads(path.read_text())


def table(path, rows):
    with path.open("w") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(rows[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def run(binary, args, log, **overrides):
    env = {k: v for k, v in os.environ.items() if not k.startswith("S5_")}
    env.update(RAYON_NUM_THREADS="4", CARGO_BUILD_JOBS="8", RUST_TEST_THREADS="8", **overrides)
    with log.open("w") as stream:
        subprocess.run([binary, *args], env=env, check=True, timeout=300,
                       stdout=stream, stderr=subprocess.STDOUT)


def report_decisions(sample, level, plan):
    tracker = (plan.get("wavefront") or {}).get("level_track") or {}
    log = tracker.get("pass_log", [])
    for attempt, decision in enumerate(tracker.get("family_decisions", []), 1):
        index = decision["pass_log_index"]
        trial = log[index] if index is not None else {}
        low, high = decision["min_width_r"], decision["max_width_r"]
        advance = decision["advance_r"]
        expected = "wall" if low is not None and low < advance < high else "poisson"
        assert expected == decision["family"]
        assert not trial or trial["scalar_family"] == decision["family"]
        yield {
            "sample": sample, "level": level, "attempt": attempt,
            "seed_x_mm": decision["seed"][0], "seed_y_mm": decision["seed"][1],
            **{key: value for key, value in decision.items() if key != "seed"},
            "tracker_end": trial.get("end"), "tracker_removed": trial.get("removed"),
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--scratch", required=True, type=Path)
    parser.add_argument("--output", type=Path, default=HERE)
    parser.add_argument("--sample", choices=("bracket", "mold"), required=True)
    parser.add_argument("--level", type=int, action="append", required=True)
    args = parser.parse_args()
    source = ROOT / "target/s5" / args.sample
    prefix = args.scratch.resolve() / "prefix"
    prefix.mkdir(parents=True, exist_ok=True)
    for level in range(max(args.level) + 1):
        name = f"level-{level}.json"
        (prefix / name).symlink_to(source / name)
    rows, decisions = [], []
    for family in FAMILIES:
        repeats = []
        for repeat in range(1, 4):
            plan_dir = args.scratch / family / str(repeat)
            plan_dir.mkdir(parents=True, exist_ok=True)
            run(args.binary.resolve(), ["plan", prefix, plan_dir, "--fronts", "wavefront"],
                plan_dir / "plan.log", S5_LEVEL_TRACK="1", S5_LEVEL_FAMILY=family,
                S5_LEVEL_BRIDGES="1", S5_POST_MODEL=str(source / "posted-model.json"))
            repeats.append(plan_dir)
        for level in args.level:
            scope = args.scratch.resolve() / f"replay-input-{level}"
            scope.mkdir(exist_ok=True)
            dump = f"level-{level}.json"
            if not (scope / dump).exists():
                (scope / dump).symlink_to(source / dump)
                (scope / "summary.json").write_text(json.dumps(
                    {"sample": args.sample, "radial_allowance_mm": 0.30}))
            name = f"level-{level}-after.json"
            plan = read(repeats[0] / name)
            other = [read(directory / name) for directory in repeats[1:]]
            for replay in other:
                for key in ("after_path", "gaps", "pass_tags", "lead_tags"):
                    assert replay[key] == plan[key], (family, level, key)
            if family == "auto":
                decisions.extend(report_decisions(args.sample, level, plan))
            out = args.scratch.resolve() / f"replay-{family}-{level}"
            out.mkdir()
            (out / name).symlink_to((repeats[0] / name).resolve())
            run(args.binary.resolve(), ["compare", scope, out, "--levels", str(level)],
                out / "compare.log", S5_SLIVER_GATES="1")
            evaluation = read(out / "metrics.json")["levels"][0]["after"]
            slivers = evaluation["sliver_gate"]
            residue = evaluation["reachable_residue_mm2"]
            reachable = slivers["initial_reachable_mm2"]
            rows.append({
                "sample": args.sample, "level": level, "family": family,
                "tagged_passes": len(plan["pass_tags"]),
                "coverage_pct": 100 * (1 - residue / reachable) if reachable else 100,
                "reachable_residue_mm2": residue,
                "final_slivers": slivers["final_slivers"]["count"],
                "sliver_mm2": slivers["final_slivers"]["area_mm2"],
                "cleanup_passes": slivers["cleanup"]["count"],
                "wall_over_tolerance_mm": evaluation["wall_skin"]["over_tolerance_mm"],
                "wall_peak_excess_mm": evaluation["wall_skin"]["excess_max_mm"],
                "plan_s": min(repeat["plan_wall_ms"] for repeat in [plan, *other]) / 1000,
            })
            print(args.sample, level, family, rows[-1]["coverage_pct"], flush=True)
    args.output.mkdir(parents=True, exist_ok=True)
    table(args.output / "sample-gate.csv", rows)
    if decisions:
        table(args.output / "family-decisions.csv", decisions)


if __name__ == "__main__":
    main()
