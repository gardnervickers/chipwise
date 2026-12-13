"""Compare registered posted excess and check circular STEP coupons analytically."""

import argparse
import csv
import itertools
import math


def read_voxels(path):
    with open(path, newline="") as file:
        return {int(row["index"]): row for row in csv.DictReader(file)}


def center(row):
    return tuple(float(row[axis]) for axis in ("x", "y", "z"))


def cell(point, origin, pitch):
    return tuple(round((p - zero) / step) for p, zero, step in zip(point, origin, pitch))


def supports(point, original, origin, pitch, tolerance):
    key = cell(point, origin, pitch)
    radii = [math.ceil(tolerance / step + 0.5) for step in pitch]
    for offset in itertools.product(*(range(-n, n + 1) for n in radii)):
        neighbor = original.get(tuple(a + b for a, b in zip(key, offset)))
        if neighbor is None:
            continue
        # Distance to the old voxel envelope rather than its centre. This is
        # an approximation at the native replay pitch, not a ray-distance proof.
        distance = math.hypot(*(max(0, abs(p - q) - step / 2)
                                for p, q, step in zip(point, neighbor, pitch)))
        if distance <= tolerance + 1e-12:
            return True
    return False


def clearances(point, floor_radius):
    """Exact clearances to the cone wall and pocket floor in part coordinates."""
    x, y, z = point
    slope = (13.0 - floor_radius) / 12.0
    wall = (floor_radius + slope * (z - 5.0) - math.hypot(x, y)) / math.hypot(1, slope)
    return wall, z - 5.0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before")
    parser.add_argument("after")
    parser.add_argument("--pitch", type=float, nargs=3, required=True)
    parser.add_argument("--tolerance", type=float, default=0.1)
    parser.add_argument("--floor-radius", type=float, choices=(2.0, 9.0))
    parser.add_argument("--radial-leave", type=float, default=0.30)
    parser.add_argument("--bottom-leave", type=float, default=0.20)
    args = parser.parse_args()
    before = read_voxels(args.before)
    after = read_voxels(args.after)
    if not before and not after:
        print("No excess voxels in either crop.")
        return
    points = before or after
    origin = center(next(iter(points.values())))
    pitch = args.pitch
    assert all(math.isfinite(step) and step > 0 for step in pitch)
    assert math.isfinite(args.tolerance) and args.tolerance > 0
    volume = math.prod(pitch)
    for voxels in (before, after):
        for row in voxels.values():
            assert math.isclose(float(row["voxel_mm3"]), volume)
            point = center(row)
            assert all(math.isclose(p, zero + step * i, abs_tol=1e-8)
                       for p, zero, step, i in zip(point, origin, pitch, cell(point, origin, pitch)))
    for index in before.keys() & after.keys():
        assert center(before[index]) == center(after[index])
    original = {cell(center(row), origin, pitch): center(row) for row in before.values()}
    gained = [after[i] for i in sorted(after.keys() - before.keys())]
    lost = before.keys() - after.keys()
    unsupported = [r for r in gained if not supports(center(r), original, origin, pitch,
                                                      args.tolerance)]
    print(f"Added {len(gained)} voxels ({len(gained) * volume:.6f} mm³), "
          f"removed {len(lost)} ({len(lost) * volume:.6f} mm³).")
    if unsupported:
        largest = max(unsupported, key=lambda r: float(r["distance_mm"]))
        witness = f"deepest at {center(largest)}, {largest['distance_mm']} mm from target"
    else:
        witness = "no witness"
    print(f"{len(unsupported)} added centres are farther than {args.tolerance:.3f} mm "
          f"from the original excess cell envelopes ({witness}).")
    if args.floor_radius is not None:
        wall_leave = args.radial_leave / math.hypot(1.0, (13.0 - args.floor_radius) / 12.0)
        beyond = []
        for row in unsupported:
            wall, floor = clearances(center(row), args.floor_radius)
            extra = min(wall - wall_leave, floor - args.bottom_leave)
            if extra > args.tolerance:
                beyond.append((extra, center(row)))
        deepest = max(beyond, default=None)
        print(f"Of these, {len(beyond)} centres newly exceed analytic wall and floor leave by "
              f"more than {args.tolerance:.3f} mm (maximum and witness: {deepest}).")


if __name__ == "__main__":
    main()
