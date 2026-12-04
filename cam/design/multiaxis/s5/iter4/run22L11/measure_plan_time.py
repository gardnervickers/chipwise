#!/usr/bin/env python3
"""Measure uninstrumented S5 operations serially and sample Manifold separately."""

import argparse
from collections import Counter
import csv
from datetime import datetime, timezone
import fcntl
import json
import math
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import time

SAMPLES = ("bracket", "mold", "manifold")
GEOMETRY = ("after_path", "pass_tags", "lead_tags", "gaps", "incoming",
            "link_tags", "fallbacks")
REPEATS = 3
LOAD_INTERVAL = 5
PERIOD_NS = 2_000_000
PERF_EVENT = "task-clock:u"
LEAF_LINE = re.compile(
    r"^.*?\s+(\d+)\.(\d{9}):\s+(\d+)\s+task-clock:u:\s+"
    r"[\da-f]+\s+(.+?)(?:\s+\([^()]*\))?\s*$"
)
LOST_EVENT = re.compile(r"\b(?:LOST|PERF_RECORD_LOST(?:_SAMPLES)?)\b")
LEAF_GROUPS = (
    ("Residual-stock enumeration within a box", r"plan::material::Material>?::residue_in_box\b"),
    ("Residual-stock cell enumeration", r"plan::material::Material>?::residue_cells"),
    ("Planar stock occupancy lookups", r"plan::material::Material>?::occupied\b"),
    ("Planar raster stock stamping",
     r"plan::material::Material>?::stamp(?:_with|_disc)?\b|eval::grid::Mask>?::stamp\b"),
    ("Scheduled-stock point clearance lookups", r"clearance::ClearedColumns>?::point_clear\b"),
    ("Axial clearance and arrival geometry",
     r"clearance::ClearedColumns>?::(?:classify_axial_access|clear_arrival|cover_axial_slabs)\b"
     r"|clearance::axial_geometry::"),
    ("Euclidean distance", r"^hypot(?:@@|$)"),
    ("Planar segment intersections", r"^s5::plan::field::intersection_parameters\b"),
    ("Wavefront pass clipping", r"^s5::plan::wavefront::passes::clip\b"),
    ("Scalar floor and ceiling rounding", r"^(?:floor|ceil)(?:@@|$)"),
    ("Point and chord geometry containment",
     r"plan::field::Polygon>?::(?:contains|contains_chord|contains_chord_with_tolerance)\b"),
    ("Planar swept-capsule clearance", r"plan::material::Material>?::clear_capsule\b"),
    ("Angular engagement",
     r"eval::(?:refined_engagement_deg|forward_engagement)|>::probe_front\b"),
    ("Swept-stock certificate and replay",
     r"Material>?::try_sweep\b|CutReplay>?::sweep(?:_peak|_world)?\b"),
    ("Per-pass Poisson solve symbol", r"poisson::Grid>?::solve"),
    ("Posted-link verification symbol", r"Planned>?::certify_links"),
)
LEAF_GROUPS = tuple((label, re.compile(pattern)) for label, pattern in LEAF_GROUPS)


def read_json(path):
    return json.loads(path.read_bytes())


def write_json(path, data):
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(data, indent=2, allow_nan=False) + "\n")
    temporary.replace(path)


def write_csv(path, fields, rows):
    temporary = path.with_suffix(".tmp")
    with temporary.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=fields, lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    temporary.replace(path)


def utc_now():
    return datetime.now(timezone.utc).isoformat(timespec="milliseconds")


def environment(source):
    result = {key: value for key, value in os.environ.items() if not key.startswith("S5_")}
    result.update(
        CARGO_BUILD_JOBS="8", RUST_TEST_THREADS="8", RAYON_NUM_THREADS="4",
        S5_LEVEL_TRACK="1", S5_LEVEL_FAMILY="auto", S5_LEVEL_BRIDGES="1",
        S5_LINK_CHOICE="1", S5_TRACE_CUT_COVERAGE="1",
        S5_POST_MODEL=str(source / "posted-model.json"),
    )
    return result


def load_row(phase, started):
    one, five, fifteen, _ = Path("/proc/loadavg").read_text().split(maxsplit=3)
    return {
        "phase": phase, "utc": utc_now(), "elapsed_s": round(time.monotonic() - started, 3),
        "load_1m": float(one), "load_5m": float(five), "load_15m": float(fifteen),
    }


def run_process(command, env, directory, timeout):
    """Keep load samples while the one child runs. Terminate its group on exit."""
    load = []
    fields = ("phase", "utc", "elapsed_s", "load_1m", "load_5m", "load_15m")
    with (directory / "plan.log").open("wb") as stdout, (
        directory / "stderr.log"
    ).open("wb") as stderr, (directory / "load.csv").open("w", newline="", buffering=1) as log:
        writer = csv.DictWriter(log, fieldnames=fields, lineterminator="\n")
        writer.writeheader()

        def sample(phase):
            data = load_row(phase, started)
            load.append(data)
            writer.writerow(data)

        started = time.monotonic()
        start_ns = time.monotonic_ns()
        sample("start")
        with subprocess.Popen(command, env=env, start_new_session=True,
                              stdout=stdout, stderr=stderr) as process:
            try:
                deadline = started + timeout
                while True:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0:
                        raise TimeoutError(f"{directory}: execution exceeded {timeout}s")
                    try:
                        status = process.wait(timeout=min(remaining, LOAD_INTERVAL))
                    except subprocess.TimeoutExpired:
                        sample("during")
                    else:
                        break
            finally:
                if process.poll() is None:
                    os.killpg(process.pid, signal.SIGTERM)
                    try:
                        process.wait(timeout=15)
                    except subprocess.TimeoutExpired:
                        os.killpg(process.pid, signal.SIGKILL)
                        process.wait(timeout=15)
                end_ns = time.monotonic_ns()
                wall = time.monotonic() - started
                sample("end")
        if status:
            raise RuntimeError(f"{directory}: execution failed with status {status}")
    return wall, start_ns, end_ns, load


def validate_plan(source, plan, reference, log):
    levels = sorted(int(path.stem.rsplit("-", 1)[1]) for path in source.glob("level-*.json"))
    if not levels or levels != list(range(len(levels))):
        raise ValueError(f"the source needs a contiguous full operation: {source}")
    completed = [int(level) for level in re.findall(r"^Planned level (\d+)$", log.read_text(), re.M)]
    if completed != levels:
        raise ValueError(f"{plan}: expected {levels}, saw {completed}")
    found = sorted(int(path.stem.split("-")[1]) for path in plan.glob("level-*-after.json"))
    if found != levels:
        raise ValueError(f"{plan}: expected {levels}, found {found}")
    times = []
    threads = set()
    for level in levels:
        name = f"level-{level}-after.json"
        doc, expected = (read_json(path / name) for path in (plan, reference))
        mismatches = [key for key in GEOMETRY if doc.get(key) != expected.get(key)]
        if mismatches:
            raise ValueError(f"{plan}: L{level} differs from 22L10 in {', '.join(mismatches)}")
        millis = doc["plan_wall_ms"]
        if not math.isfinite(millis) or millis < 0 or doc["plan_profile"] != "release":
            raise ValueError(f"{plan}: invalid L{level} release timing")
        times.append(millis / 1000)
        threads.add(doc["plan_threads"])
    return times, sorted(threads)


def collect(args, sample, repeat=None):
    profile = repeat is None
    source = args.source / sample
    reference = args.reference / sample / "plan-1"
    directory = args.out / sample / (f"plan-{repeat}" if repeat is not None else "perf")
    plan = directory / "plan"
    command = [str(args.binary), "plan", str(source), str(plan), "--fronts", "wavefront"]
    if profile:
        command = [
            "perf", "record", "-e", PERF_EVENT, "-c", str(PERIOD_NS), "--clockid", "mono",
            "--call-graph", "dwarf,8192", "--no-buildid-cache",
            "--mmap-pages", str(args.perf_mmap_pages),
            "-o", str(directory / "perf.data"), "--", *command,
        ]
    if (directory / "complete.json").exists():
        receipt = read_json(directory / "complete.json")
        if command != receipt["command"] or str(reference) != receipt["reference"]:
            raise ValueError(f"{directory}: use a fresh output for changed inputs")
        print(f"{utc_now()} retained complete {sample} {repeat or 'perf'}", flush=True)
        return receipt
    if directory.exists():
        retained = directory.with_name(f"{directory.name}-incomplete-{time.time_ns()}")
        directory.rename(retained)
    directory.mkdir(parents=True)
    print(f"{utc_now()} started {sample} {repeat or 'perf'}", flush=True)
    wall, start_ns, end_ns, load = run_process(
        command, environment(source), directory, args.perf_timeout if profile else args.timeout
    )
    times, threads = validate_plan(source, plan, reference, directory / "plan.log")
    receipt = {
        "sample": sample, "repeat": repeat, "command": command, "reference": str(reference),
        "levels_equal": len(times), "level_plan_s": times, "planner_threads": threads,
        "plan_s": math.fsum(times), "cli_wall_s": wall, "start_ns": start_ns, "end_ns": end_ns,
        "load": load,
    }
    write_json(directory / "complete.json", receipt)
    print(f"{utc_now()} finished {sample} {repeat or 'perf'} "
          f"plan {receipt['plan_s']:.3f}s, CLI {wall:.3f}s", flush=True)
    return receipt


def summarize_timings(out, receipts):
    run_rows = []
    level_rows = []
    load_rows = []
    for receipt in receipts:
        sample, repeat = (receipt[key] for key in ("sample", "repeat"))
        scope = {"sample": sample, "repeat": repeat if repeat is not None else "perf"}
        load = receipt["load"]
        run_rows.append({
            **scope, "plan_s": round(receipt["plan_s"], 6),
            "cli_wall_s": round(receipt["cli_wall_s"], 6),
            "levels_equal": receipt["levels_equal"],
            "planner_threads": " ".join(str(t) for t in receipt["planner_threads"]),
            "load_samples": len(load),
            "load_1m_start": load[0]["load_1m"], "load_1m_end": load[-1]["load_1m"],
            "load_1m_peak": max(row["load_1m"] for row in load),
        })
        level_rows.extend({**scope, "level": level, "plan_s": round(seconds, 6)}
                          for level, seconds in enumerate(receipt["level_plan_s"]))
        load_rows.extend({**scope, **entry} for entry in load)
    operation_rows = []
    for sample in SAMPLES:
        timings = [row for row in run_rows if row["sample"] == sample and row["repeat"] != "perf"]
        if len(timings) == REPEATS:
            best = min(timings, key=lambda row: row["plan_s"])
            fastest_cli = min(timings, key=lambda row: row["cli_wall_s"])
            operation_rows.append({
                "sample": sample, "repeats": REPEATS, "min3_plan_s": best["plan_s"],
                "min3_plan_repeat": best["repeat"], "min3_cli_s": fastest_cli["cli_wall_s"],
                "min3_cli_repeat": fastest_cli["repeat"],
            })
    for file, rows in [
        ("plan-runs.csv", run_rows), ("plan-levels.csv", level_rows),
        ("plan-host-load.csv", load_rows), ("plan-operations.csv", operation_rows),
    ]:
        if rows:
            write_csv(out / file, list(rows[0]), rows)


def leaf_group(symbol):
    if symbol.startswith("[unknown]"):
        return "Unresolved leaf"
    return next((label for label, pattern in LEAF_GROUPS if pattern.search(symbol)),
                "Other named leaf operations")


def summarize_perf(out, receipt):
    directory = out / "manifold" / "perf"
    direct = directory / "cpu-sampled-ips.txt"
    with direct.open("wb") as stdout, (directory / "perf-script.stderr.log").open("wb") as stderr:
        subprocess.run([
            "perf", "script", "-G", "-i", str(directory / "perf.data"), "--ns",
            "--show-lost-events", "-F", "comm,pid,tid,time,event,period,ip,sym,dso",
        ], stdout=stdout, stderr=stderr, timeout=420, check=True)
    counts = Counter()
    periods = Counter()
    lost_records = []
    with direct.open() as stream:
        for line in stream:
            if LOST_EVENT.search(line):
                lost_records.append(line.strip())
            if "task-clock:u:" not in line:
                continue
            match = LEAF_LINE.fullmatch(line.rstrip())
            if match is None:
                raise ValueError(f"cannot decode perf sample: {line.rstrip()}")
            seconds, nanos, period, symbol = match.groups()
            stamp = int(seconds) * 1_000_000_000 + int(nanos)
            if receipt["start_ns"] <= stamp < receipt["end_ns"]:
                counts[symbol] += 1
                periods[symbol] += int(period)
    if not counts:
        raise ValueError(f"{directory}: perf collected no task-clock samples")
    names = sorted(symbol for symbol in counts if symbol.startswith("_R"))
    demangled = subprocess.run(["c++filt", "-i", "-s", "rust"], input="\n".join(names) + "\n",
                               capture_output=True, text=True, check=True, timeout=60)
    decoder = dict(zip(names, demangled.stdout.splitlines(), strict=True)) if names else {}
    group_counts, group_periods = Counter(), Counter()
    total = sum(periods.values())
    symbol_rows = []
    for symbol, period in periods.most_common():
        name = decoder.get(symbol, symbol)
        group = leaf_group(name)
        group_counts[group] += counts[symbol]
        group_periods[group] += period
        symbol_rows.append({
            "cost": group, "leaf_symbol": name, "samples": counts[symbol],
            "observed_cpu_s": round(period / 1e9, 6),
            "share_percent": round(period * 100 / total, 6),
        })
    cost_rows = [{
        "cost": group, "samples": group_counts[group], "observed_cpu_s": round(period / 1e9, 6),
        "share_percent": round(period * 100 / total, 6),
    } for group, period in group_periods.most_common()]
    write_csv(out / "manifold-perf-symbols.csv", list(symbol_rows[0]), symbol_rows)
    write_csv(out / "manifold-perf-costs.csv", list(cost_rows[0]), cost_rows)
    write_json(out / "manifold-perf.json", {
        "sample_count": sum(counts.values()), "observed_cpu_s": total / 1e9,
        "event": PERF_EVENT, "sample_period_ns": PERIOD_NS,
        "profiled_plan_s": receipt["plan_s"], "profiled_cli_wall_s": receipt["cli_wall_s"],
        "plan_levels_equal": receipt["levels_equal"],
        "unresolved_leaf_samples": group_counts["Unresolved leaf"],
        "lost_event_records": lost_records,
        "top_5_named_costs": [row for row in cost_rows
                              if row["cost"] not in ("Unresolved leaf", "Other named leaf operations")][:5],
        "top_5_symbols": symbol_rows[:5],
    })


def stop_on_signal(signum, _frame):
    raise InterruptedError(f"stopped by signal {signum}")


def main():
    signal.signal(signal.SIGTERM, stop_on_signal)
    signal.signal(signal.SIGHUP, stop_on_signal)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("/tmp/s5-run22L10/s5-final"))
    parser.add_argument("--source", type=Path, default=Path("target/s5"))
    parser.add_argument("--reference", type=Path,
                        default=Path("/tmp/s5-run22L10/tracker-on/tracker"))
    parser.add_argument("--out", type=Path, default=Path("/tmp/s5-run22L11/timing"))
    parser.add_argument("--timeout", type=int, default=3000)
    parser.add_argument("--perf-timeout", type=int, default=4200)
    parser.add_argument("--perf-mmap-pages", type=int, default=128)
    args = parser.parse_args()
    for key in ("binary", "source", "reference", "out"):
        setattr(args, key, getattr(args, key).resolve(strict=key != "out"))
    args.out.mkdir(parents=True, exist_ok=True)
    with (args.out.parent / ".s5-timing.lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            parser.error(f"an S5 timing harness is already active in {lock.name}")
        receipts = []
        for sample in SAMPLES:
            for repeat in range(1, REPEATS + 1):
                receipts.append(collect(args, sample, repeat))
                summarize_timings(args.out, receipts)
        profiled = collect(args, "manifold")
        summarize_timings(args.out, [*receipts, profiled])
        summarize_perf(args.out, profiled)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        sys.exit(str(error))
