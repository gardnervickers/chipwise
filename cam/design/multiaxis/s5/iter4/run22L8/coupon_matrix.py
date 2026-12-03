#!/usr/bin/env python3
"""Measure the three tracker arms and verify the Rate arm's decoded NC coverage."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
import csv
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / version) for version in ("run22L6", "run22L7")]
from compare_families import measure, post_coverage as audit
from pass_ledger import removed_cells

ARMS = ("wall", "poisson", "rate")
WALL_DUMP = "p-island-funnel/dump"
HELD_OUT = {
    "f-two-bosses": ("base", "mirror", "wall-plus"),
    "p-island-funnel": ("base", "dump"),
    "t-wall-wedge-30": ("base", "wall-minus"),
    "u-wall-wedge-60": ("base", "dump"),
}
ENV = {k: v for k, v in os.environ.items() if not k.startswith("S5_")}
ENV.update(RAYON_NUM_THREADS="4", RUST_TEST_THREADS="8", CARGO_BUILD_JOBS="8")


def execute(argv, directory, log, timeout, **flags):
    directory.mkdir(parents=True, exist_ok=True)
    logfile = directory / log
    with logfile.open("w") as stream:
        result = subprocess.run(argv, env=ENV | flags, stdout=stream, stderr=subprocess.STDOUT,
                                timeout=timeout)
    return result.returncode, logfile


def plan(binary, source, directory, flags, timeout):
    path = directory / "level-0-after.json"
    if not path.is_file():
        code, log = execute([binary, "plan", source, directory, "--fronts", "wavefront"],
                            directory, "plan.log", timeout, **flags)
        if code or not path.is_file():
            raise RuntimeError(f"plan exited {code}, see {log}")
    return path


def verify_plan(reference, repeat):
    for key in ("after_path", "gaps", "pass_tags", "lead_tags", "path_exceptions", "finish_stretches"):
        if reference.get(key) != repeat.get(key):
            raise ValueError(f"repeat changed {key}")


def tracker(plan_doc):
    return (plan_doc.get("wavefront") or {}).get("level_track") or {}


def replay(args, key, source, path, directory):
    scope = args.scratch / "inputs" / key
    scope.mkdir(parents=True, exist_ok=True)
    if not (scope / "level-0.json").exists():
        try:
            (scope / "level-0.json").symlink_to(source / "level-0.json")
        except FileExistsError:
            pass
    directory.mkdir(parents=True, exist_ok=True)
    measure.link(path, directory / path.name)
    code, log = execute([args.evaluator, "compare", scope, directory, "--levels", "0"],
                        directory, "compare.log", args.timeout, S5_SLIVER_GATES="1")
    if code:
        raise RuntimeError(f"replay exited {code}, see {log}")
    evaluation = measure.read(directory / "metrics.json")["levels"][0]["after"]
    return evaluation, removed_cells(log, 0)


def decisions(case, arm, plan_doc, detailed):
    counts = tracker(plan_doc)
    for index, row in enumerate(counts.get("family_decisions", []), 1):
        pass_index = row.get("pass_log_index")
        record = counts["pass_log"][pass_index] if pass_index is not None else {}
        yield {"case": case, "arm": arm, "visit": index, "component_seed_x_mm": row["seed"][0],
               "component_seed_y_mm": row["seed"][1], "pass_end": record.get("end"),
               "removed": record.get("removed"), **{
                   key: json.dumps(value, separators=(",", ":")) if isinstance(value, (dict, list)) else value
                   for key, value in row.items() if key != "seed"
               }}
    if detailed and arm != "rate":
        for index, record in enumerate(counts.get("pass_log", []), 1):
            geometry = record.get("geometry") or {}
            seed = geometry.get("seed") or (None, None)
            yield {"case": case, "arm": arm, "visit": index, "pass_log_index": index - 1,
                   "component_seed_x_mm": seed[0], "component_seed_y_mm": seed[1],
                   "family": record["scalar_family"], "pass_end": record["end"],
                   "removed": record["removed"]}


def causes(case, arm, plan_doc, radius):
    hits = Counter()
    area = Counter()
    for attempt in tracker(plan_doc).get("pass_log", []):
        for item in attempt["leftovers"]:
            trace = item.get("trace") or {}
            cause = ("skipped tracker stretch", trace.get("cause", "unrecorded"))
            hits[cause] += 1
            area[cause] += trace.get("area_radius2", 0) * radius**2
    for gap in plan_doc.get("gaps", []):
        cause = ("final planner gap", f"{gap['kind']}: {gap['reason']}")
        hits[cause] += 1
        area[cause] += gap.get("area_mm2", 0)
    for (scope, cause), count in sorted(hits.items()):
        yield {"case": case, "arm": arm, "scope": scope, "cause": cause,
               "count": count, "reported_area_mm2": area[scope, cause]}


def model_seconds(path, feeds):
    buckets = Counter()
    for a, b in zip(path, path[1:]):
        kind = b["kind"]
        bucket = "cut" if kind in measure.CUT else "entry" if kind in {"Ramp", "Plunge"} else "noncut"
        buckets[bucket] += measure.block_seconds(a, b, feeds)
    return {f"exact_stop_{name}_s": buckets[name] for name in ("cut", "noncut", "entry")}


def strict(args, source, directory, flags):
    model_file = directory / "model.json"
    model = audit.coupon_model(source / "level-0.json")
    audit.write(model_file, model)
    flags = flags | {"S5_POST_MODEL": str(model_file), "S5_TRACE_CUT_COVERAGE": "1"}
    path = plan(args.binary, source, directory, flags, args.timeout)
    planner = audit.artifact_coverage(path)
    nc_path = directory / "nc-coverage.json"
    code, log = execute([args.poster, path, model_file, nc_path], directory, "post.log", args.timeout)
    nc = audit.nc_coupon_coverage(nc_path, planner) if code == 0 else {}
    verified = not code and bool(planner["matched_source_cut_chords"]) and audit.result(planner, nc)
    return path, {
        "strict_pass": verified and planner["planner_omitted_entry_chords"] == 0,
        "source_cuts": planner["input_cut_chords"] - planner["input_zero_length_cut_chords"],
        "exact_sources_mapped": planner["matched_source_cut_chords"],
        "missing_sources": len(planner["missing_source_cut_chords"]),
        "omitted_cuts": planner["planner_omissions"],
        "omitted_entries": planner["planner_omitted_entry_chords"],
        "fed_aliases": len(planner["certified_removal_free_posted_chords"]),
        "native_post_exit": code,
        "missing_nc_ranges": len(nc["missing_exported_chords_in_nc"]) if nc else None,
        "max_nc_endpoint_error_mm": nc.get("maximum_decoded_endpoint_error_mm"),
        "native_post_error": log.read_text().strip()[-500:] if code else "",
    }


def measure_case(args, arm, key, source, detailed):
    archived = args.wall_dump_archive is not None and arm == "wall" and key == WALL_DUMP
    directory = args.scratch / ("archive" if archived else args.mode) / arm / key
    receipt = directory / "receipt.json"
    if receipt.is_file():
        return measure.read(receipt)
    flags = {"S5_LEVEL_TRACK": "1", "S5_LEVEL_BRIDGES": "1", "S5_LEVEL_FAMILY": arm}
    timeout = args.timeout
    if arm == "wall" and key == WALL_DUMP:
        timeout = max(timeout, args.wall_dump_timeout)
    post = {}
    times = []
    paths = []
    if archived:
        path = args.wall_dump_archive
        doc = measure.read(path)
        feeds = (3000.0, 714.0)
        post["plan_source"] = "22L6 isolated Wall diagnostic"
    elif args.mode == "posted":
        strict_dir = directory / "run"
        strict_dir.mkdir(parents=True, exist_ok=True)
        path, post = strict(args, source, strict_dir, flags)
        doc = measure.read(path)
        feeds = (5000.0, 714.0)
    else:
        for index in range(1, 4):
            try:
                paths.append(plan(args.binary, source, directory / str(index), flags, timeout))
            except (subprocess.TimeoutExpired, RuntimeError) as error:
                if not paths:
                    raise
                post["timing_failure"] = str(error)
                break
        path = paths[0]
        doc = measure.read(path)
        repeat_tracker = tracker(doc)
        for repeat_path in paths:
            repeat = measure.read(repeat_path)
            verify_plan(doc, repeat)
            if tracker(repeat) != repeat_tracker:
                raise ValueError("repeat changed tracker decisions")
            times.append(repeat["plan_wall_ms"] / 1000)
        feeds = (3000.0, 714.0)
    trace_doc = doc
    if detailed and args.mode == "comparison" and not archived:
        diagnostic_flags = flags | {"S5_TRACE_LEVEL_GEOMETRY": "1", "S5_TRACE_LEVEL_CAUSES": "1"}
        try:
            trace_doc = measure.read(plan(args.binary, source, directory / "trace",
                                         diagnostic_flags, timeout))
            verify_plan(doc, trace_doc)
        except (subprocess.TimeoutExpired, RuntimeError) as error:
            post["trace_failure"] = str(error)
    metrics, removed = replay(args, key, source, path, directory / "replay")
    radius = measure.read(source / "level-0.json")["tool_radius"]
    measured = metrics["orderliness"]["passes"]
    removing = [p for p in measured if any(i in removed for i in range(p["first_chord"], p["last_chord"] + 1))]
    sliver_gate = metrics["sliver_gate"]
    residue = metrics["reachable_residue_mm2"]
    reachable = sliver_gate["initial_reachable_mm2"]
    counts = tracker(doc)
    recorded = Counter(p["scalar_family"] for p in counts.get("pass_log", []) if p["removed"])
    chords = counts.get("emitted_chords", 0)
    row = {
        "case": key, "arm": arm, "coverage_pct": 100 * (reachable - residue) / reachable if reachable else 100,
        "final_slivers": sliver_gate["final_slivers"]["count"], "reachable_residue_mm2": residue,
        "sliver_mm2": sliver_gate["final_slivers"]["area_mm2"],
        "cleanup_passes": sliver_gate["cleanup"]["count"],
        "wall_over_tolerance_mm": metrics["wall_skin"]["over_tolerance_mm"],
        "tagged_passes": len(doc["pass_tags"]), "removing_passes": len(removing),
        "short_removing_passes": sum(0 < p["cutting_mm"] < 6 * radius for p in removing),
        "light_cut_pct": 100 * metrics["under_half_aim_fraction"],
        **model_seconds(doc["after_path"], feeds),
        "blended_cut_s": metrics["cut_s"], "blended_noncut_s": metrics["link_s"] + metrics["rapid_s"],
        "blended_entry_s": metrics["est_entry_s"],
        "plan_min3_s": min(times) if len(times) == 3 else None, "timed_repeats": len(times),
        "tracker_wall_passes": recorded["wall"], "tracker_poisson_passes": recorded["poisson"],
        "tracker_bite_handoffs": counts.get("bite_handoffs"), "cheap_samples": counts.get("cheap_load_samples"),
        "tracker_emitted_chords": chords,
        "cheap_samples_per_tracker_chord": counts["cheap_load_samples"] / chords if chords else None,
        "independent_illegal_centres": metrics["verification"]["illegal_centre_chords"],
        "independent_non_climb_mm": metrics["verification"]["non_climb_mm"],
        **post,
    }
    data = {"row": row, "decisions": list(decisions(key, arm, trace_doc, detailed)),
            "causes": list(causes(key, arm, trace_doc, radius)) if detailed else []}
    measure.write(receipt, data)
    return data


def gate_rows(rows):
    cases = {}
    for row in rows:
        cases.setdefault(row["case"], {})[row["arm"]] = row
    for case, arms in cases.items():
        if not all(arm in arms for arm in ARMS):
            continue
        pure = [arms[arm] for arm in ("wall", "poisson")]
        reference = min(pure, key=lambda row: (-row["coverage_pct"], row["final_slivers"], row["tagged_passes"]))
        rate = arms["rate"]
        deficit = reference["coverage_pct"] - rate["coverage_pct"]
        slivers = rate["final_slivers"] - reference["final_slivers"]
        passes = rate["tagged_passes"] - reference["tagged_passes"]
        yield {"case": case, "reference_arm": reference["arm"], "rate_coverage_deficit_pp": deficit,
               "rate_added_slivers": slivers, "rate_added_tagged_passes": passes,
               "rate_comparison_pass": deficit <= 0.1 and slivers <= 0 and passes <= 1,
               "both_pure_below_99_9_pct": all(p["coverage_pct"] < 99.9 for p in pure),
               "both_pure_leave_slivers": all(p["final_slivers"] > 0 for p in pure)}


def archived_references():
    archive = HERE.parent / "run22L6" / "coupons"
    rows = {}
    for filename in ("comparison.csv", "p-dump-wall-recovered.csv"):
        with (archive / filename).open() as stream:
            for row in csv.DictReader(stream):
                if row["family"] not in {"wall", "poisson"}:
                    continue
                rows[row["case"], row["family"]] = {
                    "case": row["case"], "arm": row["family"], "coverage_pct": float(row["coverage_pct"]),
                    "final_slivers": int(row["final_slivers"]), "tagged_passes": int(row["tagged_passes"]),
                }
    return list(rows.values())


def decision_columns(row):
    columns = {key: value for key, value in row.items() if key not in ("wall", "poisson")}
    for arm in ("wall", "poisson"):
        if row.get(arm):
            columns.update({f"{arm}_{key}": value for key, value in json.loads(row[arm]).items()})
    return columns


def collect_held_out(args, receipts):
    output = args.output
    detailed = {f"{name}/{variant}" for name, variants in HELD_OUT.items() for variant in variants}
    trace = [item for item in receipts if item["row"]["case"] in detailed]
    isolated = args.scratch / "archive" / "wall" / WALL_DUMP / "receipt.json"
    if isolated.is_file() and not any(item["row"]["case"] == WALL_DUMP and item["row"]["arm"] == "wall"
                                      for item in trace):
        trace.append(measure.read(isolated))
    measure.table(output / "held-out-trace.csv", [item["row"] for item in trace])
    for report, field in (("held-out-causes.csv", "causes"), ("held-out-decisions.csv", "decisions")):
        detail_rows = [
            {**decision_columns(row), "plan_source": item["row"].get("plan_source")}
            for item in trace for row in item[field]
        ]
        measure.table(output / report, detail_rows)


def collect(args):
    output = args.output
    output.mkdir(parents=True, exist_ok=True)
    receipts = [measure.read(path) for path in sorted((args.scratch / args.mode).glob("*/*/*/receipt.json"))]
    rows = [item["row"] for item in receipts]
    if args.mode == "posted":
        measure.table(output / "coupon-posted.csv", rows)
        return
    if not args.matrix_only:
        collect_held_out(args, receipts)
    measure.table(output / "coupon-matrix.csv", rows)
    gates = list(gate_rows(rows))
    measure.table(output / "coupon-gates.csv", gates)
    measured_rate = [row for row in rows if row["arm"] == "rate"]
    archived_gates = list(gate_rows(archived_references() + measured_rate))
    measure.table(output / "coupon-gates-22l6-reference.csv", archived_gates)
    decisions = [decision_columns(row) for item in receipts for row in item["decisions"]]
    measure.table(output / "coupon-rate-decisions.csv", [row for row in decisions if row["arm"] == "rate"])
    print(f"{len(rows)} matrix rows, {len(gates)} three-arm comparisons, "
          f"{sum(not row['rate_comparison_pass'] for row in gates)} comparison failures. "
          f"{sum(not row['rate_comparison_pass'] for row in archived_gates)} failures on "
          f"{len(archived_gates)} comparisons with the archived 22L6 pure arms.", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--evaluator", required=True, type=Path, help="replay executable with 22L7 removal trace")
    parser.add_argument("--poster", type=Path)
    parser.add_argument("--archive", default=Path("/tmp/s5-run20w"), type=Path)
    parser.add_argument("--scratch", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--mode", choices=("comparison", "posted"), default="comparison")
    parser.add_argument("--arm", choices=ARMS, action="append")
    parser.add_argument("--case", action="append")
    parser.add_argument("--held-out", action="store_true", help="run the detailed base and worst cases only")
    parser.add_argument("--collect", action="store_true")
    parser.add_argument("--matrix-only", action="store_true", help="preserve previously collected held-out artifacts")
    parser.add_argument("--jobs", type=int, default=2)
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--wall-dump-timeout", type=int, default=660)
    parser.add_argument("--wall-dump-archive", type=Path, help="optional archived Wall p/dump plan for Step 2")
    args = parser.parse_args()
    if args.collect:
        collect(args)
        return 0
    if args.mode == "posted" and args.poster is None:
        parser.error("--mode posted requires --poster")
    args.output.mkdir(parents=True, exist_ok=True)
    archive = args.archive.resolve(strict=True)
    tasks = []
    arms = args.arm or (["rate"] if args.mode == "posted" else ARMS)
    for base in sorted((archive / "final-inputs").glob("*/level-0.json")):
        name = base.parent.name
        for variant in measure.VARIANTS:
            case = f"{name}/{variant}"
            detailed = variant in HELD_OUT.get(name, ())
            if (args.case and case not in args.case) or (args.held_out and not detailed):
                continue
            source = base.parent if variant == "base" else archive / "final-twins" / name / variant
            source.joinpath("level-0.json").resolve(strict=True)
            tasks.extend((arm, case, source, detailed) for arm in arms)
    if not tasks:
        parser.error("no selected coupon tasks")
    # Start the known long recovery early to avoid leaving a worker idle at the tail of the matrix.
    tasks.sort(key=lambda task: (task[1] != WALL_DUMP, not task[3]))
    errors = []
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        pending = {pool.submit(measure_case, args, *task): task for task in tasks}
        for future in as_completed(pending):
            arm, case, _, _ = pending[future]
            try:
                row = future.result()["row"]
            except Exception as error:
                errors.append({"case": case, "arm": arm, "error": str(error)})
                print(f"{arm} {case}: {error}", flush=True)
            else:
                print(f"{arm} {case}: {row['coverage_pct']:.4f}% / {row['final_slivers']} slivers / "
                      f"{row['tagged_passes']} passes / {row.get('strict_pass', '')}", flush=True)
    if errors:
        label = "-".join(arms)
        measure.table(args.output / f"coupon-{args.mode}-{label}-errors.csv", errors)
    return bool(errors)


if __name__ == "__main__":
    sys.exit(main())
