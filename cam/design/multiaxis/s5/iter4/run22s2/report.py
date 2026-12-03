#!/usr/bin/env python3
"""Extract wall, steerer and pass metrics from the S5 chronological replays."""

import argparse
from collections import defaultdict
import csv
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "run22s"))
from measure import cases, read, table


def result(scratch, case, method):
    directory = scratch / "replay" / ("current" if method == "kernel" else method) / case.key
    metrics = read(directory / "metrics.json")["levels"][0]["before" if method == "kernel" else "after"]
    gate = metrics["sliver_gate"]
    passes = gate["after_passes"]
    stock = gate["initial_reachable_mm2"]
    result = {
        "case": case.family,
        "variant": case.variant,
        "method": method,
        "coverage_pct": 100 * (1 - metrics["reachable_residue_mm2"] / stock) if stock else 100,
        "removing_passes": metrics["pass_count"],
        "replayed_pass_ranges": len(passes),
        "mean_pass_mm": sum(p["length_mm"] for p in passes) / len(passes) if passes else None,
        "lateral_cut_mm": metrics["lateral_cut_mm"],
        "slivers": gate["final_slivers"]["count"],
        "sliver_area_mm2": gate["final_slivers"]["area_mm2"],
        "cleanup_passes": gate["cleanup"]["count"],
    }
    result.update({f"wall_{key}": value for key, value in metrics.get("wall_skin", {}).items()})
    counters = {}
    if method == "stepper":
        plan = scratch / method / case.key
        results = [read(plan / str(i) / case.path_file) for i in (1, 2, 3)]
        result["plan_s"] = min(run["plan_wall_ms"] for run in results) / 1000
        path_keys = ("after_path", "pass_tags", "gaps", "finish_stretches")
        result["repeat_paths_match"] = all(
            all(run.get(key) == results[0].get(key) for key in path_keys) for run in results[1:]
        )
        counters = results[0]["wavefront"]["stepper"]
    emitted = counters.get("emitted_chords")
    result["endpoint_evaluations_per_chord"] = counters["evaluations"] / emitted if emitted else None
    result["construction_attempts_per_chord"] = counters.get("edge_attempts", 0) / emitted if emitted else None
    result["certificates_per_chord"] = counters["certificates"] / emitted if emitted else None
    result.update({key: value for key, value in counters.items() if isinstance(value, int)})
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("csv", type=Path)
    parser.add_argument("--case", action="append", help="Report selected case keys only")
    parser.add_argument("--method", action="append", choices=("current", "kernel", "stepper"))
    args = parser.parse_args()
    rows = [
        result(args.scratch, case, method)
        for case in cases("all")
        if not args.case or case.key in args.case
        for method in (args.method or ("current", "kernel", "stepper"))
    ]
    round_one = defaultdict(list)
    with (HERE.parent / "run22s" / "passes.csv").open(newline="") as stream:
        for checkpoint in csv.DictReader(stream):
            if checkpoint["method"] == "stepper":
                key = checkpoint["case"], checkpoint["variant"]
                round_one[key].append(float(checkpoint["length_mm"]))
    for row in rows:
        if row["method"] == "stepper":
            lengths = round_one[row["case"], row["variant"]]
            row["round1_pass_ranges"] = len(lengths)
            row["round1_mean_pass_mm"] = sum(lengths) / len(lengths) if lengths else None
    table(args.csv, rows)


if __name__ == "__main__":
    main()
