"""Render leftover-region planner probes from the baseline and candidate JSONL traces."""

import argparse
from collections import defaultdict
from html import escape
from itertools import groupby
import json
import math
from pathlib import Path
import re
import subprocess


PANEL_WIDTH = 594
PANEL_HEIGHT = 404
LEVELS = {11: "mold", 5: "manifold"}
CAPTIONS = ("14d baseline", "14e candidate")
COLORS = {
    "live stock": "#efca9c",
    "centre wall": "#515965",
    "field level set": "#4f83c0",
    "accepted arc": "#037d60",
    "crossed committed cut": "#7134a5",
    "far patch": "#111d2e",
}
REFUSALS = (
    "#c02628", "#8f4000", "#af0053", "#755c08", "#436025",
    "#a15283", "#474984", "#356366", "#a44b2a", "#755662",
)


def load_trace(path):
    groups = defaultdict(list)
    with path.open() as stream:
        for line in stream:
            event = json.loads(line)
            groups[(event["level"], event["region"])].append(event)
    return groups


def points(events):
    for row in events:
        if row["event"] == "start":
            yield from row["stock"]
        elif row["event"] == "field":
            yield row["far"]
            for contour in row["contours"]:
                yield from contour
        elif row["event"] in {"accept", "refuse"}:
            yield from row["points"]
            if row["event"] == "refuse":
                yield row["at"]


def label(x, y, message, *, fill="#243043", size=13, weight="normal", anchor="start"):
    return (
        f'<text x="{x}" y="{y}" fill="{fill}" font-family="sans-serif" '
        f'font-size="{size}" font-weight="{weight}" text-anchor="{anchor}">'
        f'{escape(message)}</text>'
    )


def polyline(project, path, color, width, opacity=1, dash="none"):
    coords = " ".join(f"{x:.2f},{y:.2f}" for x, y in map(project, path))
    return (
        f'<polyline points="{coords}" stroke="{color}" stroke-width="{width}" '
        f'opacity="{opacity}" stroke-dasharray="{dash}" fill="none" />'
    )


def stock_image(project, stock, pitch, scale):
    # Join contiguous raster cells so the PNG shows solid stock at any zoom.
    shapes = []
    origin = min((p[0] for p in stock), default=0)
    for y, row in groupby(sorted(stock, key=lambda p: (p[1], p[0])), key=lambda p: p[1]):
        for _, run in groupby(enumerate(row), key=lambda p: round((p[1][0] - origin) / pitch) - p[0]):
            cells = list(run)
            low, high = cells[0][1][0], cells[-1][1][0]
            x, top = project((low - pitch / 2, y + pitch / 2))
            w, h = (high - low + pitch) * scale, pitch * scale
            shapes.append(f"M{x:.2f} {top:.2f}h{w:.2f}v{h:.2f}h{-w:.2f}z")
    return f'<path d="{" ".join(shapes)}" fill="{COLORS["live stock"]}" />'


def draw_panel(events, x0, window, panel, reasons):
    low_x, low_y, high_x, high_y = window
    left, top, right, bottom = x0 + 46, 85, x0 + PANEL_WIDTH - 14, PANEL_HEIGHT + 65
    scale = min((right - left) / (high_x - low_x), (bottom - top) / (high_y - low_y))
    origin_x = (left + right - (high_x - low_x) * scale) / 2
    origin_y = (top + bottom + (high_y - low_y) * scale) / 2

    def project(point):
        return origin_x + (point[0] - low_x) * scale, origin_y - (point[1] - low_y) * scale

    plot = f"plot{panel}"
    arcs = sum(row["event"] == "accept" for row in events)
    fields = sum(row["event"] == "field" for row in events)
    refusals = sum(row["event"] == "refuse" for row in events)
    yield label(x0 + 14, 60, CAPTIONS[panel], size=17, weight="bold")
    status = f"Field solves {fields}  ·  Accepts {arcs}  ·  Refusals {refusals}"
    yield label(left, 78, status if events else "No leftover probe recorded", size=11)
    yield (
        f'<rect x="{left}" y="{top}" width="{right - left}" height="{bottom - top}" '
        'fill="#fff" stroke="#d9dfe7" />'
        f'<clipPath id="{plot}"><rect x="{left}" y="{top}" width="{right - left}" '
        f'height="{bottom - top}" /></clipPath>'
    )

    spacing = max(high_x - low_x, high_y - low_y) / 6
    base = 10 ** math.floor(math.log10(spacing))
    interval = min(base * multiplier for multiplier in (1, 2, 5, 10) if base * multiplier >= spacing)
    for i in range(math.ceil(low_x / interval), math.floor(high_x / interval) + 1):
        x, _ = project((i * interval, 0))
        yield f'<path d="M{x:.2f} {top}V{bottom + 4}" stroke="#e4e9ee" />'
        yield label(x, bottom + 17, f"{i * interval:g}", size=10, anchor="middle")
    for i in range(math.ceil(low_y / interval), math.floor(high_y / interval) + 1):
        _, y = project((0, i * interval))
        yield f'<path d="M{left - 4} {y:.2f}H{right}" stroke="#e4e9ee" />'
        yield label(left - 7, y + 3, f"{i * interval:g}", size=10, anchor="end")
    yield label(right, bottom + 17, "mm", size=10, anchor="end")

    yield f'<g clip-path="url(#{plot})" stroke-linecap="round" stroke-linejoin="round">'
    for row in events:
        if row["event"] == "start":
            yield stock_image(project, row["stock"], row["pitch"], scale)
            for wall in row["walls"]:
                yield polyline(project, wall, COLORS["centre wall"], 1.0)
    drawn_trials = set()
    for row in events:
        if row["event"] == "field":
            for contour in row["contours"]:
                yield polyline(project, contour, COLORS["field level set"], 0.8, 0.65)
        if row["event"] == "refuse":
            key = row["reason"], tuple(map(tuple, row["points"]))
            if key in drawn_trials:
                continue
            drawn_trials.add(key)
            yield polyline(project, row["points"], reasons[row["reason"]], 0.85, 0.43, "4 3")
    drawn_cuts = set()
    for row in events:
        if row["event"] == "accept":
            yield polyline(project, row["points"], COLORS["accepted arc"], 1.25, 0.95)
        if row["event"] == "refuse":
            for cut in row.get("collisions", ()):
                key = tuple(map(tuple, cut))
                if key in drawn_cuts:
                    continue
                drawn_cuts.add(key)
                yield polyline(project, cut, COLORS["crossed committed cut"], 2.35, 0.75)
    drawn_marks = set()
    for row in events:
        if row["event"] == "field":
            x, y = project(row["far"])
            yield f'<circle cx="{x:.2f}" cy="{y:.2f}" r="4.8" fill="white" stroke="{COLORS["far patch"]}" />'
        if row["event"] == "refuse":
            x, y = project(row["at"])
            color = reasons[row["reason"]]
            key = color, round(x, 1), round(y, 1)
            if key in drawn_marks:
                continue
            drawn_marks.add(key)
            yield f'<circle cx="{x:.2f}" cy="{y:.2f}" r="2.45" fill="{color}" stroke="white" stroke-width=".55" />'
    yield "</g>"


def refusal_families(traces):
    return sorted({row["reason"] for events in traces for row in events if row["event"] == "refuse"})


def render(title, traces, reason_colors):
    reasons = {reason: reason_colors[reason] for reason in refusal_families(traces)}
    geometry = [p for events in traces for p in points(events)]
    xs, ys = zip(*geometry) if geometry else ((0, 1), (0, 1))
    pad = 0.065 * max(max(xs) - min(xs), max(ys) - min(ys), 1)
    window = min(xs) - pad, min(ys) - pad, max(xs) + pad, max(ys) + pad
    width = PANEL_WIDTH * len(traces)
    # A wide panel needs only one row of reason labels. Baseline-only figures
    # use one line per reason so all reason names remain visible.
    columns = 2 if len(traces) == 2 else 1
    reason_y = PANEL_HEIGHT + 151 + (len(traces) == 1) * 20
    height = reason_y + 18 * math.ceil(len(reasons) / columns) + 8
    yield f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">'
    yield f'<rect width="{width}" height="{height}" fill="#f3f6f9" />'
    yield label(14, 29, title, size=21, weight="bold")
    for panel, events in enumerate(traces):
        yield from draw_panel(events, panel * PANEL_WIDTH, window, panel, reasons)
    for i, (name, color) in enumerate(COLORS.items()):
        x = 18 + 174 * (i % (3 * len(traces)))
        y = PANEL_HEIGHT + 102 + 20 * (i // (3 * len(traces)))
        yield f'<path d="M{x} {y}h18" stroke="{color}" stroke-width="4" />'
        yield label(x + 24, y + 4, name, size=12)
    if reasons:
        yield label(18, reason_y - 18, "Refused trials · dashed arc and refusal point", size=12, weight="bold")
    for i, (name, color) in enumerate(reasons.items()):
        x = 19 + (i % columns) * PANEL_WIDTH
        y = reason_y + 18 * (i // columns)
        yield f'<circle cx="{x + 6}" cy="{y - 4}" r="3.5" fill="{color}" />'
        yield label(x + 18, y, name, size=12)
    yield "</svg>"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--candidate", type=Path)
    parser.add_argument("--rsvg-convert", default="rsvg-convert")
    args = parser.parse_args()
    traces = [load_trace(args.baseline)]
    if args.candidate:
        traces.append(load_trace(args.candidate))
    reasons = refusal_families(events for trace in traces for events in trace.values())
    colors = {reason: REFUSALS[i % len(REFUSALS)] for i, reason in enumerate(reasons)}
    args.output.mkdir(parents=True, exist_ok=True)
    for level, region in sorted(set().union(*traces)):
        sample = LEVELS[level]
        tag = re.sub(r"[^a-z0-9]+", "-", region.lower()).strip("-")
        title = f"{sample.title()} L{level} · {region}"
        output = args.output / f"{sample}-l{level}-{tag}.png"
        svg = "\n".join(render(title, [trace.get((level, region), []) for trace in traces], colors))
        subprocess.run([args.rsvg_convert, "--output", output], input=svg.encode(), check=True)


if __name__ == "__main__":
    main()
