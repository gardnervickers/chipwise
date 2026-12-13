"""Inspect vertical intervals of simulated stock against the analytic locating plate.

Usage: python3 inspect_stock.py stock-grid.json stock-runs.csv.gz

The plate_plan native export includes all three families of replay rays. For
a filled rectangular blank matching the registered grid, the default measures
the majority reconstruction along vertical columns. Use --vertical-only for
the Z-ray answers. Native exports also measure bore chords through the four
holes. The source can declare endpoint_error_mm and lateral_error_mm in the
grid JSON when it has independently established error bounds.

XY sample cells that touch a design boundary or the source's lateral error
margin are reported separately. Axial lengths outside a configurable
deadband are reported on the remaining rays as sampled differences. Summed
lengths times sample cell area are quadrature estimates. Thin damage between
rays may escape detection.
"""

import argparse
import csv
import gzip
import itertools
import json
import math
from bisect import bisect_right
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path

WIDTH, HEIGHT, TOP = 88.0, 58.0, 18.0
HOLES = [(x, y) for x in (6.0, WIDTH - 6.0) for y in (6.0, HEIGHT - 6.0)]
HOLE_RADIUS = 2.75
HOLE_NAMES = ("hole-sw", "hole-nw", "hole-se", "hole-ne")
SHALLOW = (11, 7, 55, 51, 7)
DEEP = (15, 11, 51, 47, 4)
KEYWAY = (62, 10, 70, 48, 3)
RELIEF = (75, 17, WIDTH + 7, 41, 5)
BOSS = (22, 22, 36, 36, 7)
FEATURES = (
    "outside",
    "land",
    "boss",
    "shallow-shelf",
    "deep-pocket",
    "keyway",
    "edge-relief",
    *HOLE_NAMES,
)


def rounded_distance(x, y, x0, y0, x1, y1, radius):
    """Signed Euclidean distance to a rounded rectangle in the plate plane."""
    qx = abs(x - (x0 + x1) / 2) - (x1 - x0) / 2 + radius
    qy = abs(y - (y0 + y1) / 2) - (y1 - y0) / 2 + radius
    return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - radius


def target_column(x, y):
    """Return feature, final top (None for void), and nearest XY boundary."""
    plate = rounded_distance(x, y, 0, 0, WIDTH, HEIGHT, 0)
    if plate > 0:
        return "outside", None, plate

    bowl = rounded_distance(x, y, *SHALLOW)
    deep = rounded_distance(x, y, *DEEP)
    boss = rounded_distance(x, y, *BOSS)
    keyway = rounded_distance(x, y, *KEYWAY)
    relief = rounded_distance(x, y, *RELIEF)
    hole_distances = [math.hypot(x - hx, y - hy) - HOLE_RADIUS for hx, hy in HOLES]
    distance = min(map(abs, (plate, bowl, deep, boss, keyway, relief, *hole_distances)))

    for name, signed in zip(HOLE_NAMES, hole_distances):
        if signed <= 0:
            return name, None, distance
    if keyway <= 0:
        return "keyway", 11.0, distance
    if relief <= 0:
        return "edge-relief", 9.0, distance
    if bowl <= 0:
        if boss <= 0:
            return "boss", TOP, distance
        if deep <= 0:
            return "deep-pocket", 6.0, distance
        return "shallow-shelf", 13.0, distance
    return "land", TOP, distance


def interval_differences(runs, top):
    """Return excess-stock intervals and missing-target intervals on a ray."""
    if top is None:
        return runs, []

    excess, missing = [], []
    covered_to = 0.0
    for start, end in runs:
        if start < 0:
            excess.append((start, min(0.0, end)))
        if end > top:
            excess.append((max(top, start), end))
        lo, hi = max(0.0, start), min(top, end)
        if hi <= lo:
            continue
        if lo > covered_to:
            missing.append((covered_to, lo))
        covered_to = hi
    if covered_to < top:
        missing.append((covered_to, top))
    return excess, missing


def trim_axial_error(intervals, top, error):
    """Exclude deadbands at intended horizontal surfaces."""
    if top is None or error == 0:
        return intervals
    for surface in (0.0, top):
        low, high = surface - error, surface + error
        intervals = [
            remain
            for start, end in intervals
            for remain in ((start, min(end, low)), (max(start, high), end))
            if remain[0] < remain[1]
        ]
    return intervals


def positive_finite(value):
    return math.isfinite(value) and value > 0


def nonnegative_finite(value):
    return math.isfinite(value) and value >= 0


@dataclass(frozen=True)
class Columns:
    first: tuple
    pitch: tuple
    shape: tuple
    endpoint_error: float
    lateral_error: float

    @property
    def bounds(self):
        return tuple(
            (first - pitch / 2, first + pitch * (count - 0.5))
            for first, pitch, count in zip(self.first, self.pitch, self.shape)
        )


@dataclass(frozen=True)
class NativeGrid:
    min: tuple
    max: tuple
    pitch: tuple
    shape: tuple
    origin: tuple
    endpoint_error: float
    lateral_error: float

    @classmethod
    def load(cls, path):
        data = json.loads(path.read_text())
        if data["transverse_axes"] != [[1, 2], [2, 0], [0, 1]]:
            raise ValueError("unsupported native transverse axes")
        if data["model_to_work_rows"] != [[1, 0, 0], [0, 1, 0], [0, 0, 1]]:
            raise ValueError("this fixture requires a translation-only work frame")
        grid = cls(
            tuple(data["min"]),
            tuple(data["max"]),
            tuple(data["pitch"]),
            tuple(data["dims"]),
            tuple(data["model_origin"]),
            data.get("endpoint_error_mm", 0.0),
            data.get("lateral_error_mm", 0.0),
        )
        if not (
            all(
                len(values) == 3
                for values in (grid.min, grid.max, grid.pitch, grid.shape, grid.origin)
            )
            and all(map(math.isfinite, (*grid.min, *grid.max, *grid.origin)))
            and all(map(positive_finite, grid.pitch))
            and all(type(n) is int and n > 0 for n in grid.shape)
            and all(
                math.isclose(lo + step * n, hi, abs_tol=1e-8)
                for lo, hi, step, n in zip(grid.min, grid.max, grid.pitch, grid.shape)
            )
            and nonnegative_finite(grid.endpoint_error)
            and nonnegative_finite(grid.lateral_error)
        ):
            raise ValueError("invalid native stock-grid registration")
        return grid

    def columns(self):
        return Columns(
            tuple(self.min[i] + self.pitch[i] / 2 + self.origin[i] for i in range(2)),
            self.pitch[:2],
            self.shape[:2],
            self.endpoint_error,
            self.lateral_error,
        )


def load_native_runs(path, grid):
    opener = gzip.open if path.suffix == ".gz" else open
    rays = [defaultdict(list) for _ in range(3)]
    with opener(path, "rt", newline="") as file:
        reader = csv.DictReader(file)
        if not {"axis", "i", "j", "low", "high"}.issubset(reader.fieldnames or ()):
            raise ValueError("native CSV needs axis, i, j, low, and high")
        for row in reader:
            axis, i, j = int(row["axis"]), int(row["i"]), int(row["j"])
            if not 0 <= axis < 3:
                raise ValueError(f"invalid native axis {axis}")
            u, v = (axis + 1) % 3, (axis + 2) % 3
            if not (0 <= i < grid.shape[u] and 0 <= j < grid.shape[v]):
                raise ValueError(f"native ray {(axis, i, j)} lies outside the grid")
            start, end = float(row["low"]), float(row["high"])
            if not (grid.min[axis] - 1e-8 <= start < end <= grid.max[axis] + 1e-8):
                raise ValueError(f"invalid native interval on ray {(axis, i, j)}")
            rays[axis][i, j].append((start, end))
    for family in rays:
        for index, runs in family.items():
            runs.sort()
            if any(left[1] > right[0] for left, right in itertools.pairwise(runs)):
                raise ValueError(f"overlapping intervals on ray {index}")
    return rays


def native_majority_columns(grid, rays):
    """Combine X/Y slab votes with exact Z intervals within each slab."""
    nx, ny, nz = grid.shape
    x_centers, y_centers = [
        [grid.min[a] + (i + 0.5) * grid.pitch[a] for i in range(grid.shape[a])]
        for a in (0, 1)
    ]

    def mark(votes, centers, intervals, bit):
        for start, end in intervals:
            # Replay attributes shared endpoints to the interval on the left.
            for i in range(bisect_right(centers, start), bisect_right(centers, end)):
                votes[i] |= bit

    x_votes = [[bytearray(nx) for _ in range(ny)] for _ in range(nz)]
    y_votes = [[bytearray(ny) for _ in range(nx)] for _ in range(nz)]
    for (y, z), intervals in rays[0].items():
        mark(x_votes[z][y], x_centers, intervals, 1)
    for (z, x), intervals in rays[1].items():
        mark(y_votes[z][x], y_centers, intervals, 2)

    boundaries = [grid.min[2] + i * grid.pitch[2] for i in range(nz)] + [grid.max[2]]
    reconstructed = {}
    for iy in range(ny):
        for ix in range(nx):
            vertical = rays[2].get((ix, iy), ())
            chosen = []
            cursor = 0
            for iz, (lo, hi) in enumerate(itertools.pairwise(boundaries)):
                flags = x_votes[iz][iy][ix] | y_votes[iz][ix][iy]
                if flags == 3:
                    chosen.append((lo, hi))
                elif flags:
                    while cursor < len(vertical) and vertical[cursor][1] <= lo:
                        cursor += 1
                    i = cursor
                    while i < len(vertical) and vertical[i][0] < hi:
                        start, end = vertical[i]
                        chosen.append((max(lo, start), min(hi, end)))
                        i += 1
            merged = []
            for start, end in chosen:
                if merged and start <= merged[-1][1]:
                    merged[-1] = (merged[-1][0], end)
                else:
                    merged.append((start, end))
            reconstructed[ix, iy] = merged
    return reconstructed


def inspect_bore_chords(grid, families):
    """Compare exact horizontal dexel gaps with analytic holes, away from tangents."""
    report = {}
    for name, center in zip(HOLE_NAMES, HOLES):
        chords = []
        blocked = open_side = tested = 0
        for axis in (0, 1):
            transverse = 1 - axis
            along = center[axis] - grid.origin[axis]
            for side_index in range(grid.shape[transverse]):
                side = (
                    grid.min[transverse] + (side_index + 0.5) * grid.pitch[transverse]
                )
                offset = side + grid.origin[transverse] - center[transverse]
                if abs(offset) > HOLE_RADIUS / 2:
                    continue
                radius = math.sqrt(HOLE_RADIUS**2 - offset**2)
                for iz in range(grid.shape[2]):
                    z = grid.min[2] + (iz + 0.5) * grid.pitch[2] + grid.origin[2]
                    if not 0 < z < TOP:
                        continue
                    tested += 1
                    key = (side_index, iz) if axis == 0 else (iz, side_index)
                    runs = families[axis].get(key, ())
                    if any(start < along < end for start, end in runs):
                        blocked += 1
                        continue
                    before = max((end for _, end in runs if end <= along), default=None)
                    after = min(
                        (start for start, _ in runs if start >= along), default=None
                    )
                    if before is None or after is None:
                        open_side += 1
                        continue
                    chords.extend((before - (along - radius), (along + radius) - after))
        report[name] = {
            "tested_chords": tested,
            "bounded_clear_chords": len(chords) // 2,
            "blocked_center_chords": blocked,
            "missing_stock_shoulder_chords": open_side,
            "max_endpoint_residual_mm": max(0.0, max(chords, default=0.0)),
            "max_endpoint_overcut_mm": max(0.0, -min(chords, default=0.0)),
        }
    return report


def wall_endpoints(rectangle, axis, side):
    """Return analytic chord ends and alignment of the walls against the ray."""
    a, b, c, d, radius = rectangle
    if axis == 1:
        a, b, c, d = b, a, d, c
    if not b < side < d:
        return None
    around_corner = max(b + radius - side, side - (d - radius))
    if around_corner <= 0:
        return a, c, "straight" if d - b > 2 * radius else "corner"
    arc_width = math.sqrt(max(0.0, radius**2 - around_corner**2))
    zone = "corner" if arc_width >= radius / 2 else "near-tangent"
    return a + radius - arc_width, c - radius + arc_width, zone


def expected_walls(axis, side, z):
    """Stock-to-air or air-to-stock events in one horizontal analytic section."""
    features = [
        (
            name,
            (
                x - HOLE_RADIUS,
                y - HOLE_RADIUS,
                x + HOLE_RADIUS,
                y + HOLE_RADIUS,
                HOLE_RADIUS,
            ),
            False,
        )
        for name, (x, y) in zip(HOLE_NAMES, HOLES)
    ]
    if z > 6:
        features += [("boss", BOSS, True)]
        features += [
            ("shallow-shelf", SHALLOW, False)
            if z > 13
            else ("deep-pocket", DEEP, False)
        ]
    if z > 9:
        features += [("edge-relief", RELIEF, False)]
    if z > 11:
        features += [("keyway", KEYWAY, False)]

    width = (WIDTH, HEIGHT)[axis]
    events = []
    outer_faces = [True, True]
    for name, geometry, solid in features:
        ends = wall_endpoints(geometry, axis, side)
        if ends is None:
            continue
        lo, hi, zone = ends
        for i, (position, stock_after) in enumerate(((lo, solid), (hi, not solid))):
            if 0 < position < width:
                events.append((position, stock_after, name, geometry, solid, zone))
            elif name == "edge-relief":
                outer_faces[i] = False
    if outer_faces[0]:
        events.append((0.0, True, "land", None, True, "straight"))
    if outer_faces[1]:
        events.append((width, False, "land", None, True, "straight"))
    return sorted(events)


def inspect_walls(grid, families, tolerance):
    """Measure signed planar distance of matched horizontal stock transitions."""
    names = ("boss", "shallow-shelf", "deep-pocket", "keyway", "edge-relief")
    report = {
        name: {
            zone: {
                "expected": 0,
                "unmatched": 0,
                "extra_transitions": 0,
                "residual": {"above_tolerance": 0, "max_mm": 0.0},
                "overcut": {"above_tolerance": 0, "max_mm": 0.0},
            }
            for zone in ("straight", "corner", "near-tangent")
        }
        for name in names
    }
    z_margin = grid.pitch[2] / 2 + grid.endpoint_error + tolerance
    for axis in (0, 1):
        transverse = 1 - axis
        for iz in range(grid.shape[2]):
            z = grid.min[2] + (iz + 0.5) * grid.pitch[2] + grid.origin[2]
            if (
                not 0 < z < TOP
                or min(abs(z - surface) for surface in (0, 6, 9, 11, 13, TOP))
                <= z_margin
            ):
                continue
            for iside in range(grid.shape[transverse]):
                side = (
                    grid.min[transverse]
                    + (iside + 0.5) * grid.pitch[transverse]
                    + grid.origin[transverse]
                )
                if not 0 < side < (WIDTH, HEIGHT)[transverse]:
                    continue
                key = (iside, iz) if axis == 0 else (iz, iside)
                # A shared endpoint of two uncut intervals has no transition.
                transitions = {}
                for start, end in families[axis].get(key, ()):
                    for value, stock_after in ((start, True), (end, False)):
                        value += grid.origin[axis]
                        if value in transitions:
                            del transitions[value]
                        else:
                            transitions[value] = stock_after
                events = expected_walls(axis, side, z)
                for i, (along, stock_after, name, geometry, solid, zone) in enumerate(
                    events
                ):
                    if name not in report:
                        continue
                    stats = report[name][zone]
                    stats["expected"] += 1
                    low = (events[i - 1][0] + along) / 2 if i else -math.inf
                    high = (
                        (events[i + 1][0] + along) / 2
                        if i + 1 < len(events)
                        else math.inf
                    )
                    local = [
                        (point, after)
                        for point, after in transitions.items()
                        if low <= point < high
                    ]
                    matches = [point for point, after in local if after == stock_after]
                    stats["extra_transitions"] += len(local) - bool(matches)
                    if not matches:
                        stats["unmatched"] += 1
                        continue
                    point = min(matches, key=lambda value: abs(value - along))
                    x, y = (point, side) if axis == 0 else (side, point)
                    distance = rounded_distance(x, y, *geometry) * (1 if solid else -1)
                    entry = stats["residual" if distance >= 0 else "overcut"]
                    absolute = abs(distance)
                    if absolute > tolerance + grid.lateral_error:
                        entry["above_tolerance"] += 1
                    if absolute > entry["max_mm"]:
                        entry.update(
                            max_mm=absolute, worst_xyz_mm=(x, y, z), ray_axis=axis
                        )
    return {"excluded_distance_from_horizontal_planes_mm": z_margin, "features": report}


@dataclass
class Difference:
    rays: int = 0
    column_sum_mm: float = 0.0
    longest_column_mm: float = 0.0
    worst_xy_mm: tuple | None = None
    worst_z_intervals_mm: list | None = None

    def add(self, x, y, intervals):
        thickness = math.fsum(end - start for start, end in intervals)
        if thickness <= 0:
            return
        self.rays += 1
        self.column_sum_mm += thickness
        if thickness > self.longest_column_mm:
            self.longest_column_mm = thickness
            self.worst_xy_mm = (x, y)
            self.worst_z_intervals_mm = intervals

    def report(self, area):
        return {
            "affected_rays": self.rays,
            "sampled_mm3": self.column_sum_mm * area,
            "max_column_difference_mm": self.longest_column_mm,
            "worst_xy_mm": self.worst_xy_mm,
            "worst_z_intervals_mm": self.worst_z_intervals_mm,
        }


class Zone:
    def __init__(self):
        self.rays = 0
        self.residual = Difference()
        self.overcut = Difference()

    def report(self, area):
        return {
            "total_rays": self.rays,
            "residual": self.residual.report(area),
            "overcut": self.overcut.report(area),
        }


def inspect(grid, rays, axial_error, extra_xy_margin=0.0):
    # Signed distances are 1-Lipschitz. The full rectangular cell plus the
    # declared lateral error stays in one feature beyond this margin.
    area = math.prod(grid.pitch)
    xy_margin = math.hypot(*grid.pitch) / 2 + grid.lateral_error + extra_xy_margin
    zones = {
        name: {zone: Zone() for zone in ("raw", "interior", "boundary")}
        for name in FEATURES
    }
    for iy in range(grid.shape[1]):
        y = grid.first[1] + grid.pitch[1] * iy
        for ix in range(grid.shape[0]):
            x = grid.first[0] + grid.pitch[0] * ix
            name, top, distance = target_column(x, y)
            excess, missing = interval_differences(rays.get((ix, iy), []), top)
            raw = zones[name]["raw"]
            raw.rays += 1
            raw.residual.add(x, y, excess)
            raw.overcut.add(x, y, missing)
            zone = zones[name]["interior" if distance > xy_margin else "boundary"]
            zone.rays += 1
            zone.residual.add(x, y, trim_axial_error(excess, top, axial_error))
            zone.overcut.add(x, y, trim_axial_error(missing, top, axial_error))

    return {
        "ray_shape_xy": grid.shape,
        "pitch_xy_mm": grid.pitch,
        "sample_cell_bounds_xy_mm": grid.bounds,
        "sample_cells_cover_plate_xy": all(
            lo <= 1e-6 and hi >= side - 1e-6
            for (lo, hi), side in zip(grid.bounds, (WIDTH, HEIGHT))
        ),
        "axial_deadband_mm": axial_error,
        "lateral_boundary_margin_mm": xy_margin,
        "features": {
            name: {zone: counter.report(area) for zone, counter in counters.items()}
            for name, counters in zones.items()
        },
    }


def self_test():
    # One interior cell per feature exists on this independently specified grid.
    grid = Columns((0.25, 0.25), (0.5, 0.5), (176, 116), 0.0, 0.0)
    rays = {}
    for iy in range(grid.shape[1]):
        for ix in range(grid.shape[0]):
            _, top, _ = target_column(0.25 + ix / 2, 0.25 + iy / 2)
            if top is not None:
                rays[ix, iy] = [(0.0, top)]
    ideal = inspect(grid, rays, 0.0)
    for name in FEATURES:
        zone = ideal["features"][name]["raw"]
        assert (
            zone["residual"]["affected_rays"] == zone["overcut"]["affected_rays"] == 0
        )

    # XY and depth values below follow the fixture drawing independently of the
    # classification in target_column. Include a split overcut and a missed hole.
    rays[12, 12] = [(0, 18)]  # XY (6.25, 6.25), hole
    rays[100, 58] = [(0, 7.2)]  # XY (50.25, 29.25), deep pocket
    rays[58, 58] = [(0, 8), (10, 18)]  # XY (29.25, 29.25), boss
    rays[132, 40] = [(0, 10.9)]  # XY (66.25, 20.25), axial deadband
    rays[132, 41] = [(0, 10.4)]  # Same keyway, measurable overcut
    rays[124, 40] = [(0, 18)]  # XY (62.25, 20.25), feature boundary
    rays[164, 58] = [(0, 9), (12, 14)]  # XY (82.25, 29.25), edge relief
    result = inspect(grid, rays, 0.2)["features"]

    def check(name, zone, difference, count, volume):
        metric = result[name][zone][difference]
        assert metric["affected_rays"] == count, (name, zone, difference, metric)
        assert math.isclose(metric["sampled_mm3"], volume), metric

    check("hole-sw", "interior", "residual", 1, 4.5)
    check("deep-pocket", "interior", "residual", 1, 0.25)
    check("boss", "interior", "overcut", 1, 0.5)
    check("keyway", "interior", "overcut", 1, 0.1)
    check("keyway", "boundary", "residual", 1, 1.7)
    check("edge-relief", "interior", "residual", 1, 0.5)
    assert result["keyway"]["raw"]["overcut"]["affected_rays"] == 2
    # In slab 0, both transverse votes hold stock even though Z is empty.
    # In slab 1, one vote holds stock, so Z supplies the exact (1.3, 1.8).
    # In slab 2, two cut votes override even a full vertical interval.
    native = NativeGrid((0, 0, 0), (1, 1, 3), (1, 1, 1), (1, 1, 3), (0, 0, 0), 0, 0)
    families = (
        {(0, 0): [(0, 1)], (0, 1): [(0, 1)]},
        {(0, 0): [(0, 1)]},
        {(0, 0): [(1.3, 1.8), (2.0, 3.0)]},
    )
    assert native_majority_columns(native, families) == {(0, 0): [(0, 1), (1.3, 1.8)]}
    # X-directed section through the bowl and boss with a widened shelf and
    # larger boss, and the keyway entirely absent.
    native = NativeGrid(
        (0, 28.5, 13.5), (88, 29.5, 14.5), (1, 1, 1), (88, 1, 1), (0, 0, 0), 0, 0
    )
    section = {(0, 0): [(0, 10.9), (21.8, 36), (55, 75)]}
    walls = inspect_walls(native, (section, {}, {}), 0.05)["features"]
    assert math.isclose(walls["boss"]["corner"]["residual"]["max_mm"], 0.2)
    assert math.isclose(walls["shallow-shelf"]["straight"]["overcut"]["max_mm"], 0.1)
    assert walls["keyway"]["straight"]["unmatched"] >= 2
    print(
        "Synthetic nominal stock, wrong floor, open relief, missed hole, boss gouge, "
        "wall transitions, uncertainty cases, and majority reconstruction passed."
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("grid", type=Path, nargs="?")
    parser.add_argument("runs", type=Path, nargs="?")
    parser.add_argument(
        "--z-tolerance-mm",
        type=float,
        default=0.0,
        help="additional allowed difference at intended horizontal surfaces",
    )
    parser.add_argument("--extra-xy-margin-mm", type=float, default=0.0)
    parser.add_argument(
        "--vertical-only", action="store_true", help="use only Z rays from native stock"
    )
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return
    if args.grid is None or args.runs is None:
        parser.error("provide stock-grid.json and stock-runs.csv[.gz], or --self-test")
    if not all(map(nonnegative_finite, (args.z_tolerance_mm, args.extra_xy_margin_mm))):
        parser.error("tolerances must be nonnegative and finite")
    try:
        native = NativeGrid.load(args.grid)
        families = load_native_runs(args.runs, native)
        source = "vertical intervals"
        source_axial_margin = 0.0
        if args.vertical_only:
            rays = families[2]
        else:
            rays = native_majority_columns(native, families)
            source = "native majority on vertical columns of a filled box blank"
            # The two transverse votes resolve Z only to the nearest slab.
            source_axial_margin = native.pitch[2] / 2
        dz = native.origin[2]
        if dz:
            rays = {
                ij: [(lo + dz, hi + dz) for lo, hi in intervals]
                for ij, intervals in rays.items()
            }
        grid = native.columns()
        result = inspect(
            grid,
            rays,
            grid.endpoint_error + source_axial_margin + args.z_tolerance_mm,
            args.extra_xy_margin_mm,
        )
        result["stock_source"] = source
        result["bore_chords"] = inspect_bore_chords(native, families)
        result["wall_transitions"] = inspect_walls(
            native, families, args.z_tolerance_mm
        )
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
