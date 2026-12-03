#!/usr/bin/env python3
"""Solve and illustrate the mixed-boundary obstruction on the straight-band fixture."""

import argparse
import json
import math
from pathlib import Path
from statistics import median
from time import perf_counter


def rectangle(rings):
    (ring,) = rings
    xs, ys = (sorted(set(coords)) for coords in zip(*ring))
    if len(xs) != 2 or len(ys) != 2 or len(ring) != 4:
        raise ValueError("the witness requires a rectangular stock band")
    return xs[0], xs[1], ys[0], ys[1]


def solve(xs, ys, active, pitch):
    """Five-point Poisson stencil, zero in C, reflection at the wall."""
    width = len(xs)
    size = width * len(ys)
    stencil = []
    for i, inside in enumerate(active):
        if inside:
            up = i + width if i + width < size else i - width
            stencil.append((i, i - 1, i + 1, i - width, up))
    current = [0.0] * size
    updated = current.copy()
    started = perf_counter()
    for iteration in range(1, 16001):
        change = 0.0
        for i, left, right, down, up in stencil:
            value = 0.25 * (pitch**2 + current[left] + current[right] + current[down] + current[up])
            updated[i] = value
            change = max(change, abs(value - current[i]))
        current, updated = updated, current
        if change <= pitch**2 * 1e-7:
            return current, iteration, (perf_counter() - started) * 1000
    raise RuntimeError("diagnostic solve reached its iteration cap")


def grid(x0, x1, y0, wall, radius, divisions):
    pitch = radius / divisions
    middle = (x0 + x1) / 2
    across = math.ceil((x1 + radius - middle) / pitch) + 1
    below = math.ceil((wall - y0 + radius) / pitch) + 1
    xs = [middle + i * pitch for i in range(-across, across + 1)]
    ys = [wall + j * pitch for j in range(-below, 1)]
    active = [math.hypot(max(x0 - x, x - x1, 0), max(y0 - y, 0)) < radius
              for y in ys for x in xs]
    return xs, ys, active, pitch


def interpolated_edges(xs, ys, values, level):
    width = len(xs)
    for j, (ya, yb) in enumerate(zip(ys, ys[1:])):
        for i, (xa, xb) in enumerate(zip(xs, xs[1:])):
            k = j * width + i
            corners = [(xa, ya, values[k]), (xb, ya, values[k + 1]),
                       (xb, yb, values[k + width + 1]), (xa, yb, values[k + width])]
            hits = []
            for (x0, y0, u0), (x1, y1, u1) in zip(corners, corners[1:] + corners[:1]):
                if (u0 < level) != (u1 < level):
                    t = (level - u0) / (u1 - u0)
                    hits.append((x0 + t * (x1 - x0), y0 + t * (y1 - y0)))
            if len(hits) == 2:
                yield hits
            elif hits:
                raise ValueError("unexpected saddle in the diagnostic strip")


def draw(destination, domain, band, wall, radius, fine):
    x0, x1, y0, y1 = band
    xs, ys, values = fine
    maximum = max(values)
    horizontal = x1 - x0 + 4 * radius
    unit = 900 / horizontal
    origin = x0 - 2 * radius
    top = y1 + radius * 0.8

    def point(x, y):
        return 30 + (x - origin) * unit, 80 + (top - y) * unit

    def pair(x, y):
        px, py = point(x, y)
        return f"{px:.3f} {py:.3f}"

    def rectangle_at(x, y, dx, dy, fill):
        px, py = point(x, y + dy)
        return (f'<rect x="{px}" y="{py}" width="{dx * unit}" height="{dy * unit}" '
                f'fill="{fill}"/>')

    arc = radius * unit
    path = (f'M {pair(x0 - radius, wall)} L {pair(x0 - radius, y0)} '
            f'A {arc} {arc} 0 0 0 {pair(x0, y0 - radius)} L {pair(x1, y0 - radius)} '
            f'A {arc} {arc} 0 0 0 {pair(x1 + radius, y0)} L {pair(x1 + radius, wall)} Z')
    svg = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="960" height="408" viewBox="0 0 960 408">',
        '<title>Open Poisson fronts on the straight band hit the wall normally</title>',
        '<rect width="960" height="408" fill="white"/>',
        '<g font-family="sans-serif" fill="#162537">',
        '<text x="30" y="34" font-size="22" font-weight="bold">Open fronts end on the legal centre wall</text>',
        '<text x="30" y="61" font-size="15">A positive level has two wall endpoints. The tangent extension at either end leaves the domain.</text>',
        rectangle_at(origin, wall, horizontal, top - wall, "#fce7e4"),
        f'<path d="M {" L ".join(pair(x, y) for x, y in domain)} Z" '
        'fill="#edf3f7" stroke="#9aabba" stroke-width="1.2"/>',
        f'<path d="{path}" fill="#d1e9e8" stroke="#658e96" stroke-width="1.5"/>',
        f'<path d="M {pair(x0,y0)} L {pair(x1,y0)} L {pair(x1,y1)} L {pair(x0,y1)} Z" '
        'fill="none" stroke="#a56949" stroke-dasharray="6 4" stroke-width="1.3"/>',
        f'<path d="M {pair(min(x for x, y in domain if y == wall),wall)} '
        f'L {pair(max(x for x, y in domain if y == wall),wall)}" stroke="#263957" stroke-width="2"/>',
        '<defs><marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" '
        'markerWidth="7" markerHeight="7" orient="auto-start-reverse">'
        '<path d="M 0 0 L 10 5 L 0 10 z" fill="#ad2f2a"/></marker></defs>',
    ]
    witnesses = []
    for fraction, colour in [(0.24, "#5488a8"), (0.46, "#105388"), (0.69, "#5488a8")]:
        pieces = list(interpolated_edges(xs, ys, values, fraction * maximum))
        ends = sorted({x for piece in pieces for x, y in piece if y == wall})
        if len(ends) != 2:
            raise ValueError("expected two wall intersections")
        commands = ' '.join(f'M {pair(*a)} L {pair(*b)}' for a, b in pieces)
        svg.append(f'<path d="{commands}" fill="none" stroke="{colour}" stroke-width="2.4"/>')
        witnesses.append([round(x, 4) for x in ends])
        if fraction == 0.46:
            for x in ends:
                px, py = point(x, wall)
                svg.append(f'<circle cx="{px}" cy="{py}" r="4" fill="#105388"/>')
                svg.append(f'<path d="M {pair(x,wall)} L {pair(x,wall+0.6*radius)}" '
                           'stroke="#ad2f2a" stroke-width="2.5" marker-end="url(#arrow)"/>')
    for x, y, label in [
        (x0 + 0.22 * (x1 - x0), wall + 0.62 * radius, "Centres outside D"),
        (x0 + 0.39 * (x1 - x0), wall + 0.28 * radius, "Legal centre wall"),
        (x0 + 0.2 * (x1 - x0), wall - 0.32 * radius, "A (active centres)"),
        (x0 + 0.36 * (x1 - x0), y0 - 1.23 * radius, "C (stock-cleared centres)"),
    ]:
        px, py = point(x, y)
        svg.append(f'<text x="{px}" y="{py}" font-size="15">{label}</text>')
    svg.extend([
        '<text x="30" y="366" font-size="14">Dashed brown marks the removable stock. Teal outlines the interface between A and C.</text>',
        '<text x="30" y="388" font-size="14">Blue curves show illustrative Poisson levels. Red arrows show tangents that leave D.</text>',
        '</g></svg>',
    ])
    destination.write_text('\n'.join(svg) + '\n')
    return witnesses


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("picture", type=Path)
    parser.add_argument("--witness-dir", type=Path)
    args = parser.parse_args()
    source = json.loads(args.fixture.read_text())
    section = source["section"]
    band = rectangle(section["removable_polylines"])
    x0, x1, y0, y1 = band
    radius = source["tool_radius"]
    (domain,) = section["centre_domain_polylines"]
    wall = max(y for _, y in domain)
    wall_x = [x for x, y in domain if y == wall]
    if not min(wall_x) < x0 - radius < x1 + radius < max(wall_x) or not y0 < wall < y1:
        raise ValueError("centre wall does not cross the whole active strip")
    coarse = grid(x0, x1, y0, wall, radius, 4)
    runs = [solve(*coarse) for _ in range(5)]
    fine = grid(x0, x1, y0, wall, radius, 16)
    values, fine_iterations, fine_ms = solve(*fine)
    ends = draw(args.picture, domain, band, wall, radius, (fine[0], fine[1], values))
    if args.witness_dir is not None:
        args.witness_dir.mkdir(parents=True, exist_ok=True)
        x = ends[1][0]
        points = [
            {"x": x, "y": y, "z_chart_depth": source["depth"], "kind": "Cut"}
            for y in [wall, wall + 0.6 * radius]
        ]
        artifact = {"after_path": points, "plan_wall_ms": 0.0}
        (args.witness_dir / "level-0-after.json").write_text(json.dumps(artifact) + "\n")
    print(json.dumps({
        "wall_y_mm": wall,
        "active_centre_depth_mm": wall - y0 + radius,
        "stepover_mm": source["stepover"],
        "coarse_pitch_mm": coarse[-1],
        "coarse_iterations": runs[0][1],
        "coarse_solves": len(runs),
        "coarse_median_ms_per_solve": round(median(ms for _, _, ms in runs), 2),
        "fine_pitch_mm": fine[-1],
        "fine_iterations": fine_iterations,
        "fine_ms": round(fine_ms, 2),
        "levels_as_fraction_of_max": [0.24, 0.46, 0.69],
        "fine_wall_intersections_x_mm": ends,
    }, indent=2))


if __name__ == "__main__":
    main()
