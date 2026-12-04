"""Measure changes of transverse heading on a straight wall offset."""
import argparse
import csv
import json
import math
from pathlib import Path


def read(path):
    return json.loads(path.read_bytes())


def vector(a, b):
    return (b[0] - a[0], b[1] - a[1])


def dot(a, b):
    return a[0] * b[0] + a[1] * b[1]


def inspect(points, pass_range, wall, radius):
    a, b = wall
    length = math.dist(a, b)
    tangent = tuple(d / length for d in vector(a, b))
    normal = (-tangent[1], tangent[0])

    def local(point):
        delta = vector(a, [point['x'], point['y']])
        return dot(delta, tangent), dot(delta, normal)

    def near(point):
        along, offset = point
        return 0 <= along <= length and abs(offset) <= radius

    cutting = 0.0
    flips = 0
    prior = None
    max_drift = 0.0
    min_offset, max_offset = float('inf'), -float('inf')
    for i in range(pass_range['first_chord'], pass_range['last_chord'] + 1):
        from_point, to_point = points[i - 1:i + 1]
        start, end = local(from_point), local(to_point)
        if to_point['kind'] not in ('Cut', 'WallContour') or not (near(start) and near(end)):
            prior = None
            continue
        span = math.dist(start, end)
        forward, transverse = vector(start, end)
        if span <= 0 or abs(forward) < span / math.sqrt(2):
            prior = None
            continue
        cutting += span
        min_offset = min(min_offset, start[1], end[1])
        max_offset = max(max_offset, start[1], end[1])
        yaw = math.degrees(math.atan2(transverse, abs(forward)))
        max_drift = max(max_drift, abs(yaw))
        heading_sign = None if abs(yaw) < 1.0 else math.copysign(1, yaw)
        if prior is not None and heading_sign is not None and prior != heading_sign:
            flips += 1
        prior = heading_sign
    return dict(wall_cut_mm=cutting, transverse_reversals=flips,
                reversals_per_m=1000 * flips / cutting if cutting else None,
                max_yaw_deg=max_drift, min_offset_mm=min_offset if cutting else None,
                max_offset_mm=max_offset if cutting else None)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    for name in ('dump', 'plan', 'metrics', 'output'):
        cli.add_argument(name, type=Path)
    args = cli.parse_args()
    dump = read(args.dump)
    edges = [
        (a, b) for ring in dump['section']['wall_offset_polylines']
        for a, b in zip(ring, ring[1:] + ring[:1])
        if abs(b[1] - a[1]) > abs(b[0] - a[0]) and
        math.dist(a, b) >= 2 * dump['tool_radius']
    ]
    wall = max(edges, key=lambda edge: (edge[0][0] + edge[1][0], math.dist(*edge)))
    points = read(args.plan)['after_path']
    metric = next(row['after'] for row in read(args.metrics)['levels'] if row['level'] == dump['level'])
    rows = []
    for index, entry in enumerate(metric['orderliness']['passes'], 1):
        result = inspect(points, entry, wall, dump['tool_radius'])
        rows.append(dict(pass_number=index, family=entry['family'],
                         cut_mm=entry['cutting_mm'], **result))
    with args.output.open('w', newline='') as stream:
        csv_writer = csv.DictWriter(stream, fieldnames=rows[0], lineterminator='\n')
        csv_writer.writeheader()
        csv_writer.writerows(rows)
    print(f'Wall segment {wall}. Full in-cut reversals per metre '
          f'{1000 * metric["in_cut_reversals"] / metric["lateral_cut_mm"]:.3f}.')


if __name__ == '__main__':
    main()
