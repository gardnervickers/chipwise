#!/usr/bin/env python3
"""Replay the winning tracker candidate and frozen planner with production posting."""
import argparse
import csv
import json
import os
from pathlib import Path
import shutil
import subprocess

SAMPLES = {"bracket": 6, "mold": 11}


def read(path):
    return json.loads(path.read_text())


def link(original, path):
    if path.is_symlink():
        path.unlink()
    path.symlink_to(original.resolve(strict=True))


def command(args, path, **flags):
    env = {k: v for k, v in os.environ.items() if not k.startswith("S5_")}
    env.update(CARGO_BUILD_JOBS="8", RUST_TEST_THREADS="8", RAYON_NUM_THREADS="4", **flags)
    with path.open("wb") as output:
        return subprocess.run(args, env=env, stdout=output, stderr=subprocess.STDOUT,
                              timeout=300).returncode


def rows(args):
    for sample, last in SAMPLES.items():
        source = Path("target/s5") / sample
        summary = read(source / "summary.json")
        summary["radial_allowance_mm"] = 0.30
        baseline = [args.current / f"run-{i}" / sample for i in (1, 2, 3)]
        candidate = [args.comparison / "plans/auto" / sample / str(i) for i in (1, 2, 3)]
        for method, repeats in (("current", baseline), ("auto", candidate)):
            scope = args.scratch / sample / method
            operation = scope / "operation"
            operation.mkdir(parents=True, exist_ok=True)
            for dump in sorted(source.glob("level-*.json")):
                level = int(dump.stem.split("-")[-1])
                after = operation / f"level-{level}-after.json"
                if method == "current" or level <= last:
                    link(repeats[0] / after.name, after)
                else:
                    after.write_text(json.dumps({"after_path": [],
                                                "swept_link_certificate_required": True}))
            receipt = operation / "after-camcheck.json"
            status_file = operation / "exit-status"
            if receipt.is_file() and status_file.is_file():
                status = int(status_file.read_text())
            else:
                receipt.unlink(missing_ok=True)
                status = command([args.camcheck, "s5_after_camcheck", "--ignored", "--nocapture"],
                                 operation / "posted.log",
                                 S5_SAMPLE=sample, S5_AFTER_DIR=str(operation),
                                 S5_AFTER_CAMCHECK=str(receipt))
                status_file.write_text(f"{status}\n")
            posted = read(receipt)
            print(f"{sample} {method} camcheck exit {status}", flush=True)
            levels = range(last + 1) if sample == "bracket" else [last]
            for level in levels:
                name = f"level-{level}"
                replay_input = args.scratch / sample / "input" / name
                replay_input.mkdir(parents=True, exist_ok=True)
                link(source / f"{name}.json", replay_input / f"{name}.json")
                (replay_input / "summary.json").write_text(json.dumps(summary))
                replay = scope / name
                replay.mkdir(exist_ok=True)
                link(operation / f"{name}-after.json", replay / f"{name}-after.json")
                link(receipt, replay / receipt.name)
                compare_status = command(
                    [args.binary, "compare", replay_input, replay, "--levels", str(level)],
                    replay / "compare.log", S5_SLIVER_GATES="1")
                if compare_status:
                    raise RuntimeError(f"{sample} {method} L{level} compare exit {compare_status}")
                measured = read(replay / "metrics.json")["levels"][0]
                computations = [(method, measured["after"])]
                if method == "current":
                    computations.append(("kernel", measured["before"]))
                if method == "auto" and sample == "bracket" and level in (0, 3):
                    shutil.copyfile(replay / f"machinist-{name}.png",
                                    args.output / f"bracket-l{level}.png")
                for arm, metric in computations:
                    residue = metric["reachable_residue_mm2"]
                    gate = metric["sliver_gate"]
                    reach = gate["initial_reachable_mm2"]
                    stock = "baseline_level_stock" if arm == "kernel" else "level_stock"
                    cycle = metric["posted"]["cycle"]
                    wall = metric["wall_skin"]
                    if arm == "kernel":
                        frozen = read(source / f"{name}.json")["before_path"]
                        timed = [read(args.kernel / sample / str(i) / "s5" / sample / f"{name}.json")
                                 for i in (1, 2, 3)]
                        if any(run["before_path"] != frozen or run["kernel_threads"] != 4 for run in timed):
                            raise RuntimeError(f"{sample} L{level} kernel geometry differs")
                        times = [run["kernel_level_ms"] for run in timed]
                    else:
                        plans = [read(run / f"{name}-after.json") for run in repeats]
                        if any(run["after_path"] != plans[0]["after_path"] for run in plans):
                            raise RuntimeError(f"{sample} {method} L{level} motion differs across runs")
                        times = [run["plan_wall_ms"] for run in plans]
                    yield {
                        "sample": sample, "level": level, "planner": arm,
                        "coverage_pct": 100 * (1 - residue / reach) if reach else 100,
                        "reachable_residue_mm2": residue,
                        "slivers": gate["final_slivers"]["count"],
                        "sliver_mm2": gate["final_slivers"]["area_mm2"],
                        "cleanup_passes": gate["cleanup"]["count"],
                        "wall_over_tolerance_mm": wall["over_tolerance_mm"],
                        "wall_peak_excess_mm": wall["excess_max_mm"],
                        "light_cut_pct": 100 * metric["under_half_aim_fraction"],
                        "exact_stop_cut_s": cycle["cutting_s"],
                        "exact_stop_noncut_s": cycle["fed_links_s"] + cycle["rapid_s"],
                        "exact_stop_entry_s": cycle["entry_s"], "exact_stop_other_s": cycle["other_s"],
                        "blended_cut_s": metric["cut_s"],
                        "blended_noncut_s": metric["link_s"] + metric["rapid_s"],
                        "blended_entry_s": metric["est_entry_s"],
                        "plan_s": min(times) / 1000,
                        "camcheck_exit": status,
                        "omitted_cut_chords": posted["omitted_cut_chords"][level] if arm != "kernel" else 0,
                        "omitted_entry_chords": posted["omitted_entry_chords"][level] if arm != "kernel" else 0,
                        "rapid_collisions": len(posted[stock][level]["rapid_collisions"]),
                        "wrong_direction_mm": metric["posted"].get("contact", {}).get("wrong_direction_mm"),
                        "engaged_link_mm": metric["posted"].get("contact", {}).get("engaged_link_mm"),
                        "operation_entry_violations": posted["entry_violations"] if arm != "kernel" else None,
                    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("binary", "comparison", "scratch", "output"):
        parser.add_argument(f"--{option}", type=Path, required=True)
    parser.add_argument("--current", type=Path, default=Path("/tmp/s5-run21p/bitmap-combined"))
    parser.add_argument("--kernel", type=Path, default=Path("/tmp/s5-run22s/kernel-four-workers"))
    parser.add_argument("--camcheck", type=Path,
                        default=Path("/tmp/s5-run20u/review/release/deps/chipwise_cam"))
    args = parser.parse_args()
    args.scratch = args.scratch.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    with (args.output / "production-matrix.csv").open("w") as output:
        for index, row in enumerate(rows(args)):
            if index == 0:
                writer = csv.DictWriter(output, fieldnames=list(row), lineterminator="\n")
                writer.writeheader()
            writer.writerow(row)
            output.flush()


if __name__ == "__main__":
    main()
