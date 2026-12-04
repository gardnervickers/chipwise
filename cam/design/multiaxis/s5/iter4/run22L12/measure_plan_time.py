#!/usr/bin/env python3
"""Run four-worker reference and tracker planner timing serially on this host."""
import argparse
import csv
from datetime import datetime, timezone
import json
import math
import os
from pathlib import Path
import resource
import subprocess
import time

ROOT = Path.cwd()
SCRATCH = Path("/tmp/s5-run22L12")
STATUS = ROOT.parent / "s5-logs/run22L12.status"
KERNEL = Path("/tmp/s5-run22s/kernel-ref-target/release/deps/chipwise_cam-00808fe9f119f2fc")
BINARY = SCRATCH / "target/release/s5"
SAMPLES = {"bracket": 7, "mold": 18, "manifold": 12}
TIMING_KEYS = {"kernel_level_ms", "kernel_threads", "kernel_total_ms", "plan_wall_ms", "section_wall_ms"}
WORKERS = {"CARGO_BUILD_JOBS": "8", "RUST_TEST_THREADS": "8", "RAYON_NUM_THREADS": "4"}
TICKS = os.sysconf("SC_CLK_TCK")


def note(message):
    line = f"PROGRESS {datetime.now(timezone.utc).isoformat(timespec='seconds')} {message}"
    with STATUS.open("a") as stream:
        print(line, file=stream)
    print(line, flush=True)


def host():
    with Path("/proc/stat").open() as stream:
        fields = [int(field) for field in stream.readline().split()[1:9]]
    with Path("/proc/loadavg").open() as stream:
        raw = stream.read().split()
    return time.monotonic(), sum(fields) - fields[3] - fields[4], list(map(float, raw[:3]))


def measured(command, env, output):
    data = []
    start_cpu = resource.getrusage(resource.RUSAGE_CHILDREN)
    start, previous_tick, load = host()
    data.append((0, *load, None))
    previous_t = start
    with output.open("w") as log, subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT) as job:
        deadline = start + 2700
        while True:
            try:
                job.wait(timeout=5)
            except subprocess.TimeoutExpired:
                if time.monotonic() >= deadline:
                    job.kill()
                    job.wait()
                    raise TimeoutError(f"timed out: {output}")
            current_t, current_tick, load = host()
            busy = (current_tick - previous_tick) / (current_t - previous_t) / TICKS
            data.append((current_t - start, *load, busy))
            previous_t, previous_tick = current_t, current_tick
            if job.returncode is not None:
                if job.returncode != 0:
                    raise RuntimeError(f"failed ({job.returncode}): {output}")
                break
    end_cpu = resource.getrusage(resource.RUSAGE_CHILDREN)
    with output.with_suffix(".host.csv").open("w") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(("elapsed_s", "load_1m", "load_5m", "load_15m", "busy_cores"))
        writer.writerows(data)
    return {
        "elapsed_s": data[-1][0],
        "cpu_s": (end_cpu.ru_utime + end_cpu.ru_stime) - (start_cpu.ru_utime + start_cpu.ru_stime),
        "minimum_load_1m": min(row[1] for row in data),
        "maximum_load_1m": max(row[1] for row in data),
    }


def read(path):
    return json.loads(path.read_text())


def geometry(document, keys):
    return {key: value for key, value in document.items() if key not in keys}


def run_one(sample, trial):
    frozen = ROOT / "target/s5" / sample
    output = SCRATCH / "timing" / sample / str(trial)
    output.mkdir(parents=True, exist_ok=True)
    receipt = output / "receipt.json"
    if receipt.is_file():
        return
    clean_env = {key: value for key, value in os.environ.items() if not key.startswith("S5_")}
    kernel_env = dict(clean_env, **WORKERS, CARGO_TARGET_DIR=str(output / "kernel"), S5_SAMPLE=sample)
    note(f"Timing the reference kernel on {sample}, repeat {trial}")
    kernel = measured([KERNEL, "s5_section_dump", "--ignored", "--nocapture"], kernel_env, output / "kernel.log")
    kernel_data = output / "kernel/s5" / sample
    reference_summary = read(frozen / "summary.json")
    summary = read(kernel_data / "summary.json")
    summary_keys = TIMING_KEYS | {"kernel_section_call_windows", "levels"}
    if (summary["kernel_threads"], summary["kernel_profile"]) != (4, "release"):
        raise ValueError(f"{sample}: expected four-worker release")
    if geometry(summary, summary_keys) != geometry(reference_summary, summary_keys):
        raise ValueError(f"{sample}: summary geometry changed")
    for level in range(SAMPLES[sample]):
        name = f"level-{level}.json"
        if geometry(read(kernel_data / name), TIMING_KEYS) != geometry(read(frozen / name), TIMING_KEYS):
            raise ValueError(f"{sample} L{level}: reference geometry changed")
    kernel["plan_s"] = summary["kernel_total_ms"] / 1000

    planner_env = dict(clean_env, **WORKERS, S5_LEVEL_TRACK="1", S5_LEVEL_FAMILY="auto",
                       S5_LEVEL_BRIDGES="1", S5_LINK_CHOICE="1", S5_TRACE_CUT_COVERAGE="1",
                       S5_MEASURE_FALLBACK_CPU="1", S5_POST_MODEL=str(frozen / "posted-model.json"))
    note(f"Timing merged tracker Auto and link choice on {sample}, repeat {trial}")
    planner = measured([BINARY, "plan", frozen, output / "plan", "--fronts", "wavefront"],
                       planner_env, output / "planner.log")
    plan = [read(output / "plan" / f"level-{number}-after.json") for number in range(SAMPLES[sample])]
    planner["plan_s"] = math.fsum(level["plan_wall_ms"] / 1000 for level in plan)
    planner["plan_threads"] = sorted({level["plan_threads"] for level in plan})
    receipt.write_text(json.dumps({"sample": sample, "trial": trial, "kernel": kernel, "planner": planner}, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()
    for repeat in range(1, args.repeats + 1):
        for sample in SAMPLES:
            run_one(sample, repeat)


if __name__ == "__main__":
    main()
