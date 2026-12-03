#!/usr/bin/env python3
"""Join measured pass ranges to source planner decisions and replayed removal.

The input plan is from the Nix release build with S5_TRACE_CUT_COVERAGE=1.
The optional planning log has TRACE_PASS rows at the point that each planner
tags its cuts. The replay log has TRACE_REMOVAL rows with the evaluator's
newly removed cell count by emitted cutting chord. These observations are
also useful on posted candidate plans from another build.
"""

import argparse
from collections import Counter
import csv
import json
from pathlib import Path


def load(path):
    with path.open() as stream:
        return json.load(stream)


def source_passes(log, level):
    if log is None:
        return []
    prefix = f"TRACE_PASS,{level},"
    return [
        (int(first), int(last), owner, start, access, end, family)
        for first, last, owner, start, access, end, family in (
            next(csv.reader([line[len(prefix):]]))
            for line in log.read_text().splitlines()
            if line.startswith(prefix)
        )
    ]


def removed_cells(log, level):
    prefix = f"TRACE_REMOVAL,{level},"
    rows = [
        dict(json.loads(line[len(prefix):]))
        for line in log.read_text().splitlines()
        if line.startswith(prefix)
    ]
    if len(rows) != 1:
        raise ValueError(f"Expected one after-path removal trace at level {level}, got {len(rows)}")
    return rows[0]


def posted_sources(plan):
    links = plan.get("link_checks") or {}
    edges = links.get("posted_cut_map", [])
    source_by_posted = {edge["posted_chord"]: edge["source_chord"] for edge in edges}
    if len(source_by_posted) != len(edges):
        raise ValueError("A posted cut has more than one mapped source")
    posted_by_source = {source: posted for posted, source in source_by_posted.items()}
    return source_by_posted, posted_by_source


def join_reasons(measured, source_ranges, source_by_posted, posted_by_source):
    first = measured["first_chord"]
    last = measured["last_chord"]
    sources = [source_by_posted[i] for i in range(first, last + 1) if i in source_by_posted]
    if not sources:
        return {}, "no mapped planner source"

    owners = [
        entry
        for entry in source_ranges
        if any(entry[0] <= source <= entry[1] for source in sources)
    ]
    if not owners:
        return {"first_source_chord": min(sources), "last_source_chord": max(sources)}, "no source decision trace"

    first_source, last_source = min(sources), max(sources)
    start_range, end_range = owners[0], owners[-1]
    earlier = any(
        source in posted_by_source for source in range(start_range[0], first_source)
    )
    later = any(
        source in posted_by_source for source in range(last_source + 1, end_range[1] + 1)
    )
    details = {
        "first_source_chord": first_source,
        "last_source_chord": last_source,
        "first_planner_pass_chord": start_range[0],
        "last_planner_pass_chord": end_range[1],
        "planner_stage": " + ".join(dict.fromkeys(entry[2] for entry in owners)),
        "level_family": " + ".join(dict.fromkeys(entry[6] for entry in owners)),
        "planner_start": start_range[3],
        "planner_approach": start_range[4],
        "planner_end": end_range[5],
        "posted_start": "resumes source pass" if earlier else "starts source pass",
        "posted_end": "source pass continues" if later else "ends source pass",
    }
    return details, ""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dump", type=Path, required=True)
    parser.add_argument("--plan", type=Path, required=True)
    parser.add_argument("--metrics", type=Path, required=True)
    parser.add_argument("--planner-log", type=Path)
    parser.add_argument("--replay-log", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()

    dump = load(args.dump)
    plan = load(args.plan)
    level = dump["level"]
    diameter = 2.0 * dump["tool_radius"]
    metrics = next(row["after"] for row in load(args.metrics)["levels"] if row["level"] == level)
    ranges = source_passes(args.planner_log, level)
    replay = removed_cells(args.replay_log, level)
    source_by_posted, posted_by_source = posted_sources(plan)
    rows = []
    counts = Counter()
    for ordinal, measured in enumerate(metrics["orderliness"]["passes"], 1):
        first = measured["first_chord"]
        last = measured["last_chord"]
        cells = sum(replay.get(chord, 0) for chord in range(first, last + 1))
        counts["measured"] += 1
        counts["removing"] += bool(cells)
        if not 0 < measured["cutting_mm"] < 3.0 * diameter:
            continue
        counts["short"] += 1
        counts["short_removing"] += bool(cells)
        attribution, missing = join_reasons(measured, ranges, source_by_posted, posted_by_source)
        rows.append(
            {
                "pass": ordinal,
                "first_chord": first,
                "last_chord": last,
                "pass_family": measured["family"],
                "cutting_mm": f'{measured["cutting_mm"]:.6f}',
                "cutting_diameters": f'{measured["cutting_mm"] / diameter:.6f}',
                "removed_replay_cells": cells,
                "start_x": f'{measured["start"][0]:.6f}',
                "start_y": f'{measured["start"][1]:.6f}',
                **attribution,
                "trace_gap": missing,
            }
        )
    columns = [
        "pass", "first_chord", "last_chord", "pass_family", "cutting_mm", "cutting_diameters",
        "removed_replay_cells", "start_x", "start_y", "first_source_chord", "last_source_chord",
        "first_planner_pass_chord", "last_planner_pass_chord", "planner_stage", "level_family",
        "planner_start", "planner_approach", "planner_end", "posted_start", "posted_end", "trace_gap",
    ]
    with args.output.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=columns, lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    print(f"Level {level}, tool diameter {diameter:.6f} mm")
    print(", ".join(f"{name}={count}" for name, count in counts.items()))


if __name__ == "__main__":
    main()
