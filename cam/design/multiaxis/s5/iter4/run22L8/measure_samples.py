#!/usr/bin/env python3
"""Plan three times, post in production, and audit chronological section replay."""
import argparse
import csv
import importlib.util
import json
import os
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[5]
SAMPLES = {"bracket": list(range(7)), "mold": [11]}


def load_module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def command(argv, log, **flags):
    env = {key: value for key, value in os.environ.items() if not key.startswith("S5_")}
    env.update(CARGO_BUILD_JOBS="8", RUST_TEST_THREADS="8", RAYON_NUM_THREADS="4", **flags)
    with log.open("wb") as output:
        result = subprocess.run(
            argv, cwd=ROOT, env=env, stdout=output, stderr=subprocess.STDOUT, timeout=900
        )
    print(f"{log} exit={result.returncode}", flush=True)
    return result.returncode


def link_into(path, directory):
    link = directory / path.name
    if not link.exists():
        link.symlink_to(path.resolve(strict=True))


def plan(args, source, sample, directory):
    prefix = directory / "prefix"
    prefix.mkdir(exist_ok=True)
    for level in range(SAMPLES[sample][-1] + 1):
        link_into(source / f"level-{level}.json", prefix)
    repeats = []
    for repeat in range(1, 4):
        output = directory / f"plan-{repeat}"
        output.mkdir(exist_ok=True)
        marker = output / "complete"
        if not marker.is_file():
            log = output / "plan.log"
            status = command(
                [args.binary, "plan", prefix, output, "--fronts", "wavefront"],
                log, S5_LEVEL_TRACK="1", S5_LEVEL_FAMILY=args.family,
                S5_LEVEL_BRIDGES="1", S5_TRACE_CUT_COVERAGE="1",
                S5_POST_MODEL=str(source / "posted-model.json"),
            )
            if status:
                raise RuntimeError(f"Planning failed at {log}")
            marker.touch()
        repeats.append(output)
    return repeats


def post(args, audit, source, sample, directory, output, levels):
    for dump in source.glob("level-*.json"):
        level = int(dump.stem.split("-")[-1])
        if level > levels[-1]:
            (output / f"level-{level}-after.json").write_text(
                json.dumps({"after_path": [], "swept_link_certificate_required": True})
            )
    receipt = output / "after-camcheck.json"
    log = directory / "camcheck.log"
    exit_file = directory / "camcheck.exit"
    common = dict(S5_SAMPLE=sample, S5_AFTER_DIR=str(output))
    argv = ["s5_after_camcheck", "--ignored", "--nocapture"]
    if receipt.exists() and exit_file.exists():
        status = int(exit_file.read_text())
    else:
        status = command([args.camcheck, *argv], log, **common, S5_AFTER_CAMCHECK=str(receipt))
        if not receipt.is_file():
            raise RuntimeError(f"Production camcheck supplied no receipt. See {log}")
        exit_file.write_text(f"{status}\n")
    posted = audit.read(receipt)
    inputs = {level: (audit.read(path), audit.artifact_coverage(path))
              for level in levels if (path := output / f"level-{level}-after.json")}
    missing_fed = {}
    if any(coverage["certified_removal_free_posted_chords"] for _, coverage in inputs.values()):
        decoded = directory / "posted.tsv"
        traced = directory / "decoded-receipt.json"
        if not (decoded.is_file() and traced.is_file()):
            command([args.trace_camcheck, *argv], directory / "decode.log", **common,
                    S5_AFTER_CAMCHECK=str(traced), S5_TIMED_FED_TRACE=str(decoded))
        if audit.read(traced) != posted:
            raise ValueError(f"{sample} production and instrumented receipts differ")
        missing_fed = audit.sample_demotions(decoded, inputs)
    return receipt, posted, inputs, missing_fed, status


def choices_for(doc, sample, level):
    tracker = (doc.get("wavefront") or {}).get("level_track")
    if not tracker:
        return
    emitted = tracker["emitted_chords"]
    samples = tracker["cheap_load_samples"]
    for attempt, entry in enumerate(tracker.get("family_decisions", []), 1):
        index = entry["pass_log_index"]
        log = tracker["pass_log"][index] if index is not None else {}
        yield {
            "sample": sample, "level": level, "attempt": attempt,
            "region_x_mm": entry["seed"][0], "region_y_mm": entry["seed"][1],
            "region_sites": entry["sites"], "chosen_family": entry["family"],
            "outcome": entry["outcome"], "pass": index + 1 if index is not None else None,
            "pass_end": log.get("end"), "pass_removes": log.get("removed"),
            "lookahead": log.get("lookahead"),
            **{f"{family}_{key}": value
               for family in ("wall", "poisson") for key, value in entry[family].items()},
            "level_cheap_samples": samples, "level_emitted_chords": emitted,
            "level_cheap_samples_per_chord": samples / emitted if emitted else None,
        }


def measure(args, audit, pass_ledger, sample, choices):
    directory = args.scratch / args.arm / sample
    directory.mkdir(parents=True, exist_ok=True)
    source = ROOT / "target/s5" / sample
    levels = SAMPLES[sample]
    repeats = plan(args, source, sample, directory)
    receipt, posted, inputs, missing_fed, camcheck_exit = post(
        args, audit, source, sample, directory, repeats[0], levels
    )

    scope = directory / "replay-input"
    replay = directory / "replay"
    scope.mkdir(exist_ok=True)
    replay.mkdir(exist_ok=True)
    link_into(source / "summary.json", scope)
    for level in levels:
        link_into(source / f"level-{level}.json", scope)
        link_into(repeats[0] / f"level-{level}-after.json", replay)
    link_into(receipt, replay)
    replay_log = replay / "replay.log"
    metrics_path = replay / "metrics.json"
    if not (replay / "complete").exists():
        status = command([args.replay, "compare", scope, replay], replay_log, S5_SLIVER_GATES="1")
        if status:
            raise RuntimeError(f"Evaluation failed at {replay_log}")
        (replay / "complete").touch()
    metrics = {row["level"]: row["after"] for row in audit.read(metrics_path)["levels"]}
    for level in levels:
        doc, coverage = inputs[level]
        if args.choices:
            choices.extend(choices_for(doc, sample, level))
        timings = [doc, *(audit.read(path / f"level-{level}-after.json") for path in repeats[1:])]
        if any(doc[key] != run[key] for run in timings[1:]
               for key in ("after_path", "pass_tags", "lead_tags", "gaps")):
            raise ValueError(f"{sample} L{level} paths or metadata differ across repeats")
        metric = metrics[level]
        sliver = metric["sliver_gate"]
        wall = metric["wall_skin"]
        cycle = metric["posted"]["cycle"]
        contact = metric["posted"]["contact"]
        passes = metric["orderliness"]["passes"]
        removed = pass_ledger.removed_cells(replay_log, level)
        removing = [p for p in passes if any(
            removed.get(i, 0) for i in range(p["first_chord"], p["last_chord"] + 1)
        )]
        diameter = 2 * audit.read(source / f"level-{level}.json")["tool_radius"]
        nc = audit.nc_sample_coverage(posted, level, coverage)
        residue = metric["reachable_residue_mm2"]
        initial = sliver["initial_reachable_mm2"]
        failures = dict(
            missing_exact_sources=len(coverage["missing_source_cut_chords"]),
            missing_nc_ranges=len(nc["missing_exported_chords_in_nc"]),
            missing_fed_aliases=sum(i == level for i, _ in missing_fed),
            omitted_cuts=coverage["planner_omissions"],
            omitted_entries=posted["omitted_entry_chords"][level],
            rapid_collisions=len(posted["level_stock"][level]["rapid_collisions"]),
            entry_violations=posted["entry_violations"],
            engaged_link_mm=contact["engaged_link_mm"],
            wrong_direction_mm=contact["wrong_direction_mm"],
        )
        short = sum(0 < p["cutting_mm"] < 3 * diameter for p in removing)
        pct = 100 * (1 - residue / initial) if initial else 100
        strict = bool(coverage["matched_source_cut_chords"]) and not any(failures.values())
        print(f"{sample} L{level} {short} removing shorts, {pct:.6f}% coverage, strict={strict}", flush=True)
        yield dict(
            arm=args.arm, family=args.family, sample=sample, level=level,
            coverage_pct=pct, reachable_residue_mm2=residue, slivers=sliver["final_slivers"]["count"],
            sliver_mm2=sliver["final_slivers"]["area_mm2"], cleanup_passes=sliver["cleanup"]["count"],
            wall_over_tolerance_mm=wall["over_tolerance_mm"], wall_peak_excess_mm=wall["excess_max_mm"],
            evaluated_passes=len(passes), removing_passes=len(removing), short_removing=short,
            light_cut_pct=100 * metric["under_half_aim_fraction"],
            exact_cut_s=cycle["cutting_s"], exact_noncut_s=cycle["fed_links_s"] + cycle["rapid_s"],
            exact_entry_s=cycle["entry_s"], blended_cut_s=metric["cut_s"],
            blended_noncut_s=metric["link_s"] + metric["rapid_s"],
            min3_plan_s=min(run["plan_wall_ms"] for run in timings) / 1000,
            lifts=len(doc["link_checks"]["lifts"]),
            exact_cut_sources=coverage["matched_source_cut_chords"],
            decoded_fed_aliases=len(coverage["certified_removal_free_posted_chords"]) - failures["missing_fed_aliases"],
            max_decoded_endpoint_error_mm=nc["maximum_decoded_endpoint_error_mm"],
            camcheck_exit=camcheck_exit, strict_posted_pass=strict, **failures,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("binary", "replay", "camcheck", "trace-camcheck", "scratch", "output"):
        parser.add_argument(f"--{option}", type=lambda path: Path(path).resolve(), required=True)
    parser.add_argument("--arm", required=True)
    parser.add_argument("--family", choices=("auto", "rate", "wall", "poisson"), required=True)
    parser.add_argument("--sample", choices=SAMPLES, action="append")
    parser.add_argument("--choices", type=Path, help="Export per-pass decisions from the rate arm")
    args = parser.parse_args()
    audit = load_module("audit", ROOT / "cam/spikes/s5-front/tests/post_coverage/audit.py")
    ledger = load_module("pass_ledger", HERE.parent / "run22L7/pass_ledger.py")
    choices = []
    writer = None
    with args.output.open("w", newline="") as stream:
        for sample in args.sample or SAMPLES:
            for row in measure(args, audit, ledger, sample, choices):
                if writer is None:
                    writer = csv.DictWriter(stream, fieldnames=row, lineterminator="\n")
                    writer.writeheader()
                writer.writerow(row)
                stream.flush()
    if args.choices and choices:
        with args.choices.open("w", newline="") as stream:
            writer = csv.DictWriter(stream, fieldnames=choices[0], lineterminator="\n")
            writer.writeheader()
            writer.writerows(choices)


if __name__ == "__main__":
    main()
