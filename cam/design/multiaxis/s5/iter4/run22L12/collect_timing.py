#!/usr/bin/env python3
"""Validate timing paths and collect operation, level and host-load ledgers."""
from collections import Counter
import csv
import json
from pathlib import Path
from statistics import fmean

from collect_approaches import ARCHIVED_PATHS, OUTPUT, SCRATCH, compare_plan, load_csv, write_csv
from measure_plan_time import SAMPLES

REPEATS = range(1, 4)


def read(path):
    return json.loads(path.read_text())


def main():
    runs, levels, host_load, costs, operations = [], [], [], [], []
    quality = {(row["sample"], int(row["level"])): row
               for row in load_csv(OUTPUT.parent / "run22L10/whole-levels.csv")
               if row["arm"] == "tracker-on"}
    for sample, count in SAMPLES.items():
        directories = {trial: SCRATCH / "timing" / sample / str(trial) for trial in REPEATS}
        receipts = {trial: read(directory / "receipt.json") for trial, directory in directories.items()}
        fastest_kernel = min(REPEATS, key=lambda trial: receipts[trial]["kernel"]["plan_s"])
        fastest_tracker = min(REPEATS, key=lambda trial: receipts[trial]["planner"]["plan_s"])
        minimum_tracker = receipts[fastest_tracker]["planner"]["plan_s"]
        minimum_kernel = receipts[fastest_kernel]["kernel"]["plan_s"]
        for trial, directory in directories.items():
            receipt = receipts[trial]
            runs.append(dict(sample=sample, trial=trial,
                             **{f"{phase}_{key}": value for phase in ("kernel", "planner")
                                for key, value in receipt[phase].items()}))
            for phase in ("kernel", "planner"):
                with (directory / f"{phase}.host.csv").open(newline="") as stream:
                    host_load.extend(dict(sample=sample, trial=trial, phase=phase, **row)
                                     for row in csv.DictReader(stream))
            for level in range(count):
                name = f"level-{level}-after.json"
                path = directory / "plan" / name
                compare_plan(path, ARCHIVED_PATHS / sample / name)
                plan = read(path)
                regional, wall = (plan["wavefront"] or {}).get("fallback_cpu_s", [0.0, 0.0])
                sections = Counter(notice["kind"] for notice in plan["fallbacks"])
                baseline = quality[(sample, level)]
                levels.append(dict(sample=sample, trial=trial, level=level,
                                   plan_s=plan["plan_wall_ms"] / 1000,
                                   discarded_s=plan["discarded_plan_ms"] / 1000,
                                   regional_fallback_cpu_s=regional, wall_finisher_cpu_s=wall,
                                   regional_switches=sections["tracker_region_fallback"],
                                   wall_finisher_calls=sections["tracker_wall_fallback"],
                                   residue_mm2=baseline["reachable_residue_mm2"],
                                   slivers=baseline["slivers"],
                                   wall_excess_mm=baseline["wall_over_tolerance_mm"]))
                if trial == fastest_tracker:
                    for name, value in plan["stage_ms"].items():
                        costs.append(dict(sample=sample, level=level, scope="planning", stage=name,
                                          elapsed_s=value / 1000))
                    for name, value in (plan["link_checks"] or {}).items():
                        if name.endswith("_ms"):
                            costs.append(dict(sample=sample, level=level, scope="posting", stage=name,
                                              elapsed_s=value / 1000))
        best = [row for row in levels if row["sample"] == sample and row["trial"] == fastest_tracker]
        loads = [row for row in host_load if row["sample"] == sample]
        operations.append(dict(sample=sample, planner_trial=fastest_tracker, kernel_trial=fastest_kernel,
                               min_plan_s=minimum_tracker, min_kernel_s=minimum_kernel,
                               planner_over_kernel=minimum_tracker / minimum_kernel,
                               regional_fallback_cpu_s=sum(row["regional_fallback_cpu_s"] for row in best),
                               wall_finisher_cpu_s=sum(row["wall_finisher_cpu_s"] for row in best),
                               min_load_1m=min(float(row["load_1m"]) for row in loads),
                               max_load_1m=max(float(row["load_1m"]) for row in loads),
                               mean_busy_cores=fmean(float(row["busy_cores"])
                                                     for row in loads if row["busy_cores"])))
    for name, rows in (("plan-runs.csv", runs), ("plan-levels.csv", levels),
                       ("plan-operations.csv", operations), ("plan-host-load.csv", host_load),
                       ("plan-stage-costs.csv", costs)):
        write_csv(name, rows)


if __name__ == "__main__":
    main()
