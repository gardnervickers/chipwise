#!/usr/bin/env python3
"""Run full chronological S5 operations and summarize production replay."""
import argparse
from collections import Counter
import csv
import json
import os
from pathlib import Path
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "run22L8"))
from measure_samples import ROOT, command, link_into, load_module, post

SAMPLES = ("bracket", "mold", "manifold")
TIMES = ("exact_cut_s", "exact_noncut_s", "exact_entry_s")
GATES = ("engaged_link_mm", "wrong_direction_mm", "rapid_collisions",
         "entry_violations", "omitted_cuts", "omitted_entries")


def read(file):
    return json.loads(file.read_bytes())


def save_csv(file, rows):
    with file.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def source_levels(source):
    return sorted(int(f.stem.rsplit("-", 1)[-1]) for f in source.glob("level-*.json"))


def plan(args, source, directory):
    flags = dict(S5_TRACE_CUT_COVERAGE="1", S5_POST_MODEL=str(source / "posted-model.json"))
    if args.arm == "tracker":
        flags.update(S5_LEVEL_TRACK="1", S5_LEVEL_FAMILY="auto", S5_LEVEL_BRIDGES="1")
    env = {key: value for key, value in os.environ.items() if not key.startswith("S5_")}
    env.update(CARGO_BUILD_JOBS="8", RUST_TEST_THREADS="8", RAYON_NUM_THREADS="4", **flags)
    for repeat in range(1, 4):
        dest = directory / f"plan-{repeat}"
        dest.mkdir(parents=True, exist_ok=True)
        marker = dest / "complete"
        if marker.exists():
            continue
        started = time.monotonic()
        with (dest / "plan.log").open("wb") as log:
            status = subprocess.run(
                [args.binary, "plan", source, dest, "--fronts", "wavefront"], cwd=ROOT,
                env=env, stdout=log, stderr=subprocess.STDOUT, timeout=1800,
            ).returncode
        if status:
            raise RuntimeError(f"Planning failed at {dest / 'plan.log'}")
        marker.write_text(f"{time.monotonic() - started:.6f}\n")


def replay(args, audit, source, directory, levels):
    first = directory / "plan-1"
    receipt, _, _, _, _ = post(args, audit, source, args.sample, directory, first, levels)
    dest = directory / "replay"
    dest.mkdir(exist_ok=True)
    for level in levels:
        link_into(first / f"level-{level}-after.json", dest)
    link_into(receipt, dest)
    log = dest / "compare.log"
    if not (dest / "complete").exists():
        status = command([args.binary, "compare", source, dest], log, S5_SLIVER_GATES="1")
        if status:
            raise RuntimeError(f"Replay failed at {log}")
        (dest / "complete").touch()


def cycle_columns(cycle):
    return dict(exact_cut_s=cycle["cutting_s"],
                exact_noncut_s=cycle["fed_links_s"] + cycle["rapid_s"],
                exact_entry_s=cycle["entry_s"])


def stock_columns(metric, diameter):
    sliver = metric["sliver_gate"]
    wall = metric["wall_skin"]
    residue = metric["reachable_residue_mm2"]
    initial = sliver["initial_reachable_mm2"] if sliver else None
    passes = sliver["after_passes"] if sliver else []
    removing = [item for item in passes if item["removed_mm2"] > 0]
    return dict(reachable_residue_mm2=residue, initial_reachable_mm2=initial,
                coverage_pct=100 * (1 - residue / initial) if initial else (
                    100.0 if initial == 0 and residue == 0 else None),
                slivers=sliver["final_slivers"]["count"] if sliver else None,
                sliver_mm2=sliver["final_slivers"]["area_mm2"] if sliver else None,
                cleanup_passes=sliver["cleanup"]["count"] if sliver else None,
                removing_passes=len(removing) if sliver else None,
                short_removing=sum(0 < item["length_mm"] < 3 * diameter for item in removing)
                if sliver else None,
                wall_over_tolerance_mm=wall["over_tolerance_mm"] if wall else None,
                wall_p50_excess_mm=wall["excess_p50_mm"] if wall else None,
                wall_p95_excess_mm=wall["excess_p95_mm"] if wall else None,
                wall_peak_excess_mm=wall["excess_max_mm"] if wall else None,
                wall_unreachable_mm=wall["unreachable_mm"] if wall else None,
                lifts=metric["lifts"], blended_cut_s=metric["cut_s"],
                blended_noncut_s=metric["link_s"] + metric["rapid_s"],
                blended_entry_s=metric["est_entry_s"], evaluation_gap=metric.get("evaluation_gap"))


def cause_rows(arm, sample, level, doc):
    prefix = dict(arm=arm, sample=sample, level=level)
    wave = doc.get("wavefront") or {}
    stepper = wave.get("stepper") or {}
    track = wave.get("level_track") or {}
    trace = {
        "station refusal": stepper.get("station_refusals"),
        "stepper end": stepper.get("pass_ends"),
        "stepper access": {"no certified access": stepper.get("inaccessible", 0)},
        "stepper retirement": stepper.get("retired"),
        "wavefront start": wave.get("open_starts"),
        "wavefront end": wave.get("open_ends"),
        "tracker end": Counter(entry["end"] for entry in track.get("pass_log", [])),
        "tracker outcome": Counter(entry["outcome"] for entry in track.get("family_decisions", [])),
        "tracker skipped stretch": Counter(
            "boundary slide" if stretch["boundary_slide"] else "cleared-bank continuation"
            for entry in track.get("pass_log", []) for stretch in entry["leftovers"]),
        "tracker bridge refusal": (track.get("air_bridges") or {}).get("refused"),
        "wall bridge refusal": (wave.get("exact_wall_bridges") or {}).get("refused"),
        "leftover bridge refusal": (stepper.get("leftover_bridges") or {}).get("refused"),
    }
    for name, counts in trace.items():
        if isinstance(counts, dict):
            for cause, count in sorted(counts.items()):
                if count:
                    yield dict(**prefix, stage=name, cause=cause, count=count,
                               area_mm2=None, x=None, y=None)
    for retirement in wave.get("field_retirements", []):
        x, y = retirement["seed"]
        yield dict(**prefix, stage=retirement["stage"], cause=retirement["reason"], count=1,
                   area_mm2=None, x=x, y=y)
    for gap in doc["gaps"]:
        point = gap.get("location") or (None, None)
        yield dict(**prefix, stage=gap["kind"], cause=gap["reason"], count=1,
                   area_mm2=gap.get("area_mm2"), x=point[0], y=point[1])


def candidate_rows(args, audit, source, directory, levels):
    first = directory / "plan-1"
    receipt, posted, inputs, bad_fed, exit_code = post(
        args, audit, source, args.sample, directory, first, levels
    )
    metrics = {row["level"]: row["after"] for row in read(directory / "replay/metrics.json")["levels"]}
    repeats = [directory / f"plan-{repeat}" for repeat in args.repeats]
    rows, causes, per_run_ms = [], [], [0.0 for _ in repeats]
    for level, (doc, coverage) in inputs.items():
        metric = metrics[level]
        other = [doc if path == first else read(path / f"level-{level}-after.json")
                 for path in repeats]
        same = all(doc[key] == run[key] for run in other
                   for key in ("after_path", "pass_tags", "lead_tags", "gaps"))
        same = same and all(doc.get("incoming") == run.get("incoming") for run in other)
        for index, run in enumerate(other):
            per_run_ms[index] += run["plan_wall_ms"]
        nc = audit.nc_sample_coverage(posted, level, coverage)
        contact = metric["posted"]["contact"]
        bad_aliases = sum(i == level for i, _ in bad_fed)
        bad_sources = len(coverage["missing_source_cut_chords"])
        ranges = nc["missing_exported_chords_in_nc"]
        bad_posted_chords = {chord for span in ranges
                             for chord in range(span["first_chord"], span["last_chord"] + 1)}
        bad_posted_sources = len(bad_posted_chords.intersection(
            coverage["nonzero_exported_cut_chords"]))
        # The production receipt carries the entry oracle count at operation scope.
        # When nonzero, retain it in operations.csv and mark level attribution unknown.
        entry_violations = 0 if posted["entry_violations"] == 0 else None
        zero = dict(engaged_link_mm=contact["engaged_link_mm"],
                    wrong_direction_mm=contact["wrong_direction_mm"],
                    rapid_collisions=len(posted["level_stock"][level]["rapid_collisions"]),
                    entry_violations=entry_violations,
                    omitted_cuts=coverage["planner_omissions"],
                    omitted_entries=posted["omitted_entry_chords"][level])
        input_cuts = coverage["input_cut_chords"] - coverage["input_zero_length_cut_chords"]
        dump = read(source / f"level-{level}.json")
        empty_scope = not (dump["before_path"] or dump["section"]["centre_domain_polylines"])
        strict = (bool(input_cuts) or empty_scope) and not any(
            (*zero.values(), bad_sources, ranges, bad_aliases,
             contact["engaged_link_moves"], contact["wrong_direction_moves"]))
        strict = strict and entry_violations is not None
        diameter = 2 * dump["tool_radius"]
        posted_sources = coverage["matched_source_cut_chords"] - bad_posted_sources - bad_aliases
        rows.append(dict(
            arm=args.arm, sample=args.sample, level=level, **stock_columns(metric, diameter),
            scheduled_lifts=len(doc["link_checks"]["lifts"]),
            posted_lifts=posted["level_stock"][level]["retract_groups"],
            **cycle_columns(metric["posted"]["cycle"]),
            min3_plan_s=min(run["plan_wall_ms"] for run in other) / 1000,
            repeat_geometry_equal=same, camcheck_exit=exit_code, **zero,
            input_cuts=input_cuts, mapped_sources=coverage["matched_source_cut_chords"],
            posted_sources=posted_sources,
            posted_coverage_pct=100 * posted_sources / input_cuts if input_cuts else (
                100.0 if empty_scope else None),
            decoded_cut_ranges_missing=len(ranges), exact_sources_missing=bad_sources,
            decoded_fed_aliases=len(coverage["certified_removal_free_posted_chords"]) - bad_aliases,
            decoded_fed_aliases_missing=bad_aliases,
            decoded_endpoint_error_mm=nc["maximum_decoded_endpoint_error_mm"],
            strict_posted_pass=strict, empty_scope=empty_scope,
            posted_level_present=posted["level_stock"][level]["level_present"],
            posted_floor_cut=posted["level_stock"][level]["floor_cut"],
            kernel_floor_cut=posted["baseline_level_stock"][level]["floor_cut"],
        ))
        causes.extend(cause_rows(args.arm, args.sample, level, doc))
    operation = operation_row(args.arm, args.sample, rows, posted, exit_code)
    cli = [float((p / "complete").read_text()) for p in repeats if (p / "complete").is_file()]
    operation.update(min3_plan_s=min(per_run_ms) / 1000,
                     min3_cli_s=min(cli) if len(cli) == len(repeats) else None,
                     level_zero_fails=sum(any(row[key] for key in GATES) for row in rows),
                     strict_fail_levels=sum(not row["strict_posted_pass"] for row in rows))
    return rows, causes, operation


def operation_row(arm, sample, rows, posted, exit_code, kernel=False):
    key = "baseline_" if kernel else ""
    quality = posted[f"{key}cutting_quality"]
    return dict(arm=arm, sample=sample, levels=len(rows), camcheck_exit=exit_code,
                **cycle_columns(posted[f"{key}cycle_split"]),
                **{name: sum(row[name] or 0 for row in rows) for name in (
                    "reachable_residue_mm2", "blended_cut_s", "blended_noncut_s", "lifts", "posted_lifts",
                    "slivers", "short_removing", "wall_over_tolerance_mm")},
                scheduled_lifts=None if kernel else sum(row["scheduled_lifts"] for row in rows),
                engaged_link_mm=quality["engaged_link_mm"],
                wrong_direction_mm=quality["wrong_direction_mm"],
                rapid_collisions=sum(row["rapid_collisions"] for row in rows),
                entry_violations=posted[f"{key}entry_violations"],
                omitted_cuts=sum(row["omitted_cuts"] for row in rows),
                omitted_entries=sum(row["omitted_entries"] for row in rows),
                mapped_sources=None if kernel else sum(row["mapped_sources"] for row in rows),
                input_cuts=sum(row["input_cuts"] for row in rows),
                posted_sources=sum(row["posted_sources"] for row in rows),
                decoded_fed_aliases=None if kernel else sum(row["decoded_fed_aliases"] for row in rows))


def kernel_rows(args, source, directory):
    posted = read(directory / "plan-1/after-camcheck.json")
    metrics = read(directory / "replay/metrics.json")["levels"]
    with args.kernel_timing.open(newline="") as stream:
        timing = {int(row["level"]): row for row in csv.DictReader(stream)
                  if row["sample"] == args.sample}
    with args.kernel_coverage.open(newline="") as stream:
        native = {int(row["level"]): row for row in csv.DictReader(stream)
                  if row["sample"] == args.sample}
    rows = []
    for summary in metrics:
        level, metric = summary["level"], summary["before"]
        dump = read(source / f"level-{level}.json")
        diameter = 2 * dump["tool_radius"]
        quality = posted["baseline_cutting_quality"]
        nc = native[level]
        sources = int(nc["source_cuts"])
        decoded = int(nc["decoded_cuts"])
        empty_scope = not (dump["before_path"] or dump["section"]["centre_domain_polylines"])
        rows.append(dict(
            arm="kernel", sample=args.sample, level=level, **stock_columns(metric, diameter),
            scheduled_lifts=None, posted_lifts=posted["baseline_level_stock"][level]["retract_groups"],
            **cycle_columns(metric["posted"]["cycle"]),
            min3_plan_s=timing[level]["min3_plan_s"], repeat_geometry_equal=True,
            camcheck_exit=None,
            engaged_link_mm=0 if quality["engaged_link_mm"] == 0 else None,
            wrong_direction_mm=0 if quality["wrong_direction_mm"] == 0 else None,
            rapid_collisions=len(posted["baseline_level_stock"][level]["rapid_collisions"]),
            entry_violations=0 if posted["baseline_entry_violations"] == 0 else None,
            omitted_cuts=int(nc["missing_cuts"]), omitted_entries=int(nc["missing_entries"]),
            input_cuts=sources, mapped_sources=None, posted_sources=decoded,
            posted_coverage_pct=100 * decoded / sources if sources else (100.0 if empty_scope else None),
            decoded_cut_ranges_missing=int(nc["missing_cuts"]), exact_sources_missing=None,
            decoded_fed_aliases=None, decoded_fed_aliases_missing=None,
            decoded_endpoint_error_mm=float(nc["maximum_endpoint_error_mm"]),
            strict_posted_pass=nc["native_coverage_pass"].lower() == "true",
            empty_scope=empty_scope,
            posted_level_present=posted["baseline_level_stock"][level]["level_present"],
            posted_floor_cut=posted["baseline_level_stock"][level]["floor_cut"],
            kernel_floor_cut=posted["baseline_level_stock"][level]["floor_cut"],
        ))
    operation = operation_row("kernel", args.sample, rows, posted, None, kernel=True)
    operation.update(min3_plan_s=timing[rows[0]["level"]]["min3_operation_plan_s"],
                     min3_cli_s=None,
                     level_zero_fails=sum(any(row[key] for key in GATES) for row in rows),
                     strict_fail_levels=sum(not row["strict_posted_pass"] for row in rows))
    return rows, operation


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("binary", "camcheck", "trace-camcheck", "scratch"):
        parser.add_argument(f"--{option}", type=lambda value: Path(value).resolve(), required=True)
    parser.add_argument("--kernel-timing", type=Path)
    parser.add_argument("--kernel-coverage", type=Path)
    parser.add_argument("--arm", choices=("tracker", "wavefront"), required=True)
    parser.add_argument("--sample", choices=SAMPLES, required=True)
    parser.add_argument("--repeats", type=int, nargs=3, default=(1, 2, 3))
    parser.add_argument("stage", choices=("plan", "replay", "report"))
    args = parser.parse_args()
    directory = args.scratch / args.arm / args.sample
    directory.mkdir(parents=True, exist_ok=True)
    source = ROOT / "target/s5" / args.sample
    levels = source_levels(source)
    audit = load_module("audit", ROOT / "cam/spikes/s5-front/tests/post_coverage/audit.py")
    if args.stage == "plan":
        plan(args, source, directory)
    elif args.stage == "replay":
        replay(args, audit, source, directory, levels)
    else:
        rows, causes, operation = candidate_rows(args, audit, source, directory, levels)
        save_csv(directory / "levels.csv", rows)
        if causes:
            save_csv(directory / "causes.csv", causes)
        save_csv(directory / "operation.csv", [operation])
        if args.kernel_timing and args.kernel_coverage:
            kernel, kernel_op = kernel_rows(args, source, directory)
            save_csv(directory / "kernel-levels.csv", kernel)
            save_csv(directory / "kernel-operation.csv", [kernel_op])


if __name__ == "__main__":
    main()
