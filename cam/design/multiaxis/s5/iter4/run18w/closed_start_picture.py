"""Plot the first closed level and measure half-turn symmetry of its input."""

import argparse
import json
from math import hypot
from pathlib import Path
import re


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("level", type=Path)
    parser.add_argument("trace", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()

    dump = json.loads(args.level.read_text())
    section = dump["section"]
    match = re.search(
        r"^wavefront contour level=\S+ closed=true points=(\[.*\])$",
        args.trace.read_text(),
        re.MULTILINE,
    )
    if match is None:
        parser.error("no closed level in the wavefront trace")
    front = json.loads(match[1])

    stock = [p for ring in section["stock_polylines"] for p in ring]
    low, high = zip(*[(min(axis), max(axis)) for axis in zip(*stock)])
    centre = [(lo + hi) / 2 for lo, hi in zip(low, high)]
    cx, cy = centre
    print(f"Symmetry centre {centre}. Source path has {len(dump['before_path'])} points.")
    for name, rings in section.items():
        if not name.endswith("_polylines") or not rings:
            continue
        points = [p for ring in rings for p in ring]
        residual = max(
            min(hypot(x + u - 2 * cx, y + v - 2 * cy) for u, v in points)
            for x, y in points
        )
        print(f"{name}: maximum opposite vertex mismatch {residual:.3g} mm")

    domain = [p for ring in section["centre_domain_polylines"] for p in ring]
    span_x, span_y = [max(axis) - min(axis) for axis in zip(*domain)]
    scale = min(620 / span_x, 480 / span_y)

    def view(p):
        return 360 + (p[0] - cx) * scale, 334 - (p[1] - cy) * scale

    def data(rings):
        return " ".join(
            "M " + " L ".join(f"{x:.3f} {y:.3f}" for x, y in map(view, ring)) + " Z"
            for ring in rings
        )

    def style(name, fill, stroke, width):
        return (
            f'<path d="{data(section[name])}" fill="{fill}" fill-rule="evenodd"'
            f' stroke="{stroke}" stroke-width="{width}"/>'
        )

    # A diametric pair illustrates the symmetry. It supplies no planner start.
    crossings = []
    for (x, y), (u, v) in zip(front, front[1:] + front[:1]):
        if (y > cy) != (v > cy):
            crossings.append(x + (u - x) * (cy - y) / (v - y))
    station = max(crossings)
    sx, sy = view((station, cy))
    ox, oy = view((2 * cx - station, cy))
    mx, my = view(centre)
    elements = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="720" height="650" viewBox="0 0 720 650">',
        '<title>Convex band first wavefront and its half-turn symmetry</title>',
        '<rect width="720" height="650" fill="#fff"/>',
        '<g font-family="sans-serif" fill="#162537">',
        '<text x="38" y="39" font-size="24" font-weight="bold">The first wavefront has no unique start</text>',
        '<text x="38" y="66" font-size="15">Coupon b has no prior tool pose. A half-turn exchanges every pair of opposite stations.</text>',
        style("centre_domain_polylines", "#e6eef2", "#798e99", "1.6"),
        style("removable_polylines", "#f5e7c4", "#a36c39", "1"),
        style("protected_polylines", "#f1d9d5", "#ac776f", "1"),
        f'<path d="{data([front])}" fill="none" stroke="#146675" stroke-width="3"/>',
        f'<path d="M {ox:.3f} {oy:.3f} L {sx:.3f} {sy:.3f}" stroke="#7e4a4a" stroke-dasharray="5 5"/>',
        f'<circle cx="{mx:.3f}" cy="{my:.3f}" r="4" fill="#7e4a4a"/>',
        f'<text x="{mx:.3f}" y="{my + 25:.3f}" text-anchor="middle" font-size="14">Fixed point</text>',
        f'<text x="{mx:.3f}" y="{my + 46:.3f}" text-anchor="middle" font-size="12">Inside protected material</text>',
        f'<circle cx="{sx:.3f}" cy="{sy:.3f}" r="5" fill="#146675"/>',
        f'<text x="{sx - 10:.3f}" y="{sy - 12:.3f}" text-anchor="end" font-size="14">P</text>',
        f'<circle cx="{ox:.3f}" cy="{oy:.3f}" r="5" fill="#146675"/>',
        f'<text x="{ox + 10:.3f}" y="{oy - 12:.3f}" font-size="14">Opposite P</text>',
        '<text x="38" y="604" font-size="14" fill="#146675">Blue line · traced Poisson level</text>',
        '<text x="38" y="628" font-size="14" fill="#596d77">Gray outline · legal centre domain     Gold · removable stock</text>',
        "</g></svg>",
    ]
    args.output.write_text("\n".join(elements) + "\n")


if __name__ == "__main__":
    main()
