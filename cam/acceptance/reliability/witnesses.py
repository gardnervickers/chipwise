"""Independent analytic material witnesses and nominal flute sweep checks."""
from dataclasses import dataclass
from itertools import product
import math

import numpy as np
from scipy.spatial import cKDTree

from geometry import (bounds, floor_height, profile_distance,
                      rotate_x, sector_distance, top_height)
from nc import trajectory

SPACING = .10
GRID = .70
FLOOR_BAND = .045
WALL_BAND = .12
RADIAL_SLACK = .08
TOOLS = {
    # Diameter, flute length, profile, included drill point angle.
    "em3": (3., 9., "flat", None),
    "em4": (4., 12., "flat", None),
    "em6": (6., 22., "flat", None),
    "bm3": (3., 10., "ball", None),
    "bm6": (6., 18., "ball", None),
    "drill5": (5., 32., "drill", 118.),
}


@dataclass
class WitnessGroup:
    kind: str
    name: str
    points: np.ndarray
    operations: tuple
    unreachable_excluded: int = 0


def grid2(x, y, spacing):
    a, b = np.meshgrid(np.arange(x[0], x[1] + 1e-6, spacing),
                       np.arange(y[0], y[1] + 1e-6, spacing))
    return np.column_stack((a.ravel(), b.ravel()))


def chart_grid(case, feature, step):
    box = bounds(case)
    corners = rotate_x(list(product(*box.T)), feature.get("index", 0))
    lo, hi = corners.min(axis=0), corners.max(axis=0)
    return grid2((lo[0] + step / 2, hi[0]), (lo[1] + step / 2, hi[1]), step)


def sector_points(feature, radius, inset, step):
    cx = feature["xy"][0]
    half_x, half_deg = np.array(feature["size"]) / 2
    margin_deg = math.degrees(inset / radius)
    angle_step = math.degrees(step / radius)
    if half_x <= inset or half_deg <= margin_deg:
        return np.empty((0, 3))
    x, angle = np.meshgrid(np.arange(cx - half_x + inset, cx + half_x - inset + 1e-6, step),
                           np.arange(feature["angle"] - half_deg + margin_deg,
                                     feature["angle"] + half_deg - margin_deg + 1e-6, angle_step))
    xy = np.column_stack((x.ravel(), angle.ravel()))
    return rotate_x(np.column_stack((xy[:, 0], np.zeros(len(xy)), np.full(len(xy), radius))), xy[:, 1])


def cutter_radius(tool, elevation):
    diameter, _, kind, angle = TOOLS[tool]
    radius = diameter / 2
    h = np.maximum(elevation, 0)
    if kind == "ball":
        return np.sqrt(np.maximum(radius**2 - (radius - np.minimum(h, radius))**2, 0))
    if kind == "drill":
        return np.minimum(radius, h * math.tan(math.radians(angle / 2)))
    return np.full_like(h, radius)


def floor_probes(case, feature, operations, last):
    op = case["operations"][last]
    tool = op["tool"]
    radius = TOOLS[tool][0] / 2
    shape = feature["shape"]
    leave = op["params"].get("leaveFloors", 0)
    walls = op["params"].get("leaveWalls", 0)
    excluded = 0
    if shape == "sector":
        points = sector_points(feature, feature["floor"] + leave + .075,
                               radius + walls + .50, GRID)
    elif shape == "bore":
        _, _, _, angle = TOOLS[tool]
        local_z = np.linspace(feature["floor"] + .08, top_height(case, feature) - .25, 10)
        radius_at_tip = radius if feature["floor"] <= bounds(case)[0, 2] and case["family"] != "indexed" else None
        points = []
        for z in local_z:
            r = radius_at_tip if radius_at_tip is not None else min(radius, (z-feature["floor"])*math.tan(math.radians(angle/2)))
            # The drill envelope is defined by the programmed tip; model the
            # cone explicitly when the drawing is a blind cylindrical bore.
            spokes = max(4, math.ceil(2 * math.pi * r / GRID))
            angles = np.arange(spokes) * 2 * math.pi / spokes
            r = max(0., r - .20)
            x, y = feature["xy"]
            points.extend(zip(x + r * np.cos(angles), y + r * np.sin(angles),
                              np.full(spokes, z)))
        points = rotate_x(points, -feature.get("index", 0))
    else:
        xy = chart_grid(case, feature, GRID)
        curved = shape in {"dish", "trough"} or "slope" in feature
        inset = radius + .35 if curved else .50 + walls
        xy = xy[profile_distance(feature, xy) <= -inset]
        if not curved and len(xy):
            # A sharp interior corner may be within the opening and still
            # outside the cutter-radius offset. Bracket possible centres on a
            # tighter grid. Exclude only if even the permissive bound misses.
            fine = chart_grid(case, feature, .14)
            valid = fine[profile_distance(feature, fine) <= -radius - walls + .10]
            if len(valid):
                d, _ = cKDTree(valid).query(xy)
                reachable = d <= radius + .10
                excluded = int((~reachable).sum())
                xy = xy[reachable]
        band = .10 if curved else FLOOR_BAND
        points = rotate_x(np.column_stack((xy, floor_height(feature, xy) + leave + band)),
                          -feature.get("index", 0))
    return WitnessGroup("coverage", feature["name"], points, tuple(operations), excluded)


def flank_probes(case, feature, active):
    """Place interior guards close to floors and at the outside of each trim."""
    if feature["shape"] == "sector":
        depth = sector_points(feature, feature["floor"] - .06, 1.25, 1.1)
        radius = case["blank"][1] - .12
        candidates = []
        for r in (feature["floor"] + .30, (feature["floor"] + radius) / 2, radius):
            x = np.arange(feature["xy"][0] - feature["size"][0] / 2 - .6,
                          feature["xy"][0] + feature["size"][0] / 2 + .7, .35)
            delta = feature["size"][1] / 2 + math.degrees(.42 / r)
            angle = np.linspace(feature["angle"] - delta, feature["angle"] + delta,
                                math.ceil(2 * math.radians(delta) * r / .35) + 1)
            xx, aa = np.meshgrid(x, angle)
            points = rotate_x(np.column_stack((xx.ravel(), np.zeros(xx.size), np.full(xx.size, r))), aa.ravel())
            distance = sector_distance(feature, points)
            candidates.append(points[(distance >= WALL_BAND + .02) & (distance < .66)])
        return np.concatenate((depth, *candidates))
    xy = chart_grid(case, feature, .42)
    d = profile_distance(feature, xy)
    floor = floor_height(feature, xy)
    top = top_height(case, feature)
    depth = (d <= -.25)
    surface = np.column_stack((xy[depth], floor[depth] - .065)) if active else np.column_stack(
        (xy[depth], (floor[depth] + top) / 2))
    sides = (d >= WALL_BAND + .025) & (d <= .55)
    # Set the guard height from the lower boundary in the interior, avoiding
    # evaluation of a curved floor outside its opening.
    wall_heights = [top - (top - feature["floor"]) * f for f in (.15, .5, .85)]
    walls = [np.column_stack((xy[sides], np.full(sides.sum(), z))) for z in wall_heights]
    return rotate_x(np.concatenate((surface, *walls)), -feature.get("index", 0))


def guards(case, active):
    lo, hi = bounds(case)
    grid = np.meshgrid(*(np.arange(a + .43, b, 2.) for a, b in zip(lo, hi)))
    points = np.column_stack([axis.ravel() for axis in grid])
    if case["family"] == "wrapped":
        points = points[np.linalg.norm(points[:, 1:], axis=1) < case["blank"][1] - .08]
    groups = [points]
    for feature in case["features"]:
        groups.append(flank_probes(case, feature, feature["name"] in active))
    points = np.concatenate(groups)
    points = points[((points > lo + .001) & (points < hi - .001)).all(axis=1)]
    void = np.zeros(len(points), dtype=bool)
    for feature in case["features"]:
        if feature["name"] in active:
            # Exclude a tolerance band on both sides of the design surface.
            rotated = rotate_x(points, feature.get("index", 0))
            if feature["shape"] == "sector":
                void |= ((sector_distance(feature, points) <= WALL_BAND)
                         & (np.linalg.norm(points[:, 1:], axis=1) >= feature["floor"] - FLOOR_BAND))
            else:
                floor = floor_height(feature, rotated[:, :2])
                void |= ((profile_distance(feature, rotated[:, :2]) <= WALL_BAND)
                         & (rotated[:, 2] >= floor - FLOOR_BAND)
                         & (rotated[:, 2] <= top_height(case, feature) + .001))
    return WitnessGroup("protection", "stock, islands, unrequested features", points[~void], ())


def allowance_probes(case, feature, index):
    params = case["operations"][index]["params"]
    floor_allow = params.get("leaveFloors", 0)
    wall_allow = params.get("leaveWalls", 0)
    if max(floor_allow, wall_allow) <= WALL_BAND or feature["shape"] not in {"slot", "pocket"}:
        return None
    xy = chart_grid(case, feature, .43)
    distance = profile_distance(feature, xy)
    floor = floor_height(feature, xy)
    top = top_height(case, feature)
    pieces = []
    if floor_allow > WALL_BAND:
        near_floor = distance < -.30
        pieces.append(np.column_stack((xy[near_floor], floor[near_floor] + floor_allow - .065)))
    if wall_allow > WALL_BAND:
        near_wall = (distance < -.02) & (distance > -wall_allow + .07)
        pieces.append(np.column_stack((xy[near_wall], (top + floor[near_wall]) / 2)))
    if not len(pieces):
        return None
    xyz = rotate_x(np.concatenate(pieces), -feature.get("index", 0))
    return WitnessGroup("allowance", feature["name"] + f" before op {index + 1}", xyz, (index,))


def make_probes(case):
    active = {}
    for index, op in enumerate(case["operations"]):
        for name in op["features"]:
            active.setdefault(name, []).append(index)
    groups = []
    for feature in case["features"]:
        indices = active.get(feature["name"])
        if indices:
            finished = floor_probes(case, feature, indices, indices[-1])
            groups.append(finished)
            earlier = tuple(range(indices[0]))
            if earlier and len(finished.points):
                groups.append(WitnessGroup("order", feature["name"] + " before its first op",
                                           finished.points, earlier))
            for index in indices:
                extra = allowance_probes(case, feature, index)
                if extra:
                    groups.append(extra)
    return [*groups, guards(case, active)]


def pose_batches(moves, origin, radius, stock_bounds, cutter_radius_mm, flute):
    """Nominal sampled tips in one file's model datum."""
    poses, angles, lines = [], [], []
    lo, hi = stock_bounds
    for move in moves:
        _, count = trajectory(move, radius, SPACING)
        if count > 100_000:
            raise ValueError("NC interval exceeds the witness sampling budget")
        a, b = np.array(move.a), np.array(move.b)
        u = np.linspace(0, 1, count + 1)
        xyz = a + u[:, None] * (b - a)
        angle = move.a_angle + u * (move.b_angle - move.a_angle)
        tip_model = rotate_x(xyz, -angle) + origin
        # Trim only when no part of the modeled cutter could reach the blank.
        # In a rotary setup its shaft can point any direction in the YZ plane.
        margin = [cutter_radius_mm, cutter_radius_mm + (flute if radius else 0), .05 + (flute if radius else 0)]
        valid = ((tip_model >= lo - [margin[0], margin[1], flute]).all(axis=1)
                 & (tip_model <= hi + margin).all(axis=1))
        if valid.any():
            poses.append(tip_model[valid])
            angles.append(angle[valid])
            lines.append(np.full(int(valid.sum()), move.block.line))
        if len(poses) >= 256:
            yield np.concatenate(poses), np.concatenate(angles), np.concatenate(lines)
            poses, angles, lines = [], [], []
    if poses:
        yield np.concatenate(poses), np.concatenate(angles), np.concatenate(lines)


def sweep(case, grouped, origin, groups):
    """Compare actual posted feeds with independent material witnesses.

    Rejected probes are pruned only by a bounding sphere of the measured
    cutting envelope. The subsequent height/profile test uses the actual
    nominal orientation of each sampled pose.
    """
    points = np.concatenate([group.points for group in groups])
    group_i = np.repeat(np.arange(len(groups)), [len(group.points) for group in groups])
    tree = cKDTree(points)
    first = np.zeros(len(points), dtype=np.int64)
    hit_groups = {}
    is_coverage = np.array([group.kind == "coverage" for group in groups])[group_i]
    box = bounds(case)
    rotary = case["family"] in {"indexed", "wrapped"}
    radius = math.hypot(*np.maximum(abs(box[:, 1]), abs(box[:, 2]))) if rotary else 0.
    for i, moves in grouped.items():
        tool = case["operations"][i]["tool"]
        diameter, flute, _, _ = TOOLS[tool]
        cut_r = diameter / 2
        eligible = np.array([not group.operations or i in group.operations for group in groups])[group_i]
        for tips, angles, lines in pose_batches(moves, origin, radius, box, cut_r, flute):
            cut_heights = np.full(len(tips), flute)
            if not rotary:
                cut_heights = np.minimum(cut_heights, np.maximum(0., box[1, 2] - tips[:, 2] + .01))
            centers = tips + rotate_x(np.column_stack((np.zeros((len(tips), 2)), cut_heights / 2)), -angles)
            radii = np.hypot(cut_r + RADIAL_SLACK, cut_heights / 2) + .001
            neighbours = tree.query_ball_point(centers, radii, return_sorted=False)
            size = np.fromiter((len(row) for row in neighbours), dtype=int, count=len(tips))
            if not size.sum():
                continue
            pose_i = np.repeat(np.arange(len(tips)), size)
            target_i = np.concatenate([row for row in neighbours if row]).astype(int)
            pending = eligible[target_i] & ((first[target_i] == 0) | is_coverage[target_i])
            pose_i, target_i = pose_i[pending], target_i[pending]
            if not len(target_i):
                continue
            delta = rotate_x(points[target_i] - tips[pose_i], angles[pose_i])
            radial = np.hypot(delta[:, 0], delta[:, 1])
            h = delta[:, 2]
            coverage = is_coverage[target_i]
            touches = ((h >= np.where(coverage, -.001, .009)) & (h <= flute)
                       & (radial <= cutter_radius(tool, h) + np.where(coverage, RADIAL_SLACK, -.022)))
            target_i, pose_i = target_i[touches], pose_i[touches]
            group_ids = set(group_i[target_i].tolist())
            hit_groups.setdefault(i, set()).update(group_ids)
            # np.minimum.at preserves the earliest posting line across
            # multiple poses of the same NC block, independent of kd ordering.
            incoming = np.full(len(points), np.iinfo(np.int64).max)
            np.minimum.at(incoming, target_i, lines[pose_i])
            hit = incoming < np.iinfo(np.int64).max
            new = hit & (first == 0)
            first[new] = incoming[new]
    result = []
    offset = 0
    for group in groups:
        count = len(group.points)
        values = first[offset:offset+count]
        related = [i + 1 for i, ids in hit_groups.items() if len(result) in ids]
        hit = values > 0
        evidence = np.flatnonzero(~hit if group.kind == "coverage" else hit)[:6]
        result.append(dict(kind=group.kind, name=group.name, samples=count,
                           hit=int(hit.sum()), unreachable_excluded=group.unreachable_excluded,
                           operations=related, witnesses=[
                               {"point_model": np.round(group.points[j], 4).tolist(),
                                "line": int(values[j]) or None} for j in evidence]))
        offset += count
    return result


def engagement_proxy(case, grouped, origin):
    """Measure fresh-stock circumferential occupancy at one flat-cutter slice.

    This estimates discrete engagement angle as the cutter advances. It does
    not estimate radial width, axial changes or a force/load limit. The
    independent raster starts as the exact rectangular blank at this Z plane.
    """
    if case["family"] not in {"prismatic", "tight"}:
        return {"state": "unavailable", "reason": "One XY slice cannot measure indexed, wrapped or freeform engagement"}
    if any(TOOLS[spec["tool"]][2] != "flat" for spec in case["operations"]):
        return {"state": "unavailable", "reason": "The fixed flat-cutter slice proxy does not handle mixed tool profiles"}
    if not any(grouped.values()):
        return {"state": "unavailable", "reason": "No qualifying posted feed"}
    h, step, rays = -.4, .15, 36
    length, width, _ = case["blank"]
    grid = np.ones((math.ceil(length / step), math.ceil(width / step)), dtype=bool)
    theta = np.linspace(0, 2 * math.pi, rays, endpoint=False)
    percentages = []
    last_key = None
    for i, moves in grouped.items():
        diameter, flute, _, _ = TOOLS[case["operations"][i]["tool"]]
        r = diameter / 2.
        extent = math.ceil(r / step)
        offsets = np.arange(-extent, extent + 1)
        dx, dy = np.meshgrid(offsets, offsets)
        keep = (dx * dx + dy * dy) * step**2 <= r**2
        disk = np.column_stack((dx[keep], dy[keep]))
        ring = np.rint((r - step / 2) * np.column_stack((np.cos(theta), np.sin(theta))) / step).astype(int)
        angles = []
        for move in moves:
            a, b = np.asarray(move.a) + origin, np.asarray(move.b) + origin
            if min(a[2], b[2]) > h or max(a[2], b[2]) + flute < h:
                continue
            count = max(1, math.ceil(math.dist(a, b) / (step * 1.5)))
            samples = np.linspace(a, b, count + 1)
            samples = samples[(samples[:, 2] <= h) & (samples[:, 2] + flute >= h)]
            for xy in np.floor(samples[:, :2] / step).astype(int):
                key = (i, *xy)
                if key == last_key:
                    continue
                last_key = key
                indices = ring + xy
                valid = ((indices >= 0) & (indices < grid.shape)).all(axis=1)
                circumference = int(grid[tuple(indices[valid].T)].sum())
                if circumference and math.dist(a[:2], b[:2]) > .005:
                    angles.append(circumference * 360. / rays)
                indices = disk + xy
                valid = ((indices >= 0) & (indices < grid.shape)).all(axis=1)
                grid[tuple(indices[valid].T)] = False
        percentages.append({"operation": i + 1, "nonzero_sample_count": len(angles),
                            "p95_uncut_arc_deg": round(float(np.quantile(angles, .95)), 3) if angles else None,
                            "max_uncut_arc_deg": max(angles, default=None)})
    return {"state": "measured", "plane_model_z_mm": h, "raster_pitch_mm": step,
            "angle_step_deg": 360 / rays, "samples": percentages,
            "reason": "Discrete uncut circumference before nominal flat cutter occupancy at one stock slice"}
