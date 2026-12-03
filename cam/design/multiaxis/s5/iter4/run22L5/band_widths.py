#!/usr/bin/env python3
"""Sample wall-normal widths in the frozen convex-blank coupon inputs."""

import argparse
import csv
import json
import math
from pathlib import Path
import sys


def edges(ring):
    return zip(ring, ring[1:] + ring[:1])


def inside(point, rings):
    x, y = point
    crossings = sum(
        (by > y) != (ay > y) and x < ax + (y - ay) * (bx - ax) / (by - ay)
        for ring in rings for (ax, ay), (bx, by) in edges(ring)
    )
    return crossings % 2 == 1


def stock_bank(point, normal, blank, radius):
    """Far intersection with the radius-dilated convex blank on this ray."""
    px, py = point
    nx, ny = normal
    origin_inside = inside(point, [blank])
    furthest = 0.0
    for (ax, ay), (bx, by) in edges(blank):
        # In ray coordinates, each vertex contributes an endpoint disc.
        ax, ay = ax - px, ay - py
        along = ax * nx + ay * ny
        across = ay * nx - ax * ny
        half_span = radius * radius - across * across
        if half_span >= 0:
            half_span = math.sqrt(half_span)
            origin_inside |= abs(along) <= half_span
            furthest = max(furthest, along + half_span)

        # The rest of the segment's swept disc is its offset rectangle.
        ex, ey = bx - px - ax, by - py - ay
        length = math.hypot(ex, ey)
        if length == 0:
            continue
        ex, ey = ex / length, ey / length
        intervals = (
            (-ax * ex - ay * ey, nx * ex + ny * ey, 0.0, length),
            (ax * ey - ay * ex, ny * ex - nx * ey, -radius, radius),
        )
        start, end = -math.inf, math.inf
        for offset, slope, low, high in intervals:
            if abs(slope) < 1e-14:
                if low <= offset <= high:
                    continue
                break
            crossings = sorted(((low - offset) / slope, (high - offset) / slope))
            start, end = max(start, crossings[0]), min(end, crossings[1])
        else:
            if start <= end:
                origin_inside |= start <= 0.0 <= end
                furthest = max(furthest, end)
    return furthest if origin_inside else 0.0


def boundary_between(point, normal, domain_edges, lo, hi):
    px, py = point
    nx, ny = normal
    for (ax, ay), (bx, by) in domain_edges:
        ax, ay = ax - px, ay - py
        bx, by = bx - px, by - py
        a_side, b_side = ay * nx - ax * ny, by * nx - bx * ny
        if (a_side > 0.0) != (b_side > 0.0):
            fraction = a_side / (a_side - b_side)
            at = (ax + (bx - ax) * fraction) * nx + (ay + (by - ay) * fraction) * ny
            if lo < at < hi:
                return True
    return False


def active_arc_count(widths, offset):
    active = [width > offset for width in widths]
    if not active:
        return 0
    if all(active):
        return 1
    return sum(on and not active[index - 1] for index, on in enumerate(active))


def wall_stations(ring, pitch):
    for (ax, ay), (bx, by) in edges(ring):
        dx, dy = bx - ax, by - ay
        length = math.hypot(dx, dy)
        if length == 0:
            continue
        count = math.ceil(length / pitch)
        for index in range(count):
            t = (index + 0.5) / count
            yield (ax + t * dx, ay + t * dy), (-dy / length, dx / length), length / count


def row(path):
    level = json.loads(path.read_text())
    section = level["section"]
    blank, = section["stock_polylines"]
    domain = section["centre_domain_polylines"]
    domain_edges = [edge for ring in domain for edge in edges(ring)]
    radius = level["tool_radius"]
    aim = min(level["stepover"], radius * (1.0 - math.cos(level["max_engagement_rad"])))
    probe = radius / 4096.0
    widths = []
    profiles = []
    paired_length = wall_length = 0.0
    for ring in section["wall_offset_polylines"]:
        profile = []
        profiles.append(profile)
        for point, (nx, ny), length in wall_stations(ring, radius / 4.0):
            left = inside((point[0] + probe * nx, point[1] + probe * ny), domain)
            right = inside((point[0] - probe * nx, point[1] - probe * ny), domain)
            profile.append(0.0)
            if left == right:
                continue
            normal = (nx, ny) if left else (-nx, -ny)
            # Exclude offset-wall extensions beyond the open end of the
            # blank. A cutter may still touch stock there with its flank,
            # but its inward wall-contact point lies in air.
            contact = (point[0] - radius * normal[0], point[1] - radius * normal[1])
            if not inside(contact, [blank]):
                continue
            width = stock_bank(point, normal, blank, radius)
            if width <= probe:
                continue
            wall_length += length
            if boundary_between(point, normal, domain_edges, probe, width - probe):
                continue
            paired_length += length
            profile[-1] = width
            widths.append(width)
    narrow = min(widths) if widths else 0.0
    wide = max(widths) if widths else 0.0
    spread = (wide - narrow) / aim
    outer_arcs = sum(active_arc_count(profile, wide - aim) for profile in profiles) if wide > aim else 0
    paired = paired_length / wall_length if wall_length else 0.0
    return {
        "coupon": path.parents[1].name,
        "variant": path.parent.name,
        "sampled_paired_faces": len(widths),
        "paired_wall_fraction": paired,
        "advance_mm": aim,
        "width_min_mm": narrow,
        "width_max_mm": wide,
        "width_ratio": wide / narrow if narrow else "",
        "span_in_aim_advances": spread,
        "outer_aim_arcs": outer_arcs,
        "family_proposed": "wall" if paired == 1.0 and narrow < aim < wide else "poisson",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", type=Path, help="Frozen coupon input directory")
    args = parser.parse_args()
    paths = sorted(args.inputs.glob("*/*/level-0.json"))
    if not paths:
        parser.error("no coupon dumps found")
    rows = [row(path) for path in paths]
    writer = csv.DictWriter(sys.stdout, fieldnames=rows[0], lineterminator="\n")
    writer.writeheader()
    writer.writerows(rows)


if __name__ == "__main__":
    main()
