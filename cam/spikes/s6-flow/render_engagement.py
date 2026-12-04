#!/usr/bin/env python3
"""Render a frozen section and its flow passes as an engagement-coloured SVG."""

import argparse
import html
import json
import math
from pathlib import Path

COLORS = ("#becbd6", "#4396ad", "#156187", "#df8933", "#bd3038")
LABELS = ("< 0.25×", "0.25–0.75×", "0.75–1.05×", "1.05–1.25×", "> 1.25×")
LIMITS = (0.25, 0.75, 1.05, 1.25)


def draw(input_path, plan_path, title, output, linked_path=None):
    level = json.loads(input_path.read_text())
    section = level["section"]
    plan = json.loads(plan_path.read_text())
    stock = section["stock_polylines"]
    part = section["protected_polylines"]
    residue = plan["remaining_polylines"]
    passes = plan["passes"]
    vertices = [p for ring in stock + part for p in ring]
    vertices.extend(p for run in passes for p in run["points"])
    min_x, max_x = min(p[0] for p in vertices), max(p[0] for p in vertices)
    min_y, max_y = min(p[1] for p in vertices), max(p[1] for p in vertices)
    scale = min(1012 / (max_x - min_x), 628 / (max_y - min_y))

    def xy(p):
        return f"{54+(p[0]-min_x)*scale:.2f},{132+(max_y-p[1])*scale:.2f}"

    def filled(rings, fill, stroke, width):
        data = " ".join("M" + "L".join(map(xy, ring)) + "Z" for ring in rings)
        return (f'<path d="{data}" fill="{fill}" fill-rule="nonzero" '
                f'stroke="{stroke}" stroke-width="{width}"/>')

    aim = plan["engagement_aim_rad"]
    body = [
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1120 870" '
        'width="1120" height="870" role="img">',
        f"<title>{html.escape(title)}</title>",
        '<rect width="1120" height="870" fill="#fff"/>',
        '<g font-family="system-ui,sans-serif" fill="#1e2d3b">',
        f'<text x="54" y="48" font-size="30" font-weight="650">{html.escape(title)}</text>',
        f'<text x="54" y="80" font-size="15">Engagement aim {math.degrees(aim):.1f}°'
        f' · {len(passes)} cut passes · XY section in millimetres</text>',
        '<rect x="33" y="109" width="1054" height="680" rx="9" fill="#f9fbfc" stroke="#d9e2e9"/>',
        filled(part, "#e0e5e9", "#909ba5", "1.2"),
        filled(stock, "none", "#4c5963", "1.3"),
        filled(residue, "#f7de97", "#ebc568", "0.8"),
    ]
    lines = [[] for _ in COLORS]
    slots = set()
    for run in passes:
        if run.get("slot_step"):
            slots.add("M" + "L".join(map(xy, run["points"])))
            continue
        points = run.get("sample_points", run["points"])
        for a, b, angle in zip(points, points[1:], run["engagement_rad"][1:]):
            band = sum(angle / aim > limit for limit in LIMITS)
            lines[band].append(f"M{xy(a)}L{xy(b)}")
    for color, segments in zip(COLORS, lines):
        data = "".join(segments)
        body.append(f'<path d="{data}" fill="none" stroke="{color}" stroke-width="1.8" stroke-linecap="round"/>')
    if slots:
        body.append(f'<path d="{" ".join(sorted(slots))}" fill="none" stroke="#a13f77" '
                    'stroke-width="2.6" stroke-linecap="round"/>')
        body.append('<path d="M54,851h24" stroke="#a13f77" stroke-width="3"/>')
        body.append('<text x="86" y="856" font-size="14">Shallow slot steps</text>')

    if linked_path is not None:
        linked = json.loads(linked_path.read_text())
        poses = linked["after_path"]
        tags = linked["pass_tags"]
        if len(tags) != len(passes):
            raise ValueError("linked path does not tag every plotted pass")
        draws = []
        for index, run in enumerate(passes[:-1]):
            if not run.get("air_departure_replaced"):
                continue
            start = tags[index]["last_chord"]
            end = tags[index + 1]["first_chord"]
            join = poses[start:end]
            if len(join) > 1 and all(
                pose["kind"] == "Link" and pose["z_chart_depth"] == level["depth"]
                for pose in join[1:]
            ):
                draws.append("M" + "L".join(xy((pose["x"], pose["y"])) for pose in join))
        if draws:
            body.append(f'<path d="{" ".join(draws)}" fill="none" stroke="#14805e" '
                        'stroke-width="2.4" stroke-dasharray="4 3"/>')
            body.append('<path d="M591,75h22" stroke="#14805e" stroke-width="2.4" '
                        'stroke-dasharray="4 3"/>')
            body.append('<text x="621" y="80" font-size="14">Paired-exit link</text>')

    entries = plan.get("entries", [])
    for entry in entries:
        orbit = "L".join(map(xy, entry["orbit"]))
        body.append(f'<path d="M{orbit}" fill="none" stroke="#6c4095" '
                    'stroke-width="2.6" stroke-dasharray="4 2"/>')
        x, y = xy(entry["centre"]).split(",")
        body.append(f'<circle cx="{x}" cy="{y}" r="2.5" fill="#6c4095"/>')
    if entries:
        body.append('<path d="M813,75h22" stroke="#6c4095" stroke-width="2.6" '
                    'stroke-dasharray="4 2"/>')
        body.append('<text x="843" y="80" font-size="14">Helix (axial entry)</text>')

    body.append('<text x="54" y="832" font-size="14" font-weight="650">Engagement / aim</text>')
    for index, (color, label) in enumerate(zip(COLORS, LABELS)):
        x = 214 + 122 * index
        body += [
            f'<path d="M{x},827h24" stroke="{color}" stroke-width="4" stroke-linecap="round"/>',
            f'<text x="{x+32}" y="832" font-size="14">{html.escape(label)}</text>',
        ]
    body += [
        '<rect x="845" y="820" width="16" height="12" fill="#f7de97" stroke="#ebc568"/>',
        '<text x="870" y="832" font-size="14">Section residue</text>',
        "</g></svg>",
    ]
    output.write_text("\n".join(body) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("section", type=Path)
    parser.add_argument("plan", type=Path)
    parser.add_argument("title")
    parser.add_argument("output", type=Path)
    parser.add_argument("--linked", type=Path, help="show the chosen links at paired exits")
    args = parser.parse_args()
    draw(args.section, args.plan, args.title, args.output, args.linked)
