#!/usr/bin/env python3
"""Attribute pinned posted timing traces to connection geometry and entry types."""

from __future__ import annotations

import argparse
import csv
from collections import defaultdict
from dataclasses import dataclass
from itertools import groupby, pairwise
import json
import math
from pathlib import Path

POINT_TOL = 0.00025  # Posted chart round-trip and 0.0001 mm NC quantum.
NO_MOTION = 1e-8
BUCKET = 2.0
ENTRY_TYPES = ("helix", "ramp", "plunge")
LINK_KINDS = (
    "Direct fed link",
    "Stay-down route",
    "Exact retrace",
    "Minimum lift",
    "Full retract",
    "Entry descent",
    "Inter-level transfer",
)
POSTED_LINK = {"Link", "Rapid", "Retract"}
HORIZONTAL_CUT = {"Cut", "WallContour"}


def read_json(path):
    return json.loads(Path(path).read_text())


def xyz(row):
    return row["x"], row["y"], row["z_chart_depth"]


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


@dataclass
class Block:
    level: int
    chord: int | None
    kind: str
    rapid: bool
    entry_kind: str
    points: tuple
    seconds: float

    @property
    def start(self):
        return self.points[0]

    @property
    def end(self):
        return self.points[-1]

    @property
    def axial(self):
        return (all(math.dist(self.start[:2], p[:2]) <= POINT_TOL for p in self.points[1:])
                and abs(self.end[2] - self.start[2]) > POINT_TOL)

    @property
    def rising(self):
        return self.end[2] > self.start[2] + POINT_TOL

    @property
    def descending(self):
        return self.end[2] < self.start[2] - POINT_TOL

    @property
    def entry(self):
        return not self.rapid and self.kind in ("Ramp", "Plunge")

    @property
    def posted_link(self):
        return self.rapid or self.kind in POSTED_LINK


def blocks(trace):
    """Coalesce the simulator's stock-sampling subdivisions of one NC block."""
    with Path(trace).open() as stream:
        def identity(row):
            return (row["nc_line"], row["span"], row["item"], row["level"], row["kind"],
                    row["commanded_rapid"], row["entry_kind"])

        def point(row, label):
            return tuple(float(row[f"{label}_{axis}"]) for axis in "xyz")

        for _, rows in groupby(csv.DictReader(stream, delimiter="\t"), key=identity):
            group = list(rows)
            first = group[0]
            seconds = sum(float(row["t1"]) - float(row["t0"]) for row in group)
            if seconds <= NO_MOTION:
                continue
            points = (point(first, "from"), *(point(row, "to") for row in group))
            level = int(first["level"]) if first["level"].isdigit() else -1
            chord = int(first["chord"]) if first["chord"].isdigit() else None
            yield Block(level, chord, first["kind"], first["commanded_rapid"] == "1",
                        first["entry_kind"], points, seconds)


class SweptEdges:
    """Recognize a link covered by earlier collinear cut edges at this Z."""

    def __init__(self):
        self.edges = []
        self.bins = defaultdict(list)

    @staticmethod
    def keys(a, b):
        ranges = [
            range(math.floor((min(x, y) - POINT_TOL) / BUCKET),
                  math.floor((max(x, y) + POINT_TOL) / BUCKET) + 1)
            for x, y in zip(a[:2], b[:2])
        ]
        z = round(a[2] / POINT_TOL)
        return ((x, y, layer) for x in ranges[0] for y in ranges[1]
                for layer in (z - 1, z, z + 1))

    def stamp(self, block):
        points = (block.start, block.end) if straight((block,)) else block.points
        for a, b in pairwise(points):
            self.stamp_edge(a, b)

    def stamp_edge(self, a, b):
        if abs(a[2] - b[2]) > POINT_TOL or math.dist(a, b) <= POINT_TOL:
            return
        i = len(self.edges)
        self.edges.append((a, b))
        for key in self.keys(a, b):
            self.bins[key].append(i)

    def retraces(self, block):
        if block.rapid or block.kind != "Link":
            return False
        points = (block.start, block.end) if straight((block,)) else block.points
        return all(self.covers(a, b) for a, b in pairwise(points))

    def covers(self, a, b):
        if abs(b[2] - a[2]) > POINT_TOL:
            return False
        step = sub(b, a)
        length = math.sqrt(dot(step, step))
        if length <= POINT_TOL:
            return False
        direction = tuple(x / length for x in step)
        ids = {i for key in self.keys(a, b) for i in self.bins.get(key, ())}
        intervals = []
        for i in ids:
            u, v = (sub(p, a) for p in self.edges[i])
            along = dot(u, direction), dot(v, direction)
            if max(math.hypot(*(x - along[j] * y for x, y in zip(p, direction)))
                   for j, p in enumerate((u, v))) > POINT_TOL:
                continue
            lo, hi = sorted(along)
            if hi >= -POINT_TOL and lo <= length + POINT_TOL:
                intervals.append((lo, hi))
        covered = 0.0
        for lo, hi in sorted(intervals):
            if lo > covered + POINT_TOL:
                return False
            covered = max(covered, hi)
            if covered >= length - POINT_TOL:
                return True
        return False


def incoming_prefix(motions, directory, kernel):
    """Match the first posted pieces to the frozen inter-level transfer."""
    if not motions or motions[0].level <= 0:
        return 0
    if kernel:
        for i, move in enumerate(motions):
            if move.entry or move.kind in HORIZONTAL_CUT:
                return i
        return len(motions)

    file = Path(directory) / f"level-{motions[0].level}-after.json"
    after = read_json(file)
    incoming = after.get("incoming")
    if incoming:
        destinations = [xyz(p) for p in incoming["path"]][1:]
        index = 0
        for target in destinations:
            while index < len(motions) and math.dist(motions[index].end, target) > POINT_TOL:
                index += 1
            if index == len(motions):
                raise ValueError(f"Unmatched posted inter-level transfer in {file} at {target}")
            index += 1
        return index

    # The pinned post inserts a retract/traverse/drop to the level anchor if
    # no certified transfer was supplied. Those inserted blocks lack a chord.
    for i, move in enumerate(motions):
        if move.chord is not None or move.entry or move.kind in HORIZONTAL_CUT:
            return i
    return len(motions)


def count_seconds():
    return {
        "count": 0, "fed_s": 0.0, "rapid_s": 0.0,
        "fed_z_count": 0, "rapid_z_count": 0, "fed_z_s": 0.0, "rapid_z_s": 0.0,
        "entry_fed_s": 0.0, "entry_fed_z_s": 0.0, "entry_fed_z_count": 0,
        "cutting_feed_z_s": 0.0, "cutting_feed_z_count": 0,
    }


def record(totals, kind, chunk):
    row = totals[kind]
    row["count"] += 1
    for move in chunk:
        if move.entry:
            row["entry_fed_s"] += move.seconds
            if move.axial:
                row["entry_fed_z_count"] += 1
                row["entry_fed_z_s"] += move.seconds
            continue
        elif not move.posted_link:
            if move.kind == "Lead" and move.axial:
                row["cutting_feed_z_s"] += move.seconds
                row["cutting_feed_z_count"] += 1
            continue
        mode = "rapid" if move.rapid else "fed"
        row[f"{mode}_s"] += move.seconds
        if move.axial:
            row[f"{mode}_z_count"] += 1
            row[f"{mode}_z_s"] += move.seconds


def count_entry(totals, chunk):
    def name(move):
        return move.entry_kind if move.entry_kind in ENTRY_TYPES else move.kind.lower()

    record(totals, "Entry descent", chunk)
    first = name(next(move for move in chunk if move.entry))
    for kind, pieces in groupby(chunk, key=lambda move: name(move) if move.entry else first):
        record(totals, f"Entry descent ({kind})", list(pieces))


def straight(chunk):
    a, b = chunk[0].start, chunk[-1].end
    d = sub(b, a)
    length = math.sqrt(dot(d, d))
    if length <= POINT_TOL:
        return False
    current = 0.0
    for move in chunk:
        for p in move.points[1:]:
            step = sub(p, a)
            along = dot(step, d) / length
            if along < current - POINT_TOL or math.dist(
                step, tuple(x * along / length for x in d)
            ) > POINT_TOL:
                return False
            current = along
    return True


def connection(totals, moves, swept, kernel, safe_z):
    if not moves:
        return
    link = [move for move in moves if move.posted_link]
    if not link:
        return
    z = max(p[2] for move in moves for p in (move.start, move.end))
    is_lift = any(move.rising or move.descending for move in moves)
    full = z >= safe_z - POINT_TOL or (
        kernel and any(move.kind == "Retract" and move.rising for move in moves)
    )
    if is_lift:
        record(totals, "Full retract" if full else "Minimum lift", moves)
        return

    direct = all(not move.rapid for move in link) and straight(link)
    for exact, pieces in groupby(link, key=swept.retraces):
        name = "Exact retrace" if exact else "Direct fed link" if direct else "Stay-down route"
        record(totals, name, list(pieces))


def trace_summary(spec):
    totals = defaultdict(count_seconds)
    levels = defaultdict(lambda: defaultdict(count_seconds))
    camcheck = read_json(spec["camcheck"])
    kernel = spec["kernel"]
    safe_z = camcheck.get("inter_level_replay_rapids", {}).get("source_clearance_chart_z", math.inf)
    sweep = SweptEdges()
    for level, traced in groupby(blocks(spec["trace"]), key=lambda b: b.level):
        motions = list(traced)
        local = levels[level]
        n = incoming_prefix(motions, spec["path"], kernel)
        if n:
            record(local, "Inter-level transfer", motions[:n])
        pending = []
        entry_moves = []
        for move in motions[n:]:
            if move.entry:
                if pending:
                    approach = []
                    while pending and pending[-1].rapid and pending[-1].axial and pending[-1].descending:
                        approach.append(pending.pop())
                    connection(local, pending, sweep, kernel, safe_z)
                    pending = []
                    entry_moves.extend(reversed(approach))
                entry_moves.append(move)
                continue
            if entry_moves:
                count_entry(local, entry_moves)
                entry_moves = []
            if move.posted_link or (move.kind == "Lead" and move.axial and move.rising):
                pending.append(move)
                continue
            connection(local, pending, sweep, kernel, safe_z)
            pending = []
            if move.kind in HORIZONTAL_CUT:
                sweep.stamp(move)
        if entry_moves:
            count_entry(local, entry_moves)
        connection(local, pending, sweep, kernel, safe_z)
        for kind, row in local.items():
            for key, value in row.items():
                totals[kind][key] += value

    cycle = camcheck["baseline_cycle_split" if kernel else "cycle_split"]
    actual = {
        "fed_links_s": sum(totals[k]["fed_s"] for k in LINK_KINDS),
        "rapid_s": sum(totals[k]["rapid_s"] for k in LINK_KINDS),
        "entry_s": totals["Entry descent"]["entry_fed_s"],
    }
    for kind, seconds in actual.items():
        if not math.isclose(seconds, cycle[kind], abs_tol=1e-6):
            raise ValueError(f"{spec['trace']} {kind} trace {seconds:.9f} != camcheck {cycle[kind]:.9f}")
    level_receipts = camcheck["baseline_levels" if kernel else "levels"]
    for level in level_receipts:
        if levels[level["level"]]["Entry descent"]["count"] != level["entry_count"]:
            raise ValueError(f"{spec['trace']} entry count differs on level {level['level']}")
    return {
        "totals": dict(totals), "levels": {i: dict(row) for i, row in levels.items()},
        "official_noncut_s": cycle["fed_links_s"] + cycle["rapid_s"],
        "entry_s": cycle["entry_s"],
    }


def summarize(manifest):
    return {sample: {side: trace_summary(spec) for side, spec in cases.items()}
            for sample, cases in read_json(manifest).items()}


def markdown(data):
    lines = [
        "## Non-cutting time by link kind", "",
        "Each cell shows event count / total seconds, then pure axial NC blocks as "
        "fed Z count / seconds and rapid Z count / seconds. Total seconds includes fed entry "
        "where present. A fed axial withdrawal tagged Lead is already charged as cutting in camcheck "
        "and appears separately below. Ramp and helix feed have lateral motion and are included "
        "in the entry total. Subtype rows count continuous stretches of that subtype within an entry.", "",
    ]

    def cell(row):
        fed_z = row["fed_z_s"] + row.get("entry_fed_z_s", 0.0)
        fed_count = row["fed_z_count"] + row.get("entry_fed_z_count", 0)
        seconds = row["fed_s"] + row["rapid_s"] + row["entry_fed_s"]
        return (f"{row['count']} / {seconds:.2f} · {fed_count} / {fed_z:.2f} · "
                f"{row['rapid_z_count']} / {row['rapid_z_s']:.2f}")

    for sample, cases in data.items():
        sides = list(cases)
        lines += [
            f"### {sample.capitalize()}", "",
            "| Kind | " + " | ".join(sides) + " |",
            "| --- | " + " | ".join("---:" for _ in sides) + " |",
        ]
        for kind in (*LINK_KINDS, *(f"Entry descent ({e})" for e in ENTRY_TYPES)):
            lines.append(f"| {kind} | " + " | ".join(
                cell(cases[side]["totals"].get(kind, count_seconds())) for side in sides) + " |")
        lines.append("| Posted non-cutting s | " + " | ".join(
            f"{cases[side]['official_noncut_s']:.3f}" for side in sides) + " |")
        lines.append("| Posted entry feed s | " + " | ".join(
            f"{cases[side]['entry_s']:.3f}" for side in sides) + " |")
        lines.append("| Axial Lead blocks charged as cutting, count / s | " + " | ".join(
            f"{sum(cases[side]['totals'].get(k, {}).get('cutting_feed_z_count', 0) for k in LINK_KINDS)} / "
            f"{sum(cases[side]['totals'].get(k, {}).get('cutting_feed_z_s', 0) for k in LINK_KINDS):.2f}"
            for side in sides) + " |")
        lines.append("")
    return lines


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    data = summarize(args.manifest)
    if args.json:
        args.json.write_text(json.dumps(data, indent=2) + "\n")
    print("\n".join(markdown(data)))


if __name__ == "__main__":
    main()
