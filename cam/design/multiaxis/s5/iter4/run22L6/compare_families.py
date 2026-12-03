#!/usr/bin/env python3
"""Compare tracked families and check Auto's scheduled coupon posting."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import importlib.util
from pathlib import Path
import sys
import time

from sample_gate import FAMILIES, ROOT, read, report_decisions, run

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("run22s_measure", HERE.parent / "run22s/measure.py")
measure = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = measure
spec.loader.exec_module(measure)

post_spec = importlib.util.spec_from_file_location(
    "s5_post_coverage", ROOT / "cam/spikes/s5-front/tests/post_coverage/audit.py"
)
post_coverage = importlib.util.module_from_spec(post_spec)
post_spec.loader.exec_module(post_coverage)

SCHEDULES = {"bracket": 6, "mold": 11}
REPEATS = range(1, 4)


def inputs(args):
    if args.suite in ("samples", "all"):
        for sample, last_level in SCHEDULES.items():
            source = ROOT / "target/s5" / sample
            scope = args.scratch / "inputs" / sample
            scope.mkdir(parents=True, exist_ok=True)
            for level in range(last_level + 1):
                filename = f"level-{level}.json"
                measure.link(source / filename, scope / filename)
            yield sample, scope, range(last_level + 1) if sample == "bracket" else [last_level]
    if args.suite in ("coupons", "posted-coupons", "all"):
        for base in sorted((args.coupon_archive / "final-inputs").glob("*/level-0.json")):
            name = base.parent.name
            for variant in measure.VARIANTS:
                source = (base.parent if variant == "base" else
                          args.coupon_archive / "final-twins" / name / variant)
                (source / "level-0.json").resolve(strict=True)
                yield f"{name}/{variant}", source, [0]


def plan(args, family, key, source, levels):
    is_sample = key in SCHEDULES
    flags = {"S5_LEVEL_TRACK": "1", "S5_LEVEL_FAMILY": family, "S5_LEVEL_BRIDGES": "1"}
    if is_sample:
        flags["S5_POST_MODEL"] = str(ROOT / "target/s5" / key / "posted-model.json")
    for index in REPEATS:
        dest = args.scratch / "plans" / family / key / str(index)
        dest.mkdir(parents=True, exist_ok=True)
        elapsed = dest / "wall-s"
        if elapsed.is_file() and all((dest / f"level-{n}-after.json").is_file() for n in levels):
            continue
        start = time.monotonic()
        run(args.binary, ["plan", source, dest, "--fronts", "wavefront"], dest / "plan.log", **flags)
        seconds = time.monotonic() - start
        elapsed.write_text(f"{seconds:.6f}\n")
        print(f"{family} {key} run {index} {seconds:.3f} s", flush=True)


def evaluate(args, family, key, source, level):
    is_sample = key in SCHEDULES
    filename = f"level-{level}-after.json"
    directories = [args.scratch / "plans" / family / key / str(i) for i in REPEATS]
    plans = [read(directory / filename) for directory in directories]
    selected = plans[0]
    for repeat in plans[1:]:
        keys = ("after_path", "pass_tags", "lead_tags", "path_exceptions", "finish_stretches", "gaps")
        if any(repeat.get(k) != selected.get(k) for k in keys):
            raise ValueError(f"{family} {key} level {level}: nondeterministic replay input")
        if (repeat.get("wavefront") or {}).get("level_track") != (
            (selected.get("wavefront") or {}).get("level_track")
        ):
            raise ValueError(f"{family} {key} level {level}: nondeterministic tracker decisions")

    dump = f"level-{level}.json"
    scope = args.scratch / "replay-input" / family / key / str(level)
    scope.mkdir(parents=True, exist_ok=True)
    measure.link(source / dump, scope / dump)
    original = ROOT / "target/s5" / key
    summary = read(original / "summary.json") if is_sample else {"sample": key}
    summary["radial_allowance_mm"] = 0.30 if is_sample else 0.0
    measure.write(scope / "summary.json", summary)
    dest = args.scratch / "replay" / family / key / str(level)
    dest.mkdir(parents=True, exist_ok=True)
    measure.link(directories[0] / filename, dest / filename)
    run(args.binary, ["compare", scope, dest, "--levels", str(level)],
        dest / "compare.log", S5_SLIVER_GATES="1")
    evaluated = read(dest / "metrics.json")["levels"][0]["after"]
    slivers = evaluated["sliver_gate"]
    wall = evaluated["wall_skin"]
    reachable = slivers["initial_reachable_mm2"]
    residue = evaluated["reachable_residue_mm2"]
    wavefront = selected.get("wavefront") or {}
    tracker = wavefront.get("level_track") or {}
    attempts = tracker.get("pass_log", [])
    decisions = list(report_decisions(key, level, selected)) if family == "auto" else []
    cutting_families = Counter(
        attempt["scalar_family"] for attempt in attempts if attempt["removed"]
    )
    exact_cut, exact_noncut, model = measure.exact_stop(evaluated, selected["after_path"])
    if posted := evaluated.get("posted"):
        exact_entry = posted["cycle"]["entry_s"]
    else:
        exact_entry = sum(
            measure.block_seconds(a, b)
            for a, b in zip(selected["after_path"], selected["after_path"][1:])
            if b["kind"] in {"Ramp", "Plunge"}
        )
    row = {
        "case": key,
        "level": level,
        "family": family,
        "tagged_passes": len(selected["pass_tags"]),
        "removing_passes": evaluated["pass_count"],
        "coverage_pct": 100 * (reachable - residue) / reachable if reachable else 100,
        "initial_reachable_mm2": reachable,
        "reachable_residue_mm2": residue,
        "final_slivers": slivers["final_slivers"]["count"],
        "sliver_mm2": slivers["final_slivers"]["area_mm2"],
        "cleanup_passes": slivers["cleanup"]["count"],
        "wall_over_tolerance_mm": wall["over_tolerance_mm"],
        "wall_peak_excess_mm": wall["excess_max_mm"],
        "light_cut_pct": 100 * evaluated["under_half_aim_fraction"],
        "exact_stop_cut_s": exact_cut,
        "exact_stop_noncut_s": exact_noncut,
        "exact_stop_entry_s": exact_entry,
        "exact_stop_source": model,
        "blended_cut_s": evaluated["cut_s"],
        "blended_noncut_s": evaluated["link_s"] + evaluated["rapid_s"],
        "blended_entry_s": evaluated["est_entry_s"],
        "plan_s": min(value["plan_wall_ms"] for value in plans) / 1000,
        "tracked_wall_passes": cutting_families["wall"],
        "tracked_poisson_passes": cutting_families["poisson"],
        "exact_wall_passes": sum(tag["family"] == "wall_offset" for tag in selected["pass_tags"]),
        "max_component_visits": wavefront.get("max_component_iterations"),
        "tracker_bite_handoffs": tracker.get("bite_handoffs"),
        "exact_wall_bridges": len(wavefront.get("exact_wall_bridges", {}).get("taken", [])),
    }
    return row, decisions


def measure_case(args, task):
    family, key, source, levels = task
    plan(args, family, key, source, levels)
    rows, decisions = [], []
    for level in levels:
        row, receipts = evaluate(args, family, key, source, level)
        rows.append(row)
        decisions.extend(receipts)
        print(f"{family} {key} L{level} {row['coverage_pct']:.5f}% "
              f"{row['final_slivers']} slivers {row['tagged_passes']} passes", flush=True)
    return rows, decisions


def gates(rows):
    cases = {}
    for row in rows:
        cases.setdefault((row["case"], row["level"]), {})[row["family"]] = row
    for (key, level), arms in cases.items():
        if set(arms) != set(FAMILIES):
            continue
        wall, poisson, auto = (arms[arm] for arm in ("wall", "poisson", "auto"))
        pure = (wall, poisson)
        reference = min(
            pure, key=lambda row: (-row["coverage_pct"], row["final_slivers"], row["tagged_passes"])
        )
        best_cov = max(row["coverage_pct"] for row in pure)
        best_slivers = min(row["final_slivers"] for row in pure)
        fewest = min(row["tagged_passes"] for row in pure)
        coverage_deficit = reference["coverage_pct"] - auto["coverage_pct"]
        added_slivers = auto["final_slivers"] - reference["final_slivers"]
        added_passes = auto["tagged_passes"] - reference["tagged_passes"]
        yield {
            "case": key, "level": level,
            "wall_coverage_deficit_pp": max(best_cov, auto["coverage_pct"]) - wall["coverage_pct"],
            "wall_slivers": wall["final_slivers"],
            "auto_coverage_deficit_pp": best_cov - auto["coverage_pct"],
            "auto_extra_slivers": auto["final_slivers"] - best_slivers,
            "auto_extra_passes": auto["tagged_passes"] - fewest,
            "coverage_best_pure_arm": ("both" if wall["coverage_pct"] == poisson["coverage_pct"]
                                       else max(pure, key=lambda row: row["coverage_pct"])["family"]),
            "auto_tracked_wall": auto["tracked_wall_passes"],
            "auto_tracked_poisson": auto["tracked_poisson_passes"],
            "reference_arm": reference["family"],
            "auto_reference_coverage_deficit_pp": coverage_deficit,
            "auto_reference_added_slivers": added_slivers,
            "auto_reference_added_passes": added_passes,
            "auto_reference_pass": coverage_deficit <= 0.1 and added_slivers <= 0 and added_passes <= 1,
        }


def compare(args, tasks):
    rows, decisions, errors = [], [], []
    with ThreadPoolExecutor(max_workers=args.jobs) as executor:
        pending = [(task, executor.submit(measure_case, args, task)) for task in tasks]
        for (family, key, _, _), future in pending:
            try:
                measured, attempts = future.result()
            except Exception as error:
                errors.append({"case": key, "family": family, "error": str(error)})
                print(f"{family} {key}: {error}", file=sys.stderr, flush=True)
            else:
                rows.extend(measured)
                decisions.extend(attempts)
            if args.suite == "samples":
                measure.table(args.output / "comparison.csv", rows)
                measure.table(args.output / "comparison-gates.csv", list(gates(rows)))
    measure.table(args.output / "comparison.csv", rows)
    measure.table(args.output / "family-decisions.csv", decisions)
    measure.table(args.output / "comparison-gates.csv", list(gates(rows)))
    measure.table(args.output / "comparison-errors.csv", errors)
    return not errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--scratch", required=True, type=Path,
                        help="Use a fresh scratch directory for each candidate")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--coupon-archive", type=Path, default=Path("/tmp/s5-run20w"))
    parser.add_argument("--coupon-poster", type=Path, help="native NC verifier for Auto coupon posting")
    parser.add_argument("--suite", choices=("samples", "coupons", "posted-coupons", "all"), default="all",
                        help="posted-coupons runs the strict Auto posting gate by itself")
    parser.add_argument("--arm", choices=FAMILIES, action="append")
    parser.add_argument("--case", action="append", help="Run this sample or coupon key only")
    parser.add_argument("--jobs", choices=(1, 2), type=int, default=1)
    args = parser.parse_args()
    args.binary = args.binary.resolve(strict=True)
    args.scratch = args.scratch.resolve()
    if args.suite == "posted-coupons" and args.arm and set(args.arm) != {"auto"}:
        parser.error("posted-coupons supports the auto arm")
    selection = [(key, source, levels) for key, source, levels in inputs(args)
                 if not args.case or key in args.case]
    if not selection:
        parser.error("empty case selection")
    arms = args.arm or FAMILIES
    posted_cases = [(post_coverage.TRACKER_AUTO, *key.split("/", 1), source.resolve())
                    for key, source, _ in selection if "auto" in arms and key not in SCHEDULES]
    if posted_cases:
        if args.coupon_poster is None:
            parser.error("--coupon-poster is required for Auto coupon cases")
        args.coupon_poster = args.coupon_poster.resolve(strict=True)
    args.output.mkdir(parents=True, exist_ok=True)
    passed = True
    if args.suite != "posted-coupons":
        tasks = [(family, key, source, levels) for key, source, levels in selection for family in arms]
        passed = compare(args, tasks)
    if posted_cases:
        passed &= post_coverage.coupon_matrix(
            args.binary, args.coupon_poster, args.scratch / "posted", posted_cases,
            args.jobs, args.output / "posted-coupon-coverage.json",
        )
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
