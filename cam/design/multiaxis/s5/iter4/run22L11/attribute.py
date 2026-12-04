#!/usr/bin/env python3
"""Partition the S5 evaluator's residual stock by measured handoff footprints."""

import argparse
from bisect import bisect_left, bisect_right
from collections import Counter, defaultdict
import csv
import json
import math
from pathlib import Path


TRACKER = "tracker"
WAVEFRONT = "wavefront_fallback"
WALL = "default_wall_finisher"
SEAM = "seam"
SOURCES = (TRACKER, WAVEFRONT, WALL, SEAM)
COMPONENT_TIES = (SEAM, WALL, WAVEFRONT, TRACKER)
REGION_EVENT = "tracker_region_fallback"
WALL_EVENT = "tracker_wall_fallback"
METRICS = ("slivers", "sliver_mm2", "reachable_residue_mm2", "wall_over_tolerance_mm")


class AffineInverse:
    """Recover input coordinates from the images of (0,0), (1,0), (0,1)."""

    def __init__(self, basis):
        self.x, self.y = basis[0]
        ax, ay = (basis[1][0] - self.x, basis[1][1] - self.y)
        bx, by = (basis[2][0] - self.x, basis[2][1] - self.y)
        determinant = ax * by - ay * bx
        if not math.isfinite(determinant) or determinant == 0:
            raise ValueError(f"Invalid coordinate frame {basis}")
        self.xx = by / determinant
        self.xy = -bx / determinant
        self.yx = -ay / determinant
        self.yy = ax / determinant

    def __call__(self, x, y):
        dx, dy = x - self.x, y - self.y
        return self.xx * dx + self.xy * dy, self.yx * dx + self.yy * dy


def union(ranges):
    merged = []
    for start, end in sorted(ranges):
        if start >= end:
            raise ValueError(f"Invalid cell span {(start, end)}")
        if merged and start <= merged[-1][1]:
            merged[-1] = (merged[-1][0], max(end, merged[-1][1]))
        else:
            merged.append((start, end))
    return merged


def subtract(source, excluded):
    """Ordered half-open integer intervals in source after deleting excluded."""

    remaining = []
    first = 0
    for start, end in source:
        while first < len(excluded) and excluded[first][1] <= start:
            first += 1
        current = start
        for blocked_from, blocked_to in excluded[first:]:
            if blocked_from >= end:
                break
            if blocked_from > current:
                remaining.append((current, blocked_from))
            current = max(current, blocked_to)
            if current >= end:
                break
        if current < end:
            remaining.append((current, end))
    return remaining


def intersect(left, right):
    a = b = 0
    while a < len(left) and b < len(right):
        start, end = max(left[a][0], right[b][0]), min(left[a][1], right[b][1])
        if start < end:
            yield start, end
        if left[a][1] <= right[b][1]:
            a += 1
        else:
            b += 1


class RowRanges:
    def __init__(self, spans):
        rows = defaultdict(list)
        for row, start, end in spans:
            rows[row].append((start, end))
        self.rows = {row: union(ranges) for row, ranges in rows.items()}

    def contains(self, col, row):
        ranges = self.rows.get(row, ())
        i = bisect_right(ranges, (col, math.inf)) - 1
        return i >= 0 and col < ranges[i][1]

    def difference(self, other):
        return RowRanges(
            (row, start, end)
            for row, ranges in self.rows.items()
            for start, end in subtract(ranges, other.rows.get(row, ()))
        )


def distance_to_edges_coordinate(coordinate, edges):
    """Distance to a sorted list of point coordinates along one row."""

    i = bisect_left(edges, coordinate)
    if i == 0:
        return edges[0] - coordinate
    if i == len(edges):
        return coordinate - edges[-1]
    return min(coordinate - edges[i - 1], edges[i] - coordinate)


def distance_to_intervals(coordinate, intervals):
    """Distance to sorted closed intervals from half-open cell spans."""

    position = coordinate + 0.5
    i = bisect_right(intervals, (position, math.inf))
    if i > 0:
        to_left = max(position - intervals[i - 1][1], 0.0)
    else:
        to_left = math.inf
    to_right = intervals[i][0] - position if i < len(intervals) else math.inf
    return min(to_left, to_right)


class SeamEdges:
    """Edges of a live handoff mask, optionally restricted to prior clearance."""

    def __init__(self, live, cleared=None):
        self.horizontal = {}
        self.vertical = {}
        for row, ranges in live.rows.items():
            vertical = []
            for left, right in ranges:
                if cleared is None or cleared.contains(left - 1, row):
                    vertical.append(left - 0.5)
                if cleared is None or cleared.contains(right, row):
                    vertical.append(right - 0.5)
            if vertical:
                self.vertical[row] = vertical
            for offset in (-1, 1):
                lower = min(row, row + offset)
                if cleared is None:
                    edges = subtract(ranges, live.rows.get(row + offset, ()))
                else:
                    edges = list(intersect(ranges, cleared.rows.get(row + offset, ())))
                if edges:
                    self.horizontal.setdefault(lower, []).extend(edges)
        self.horizontal = {
            row: union(ranges) for row, ranges in self.horizontal.items()
        }

    def distance_squared(self, x, y, tile_row):
        distance = math.inf
        if not self.horizontal and not self.vertical:
            return distance
        # No edge in rows outside this window can be within two pitches.
        for row in range(tile_row - 3, tile_row + 3):
            if intervals := self.horizontal.get(row):
                dx = distance_to_intervals(x, intervals)
                dy = y - (row + 0.5)
                distance = min(distance, dx * dx + dy * dy)
            if edges := self.vertical.get(row):
                dx = distance_to_edges_coordinate(x, edges)
                dy = max(abs(y - row) - 0.5, 0.0)
                distance = min(distance, dx * dx + dy * dy)
        return distance


class Attribution:
    def __init__(self, footprints):
        self.to_lattice = None
        if not footprints:
            return
        basis = footprints[0]["raster_basis"]
        if any(
            not math.isclose(v, w, rel_tol=0, abs_tol=1e-8)
            for footprint in footprints
            for point, reference in zip(footprint["raster_basis"], basis, strict=True)
            for v, w in zip(point, reference, strict=True)
        ):
            raise ValueError("Fallback footprints do not share one planner raster.")
        self.to_lattice = AffineInverse(basis)
        initial = RowRanges(
            span
            for item in footprints
            if item["kind"] == REGION_EVENT
            for span in item["initial_spans"]
        )
        self.live = RowRanges(
            span
            for item in footprints
            if item["kind"] == REGION_EVENT
            for span in item["live_spans"]
        )
        self.wall = RowRanges(
            span
            for item in footprints
            if item["kind"] == WALL_EVENT
            for span in item["live_spans"]
        )
        self.edges = SeamEdges(self.live, initial.difference(self.live))
        self.perimeter = SeamEdges(self.live)

    def classify(self, world):
        """Return source labels for the primary and sensitivity seam bands."""

        if self.to_lattice is None:
            return TRACKER, TRACKER
        x, y = self.to_lattice(*world)
        col, row = math.floor(x + 0.5), math.floor(y + 0.5)
        if self.wall.contains(col, row):
            return WALL, WALL
        distance = self.edges.distance_squared(x, y, row)
        if distance <= 1 + 1e-9:
            return SEAM, SEAM
        source = WAVEFRONT if self.live.contains(col, row) else TRACKER
        return source, SEAM if distance <= 4 + 1e-9 else source

    def touches_handoff_edge(self, world):
        if self.to_lattice is None:
            return False
        x, y = self.to_lattice(*world)
        return self.perimeter.distance_squared(x, y, math.floor(y + 0.5)) <= 4 + 1e-9


def cells(spans):
    for row, first, end in spans:
        if first >= end:
            raise ValueError(f"Invalid evaluator cell span {(row, first, end)}")
        for col in range(first, end):
            yield col, row


def components(points):
    """Connected components of evaluator cells using shared edges."""

    while points:
        frontier = [points.pop()]
        component = []
        while frontier:
            x, y = frontier.pop()
            component.append((x, y))
            for adjacent in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)):
                if adjacent in points:
                    points.remove(adjacent)
                    frontier.append(adjacent)
        yield component


def read_json(path):
    with path.open() as file:
        return json.load(file)


def attribution_for_level(replay, footprints):
    origin_x, origin_y = replay["origin_r"]
    pitch = replay["pitch_r"]
    radius = replay["radius_mm"]
    cell_area = (pitch * radius) ** 2
    to_world = AffineInverse(replay["world_chart"])
    source = Attribution(footprints)
    patched = replay["patched"]

    residue = {}
    counts = [defaultdict(Counter), defaultdict(Counter)]
    for col, row in cells(patched["spans"]):
        world = to_world(origin_x + pitch * (col + 0.5), origin_y + pitch * (row + 0.5))
        key = col, row
        residue[key] = source.classify(world)
        for tally, label in zip(counts, residue[key], strict=True):
            tally[label]["residue_cells"] += 1

    any_edge = 0
    for component in components(set(cells(patched["sliver_spans"]))):
        any_edge += any(source.touches_handoff_edge(to_world(
            origin_x + pitch * (col + 0.5), origin_y + pitch * (row + 0.5)
        )) for col, row in component)
        by_method = zip(*(residue[point] for point in component), strict=True)
        for tally, labels in zip(counts, by_method, strict=True):
            sizes = Counter(labels)
            label = max(COMPONENT_TIES, key=lambda label: sizes[label])
            tally[label]["slivers"] += 1
            for label, size in sizes.items():
                tally[label]["sliver_cells"] += size

    for sample in patched["wall_excess_samples"]:
        sx, sy = sample["surface_r"]
        nx, ny = sample["normal"]
        depth_r = sample["excess_mm"] / (2 * radius)
        point = to_world(sx + nx * depth_r, sy + ny * depth_r)
        for tally, label in zip(counts, source.classify(point), strict=True):
            tally[label]["wall_over_tolerance_mm"] += sample["length_mm"]

    partitions = [
        [
            {
                "source": label,
                "slivers": tally[label]["slivers"],
                "sliver_mm2": tally[label]["sliver_cells"] * cell_area,
                "reachable_residue_mm2": tally[label]["residue_cells"] * cell_area,
                "wall_over_tolerance_mm": tally[label]["wall_over_tolerance_mm"],
            }
            for label in SOURCES
        ]
        for tally in counts
    ]
    return partitions, any_edge


def verify_level(baseline, footprints, partitions, replay):
    identity = f"{baseline['sample']} L{baseline['level']}"
    expected_level = int(baseline["level"])
    if replay["level"] != expected_level:
        raise ValueError(f"{identity}: wrong level in replay trace")
    counts = Counter(event["kind"] for event in footprints)
    if set(counts).difference((REGION_EVENT, WALL_EVENT)):
        raise ValueError(f"{identity}: unrecognized fallback footprint")
    if int(baseline["tracker_empty_section_fallback"]) != 0:
        raise ValueError(f"{identity}: section replacement attribution is unsupported")
    for kind in (REGION_EVENT, WALL_EVENT):
        if counts[kind] != int(baseline[kind]):
            raise ValueError(
                f"{identity}: {kind} footprint count {counts[kind]} != baseline {baseline[kind]}"
            )
    for partition in partitions:
        for field in METRICS:
            measured = sum(item[field] for item in partition)
            expected = float(baseline[field])
            tolerance = 1e-7 if field == "wall_over_tolerance_mm" else 1e-9
            if not math.isclose(measured, expected, rel_tol=0, abs_tol=tolerance):
                raise ValueError(f"{identity}: {field} {measured} != baseline {expected}")


def write_csv(path, rows):
    with path.open("w", newline="") as file:
        writer = csv.DictWriter(
            file, fieldnames=("sample", "level", "source", *METRICS), lineterminator="\n"
        )
        writer.writeheader()
        writer.writerows(rows)


def summary(primary, wide, any_edge):
    runs = list(dict.fromkeys(item["sample"] for item in primary))
    lines = [
        "# Residue attribution",
        "",
        "The four assignments partition the scheduled-path replay from 22L10 with link choice enabled. "
        "The classification measures where stock remained relative to the areas transferred to each planner. "
        "The same footprints can contain effects from earlier passes, so the split gives spatial responsibility.",
        "",
        "Wavefront receives the live stock in each regional handoff. The seam follows grid edges with live "
        "regional handoff stock on one side and stock cleared since the regional initial measurement on the "
        "other. The primary seam band includes points within one planning-cell pitch on either side. "
        "The wall finisher takes priority inside its live input mask. Wavefront gets the remaining points "
        "inside a regional handoff mask. Tracker gets the remaining points.",
        "",
        "Residue and sliver areas use evaluator cell centres. Each four-connected sliver counts once under "
        "its plurality assignment, with ties resolved in the order seam, wall finisher, wavefront, tracker. "
        "Each cell's sliver area follows its own assignment. Wall samples use the midpoint of remaining "
        "wall thickness and contribute their along-wall length above tolerance.",
        "",
        "| Sample | Source | Slivers | Sliver area mm² | Residue mm² | Wall over tolerance mm |",
        "| --- | --- | ---: | ---: | ---: | ---: |",
    ]
    names = dict(zip(SOURCES, ("Tracker", "Wavefront fallback", "Default wall finisher", "Seam")))
    for sample in runs:
        for source in SOURCES:
            rows = [item for item in primary if item["sample"] == sample and item["source"] == source]
            values = [sum(item[field] for item in rows) for field in METRICS]
            lines.append(
                f"| {sample.title()} | {names[source]} | {values[0]} | {values[1]:.3f} | "
                f"{values[2]:.3f} | {values[3]:.3f} |"
            )
    lines += [
        "",
        "| Sample | Slivers | Seam within one pitch | Seam within two pitches | Any regional edge within two pitches |",
        "| --- | ---: | ---: | ---: | ---: |",
    ]
    conclusions = []
    for sample in runs:
        total = sum(item["slivers"] for item in primary if item["sample"] == sample)
        seam_counts = [
            sum(item["slivers"] for item in rows if item["sample"] == sample and item["source"] == SEAM)
            for rows in (primary, wide)
        ]
        shares = [100 * count / total if total else 0 for count in seam_counts]
        lines.append(
            f"| {sample.title()} | {total} | {seam_counts[0]} ({shares[0]:.1f}%) | "
            f"{seam_counts[1]} ({shares[1]:.1f}%) | {any_edge[sample]} |"
        )
        if seam_counts[0] * 2 > total:
            conclusions.append(
                f"{sample.title()} has a majority of slivers on the measured tracker-to-wavefront seam."
            )
        elif seam_counts[1] * 2 > total:
            conclusions.append(
                f"{sample.title()} has a seam majority only with the wider seam band."
            )
        elif seam_counts == [0, 0]:
            conclusions.append(f"{sample.title()} has zero slivers assigned to either seam band.")
        else:
            conclusions.append(f"At most half of {sample.title()}'s slivers fall in either seam band.")
    lines += [
        "",
        " ".join(conclusions),
        "",
        "The last column counts a sliver if any cell falls within two planning pitches of any "
        "regional handoff edge, including edges next to empty or protected space. Wall ownership "
        "does not filter this count.",
        "",
        "Each level reconciled to the 22L10 link-choice-on sliver count and areas, "
        "wall length above tolerance, and counts of regional and wall handoffs.",
        "",
        "[Per-level attribution](slivers-by-source.csv) · [Two-pitch sensitivity](slivers-seam-sensitivity.csv)",
    ]
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument(
        "--sample", nargs=3, action="append", required=True,
        metavar=("SAMPLE", "PLAN_DIR", "REPLAY_DIR"),
    )
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()

    with args.baseline.open(newline="") as file:
        baseline = [row for row in csv.DictReader(file) if row["arm"] == "tracker-on"]

    sources, wide = [], []
    any_edge = Counter()
    for sample, plan_dir, replay_dir in args.sample:
        rows = sorted(
            (row for row in baseline if row["sample"] == sample),
            key=lambda row: int(row["level"]),
        )
        if not rows:
            raise ValueError(f"No tracker-on levels for {sample} in {args.baseline}")
        for row in rows:
            level = int(row["level"])
            planned = read_json(Path(plan_dir) / f"level-{level}-after.json")
            replay = read_json(Path(replay_dir) / "residue-data" / f"level-{level}.json")
            footprints = (planned.get("wavefront") or {}).get("fallback_footprints", [])
            partitions, edge_count = attribution_for_level(replay, footprints)
            any_edge[sample] += edge_count
            verify_level(row, footprints, partitions, replay)
            for ledger, partition in zip((sources, wide), partitions, strict=True):
                ledger.extend({"sample": sample, "level": level, **item} for item in partition)
        print(f"{sample}: reconciled {len(rows)} levels against 22L10")

    args.out.mkdir(parents=True, exist_ok=True)
    write_csv(args.out / "slivers-by-source.csv", sources)
    write_csv(args.out / "slivers-seam-sensitivity.csv", wide)
    (args.out / "slivers.md").write_text(summary(sources, wide, any_edge))


if __name__ == "__main__":
    main()
