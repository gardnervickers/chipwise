#!/usr/bin/env python3
"""Match frozen fallback notices to measured handoff footprints and plot Manifold."""

import argparse
from collections import defaultdict
import csv
import json
import math
from pathlib import Path


CAUSES = {
    "no seed": "#A23864",
    "coverage floor": "#176C9E",
    "selector undefined": "#7A4999",
    "converging gap": "#BC5A20",
    "other": "#28735D",
}
REGION = "tracker_region_fallback"
WALL = "tracker_wall_fallback"
NO_WALL_SEED = {
    "no swept-clear station on the wall approach",
    "wall span has no certified approach from cleared stock",
}


def read_json(path):
    return json.loads(path.read_bytes())


def locations_match(a, b):
    return math.dist(a, b) <= 1e-6


def cell_count(spans):
    return sum(right - left for _, left, right in spans)


def cell_area(basis):
    (x0, y0), (x1, y1), (x2, y2) = basis
    return abs((x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0))


def raster_to_world(basis, column, row):
    (x0, y0), (x1, y1), (x2, y2) = basis
    return [x0 + (x1 - x0) * column + (x2 - x0) * row,
            y0 + (y1 - y0) * column + (y2 - y0) * row]


def union_cell_count(spans):
    rows = defaultdict(list)
    for row, left, right in spans:
        rows[row].append((left, right))
    count = 0
    for row in rows.values():
        end = -math.inf
        for left, right in sorted(row):
            count += max(0, right - max(left, end))
            end = max(end, right)
    return count


def union_area(events):
    if not events:
        return 0.0
    basis = events[0]["raster_basis"]
    if any(event["raster_basis"] != basis for event in events):
        raise ValueError("Fallback footprints on one level have differing raster bases")
    return cell_area(basis) * union_cell_count(
        span for event in events for span in event["live_spans"]
    )


def classify(footprint, frozen_reason, below_floor):
    stage = footprint["stage"]
    failure = footprint.get("tracker_failure")
    if stage == "no adjoining cleared face" or frozen_reason in NO_WALL_SEED:
        return "no seed", stage
    if failure in {"no seed", "selector undefined", "converging gap"}:
        return failure, f"terminal tracker attempt ({stage})"
    if stage.startswith("Poisson solve"):
        return "other", stage
    if footprint.get("tracker_refusal") or failure == "other":
        return "other", footprint.get("tracker_refusal") or stage
    if footprint["kind"] == WALL and frozen_reason != (
        "reachable wall stock remained after the tracker exhausted its offers"
    ):
        return "other", frozen_reason
    if below_floor:
        return "coverage floor", "no specific recorded refusal"
    return "other", "no floor cut and no specific recorded refusal"


def match_fallbacks(frozen, plans, dumps):
    events = []
    for sample, plan in plans.items():
        dump_levels = sorted(int(p.stem.split("-")[1]) for p in (dumps / sample).glob("level-*.json"))
        if not dump_levels:
            raise ValueError(f"No frozen dump levels for {sample}")
        for level in dump_levels:
            expected = frozen.pop((sample, level), [])
            document = read_json(plan / f"level-{level}-after.json")
            notices = [n for n in document["fallbacks"] if n["kind"] in {REGION, WALL}]
            footprints = (document.get("wavefront") or {}).get("fallback_footprints", [])
            scope = f"{sample} L{level}"
            if len(expected) != len(notices) or len(expected) != len(footprints):
                raise ValueError(
                    f"{scope} has {len(expected)} frozen notices, "
                    f"{len(notices)} replay notices and {len(footprints)} footprints"
                )
            for idx, (prior, notice, trace) in enumerate(zip(expected, notices, footprints), 1):
                location = float(prior["x_mm"]), float(prior["y_mm"])
                if prior["kind"] != notice["kind"] or prior["reason"] != notice["reason"] or (
                    not locations_match(location, notice["location"])
                ):
                    raise ValueError(f"{scope} event {idx} diverged from run22L10")
                if trace["kind"] != notice["kind"] or not locations_match(
                    trace["location"], notice["location"]
                ):
                    raise ValueError(f"{scope} event {idx} has no matching handoff footprint")
                initial = cell_count(trace["initial_spans"])
                live = cell_count(trace["live_spans"])
                area = cell_area(trace["raster_basis"])
                if not math.isfinite(area) or area <= 0:
                    raise ValueError(f"{scope} event {idx} has an invalid raster basis")
                below_floor = max(0, initial - live) * 100 < initial * 90
                no_cut_retry = trace["kind"] == REGION and not trace["level_has_cut"]
                if (trace["kind"] == WALL and not live) or not (below_floor or no_cut_retry):
                    raise ValueError(f"{scope} event {idx} does not meet its fallback trigger")
                trigger = " + ".join(name for name, flag in (
                    ("coverage below 90%", below_floor), ("no floor cut", no_cut_retry)
                ) if flag)
                cause, basis = classify(trace, prior["reason"], below_floor)
                events.append({**trace, "sample": sample, "level": level, "event": idx,
                               "x_mm": location[0], "y_mm": location[1],
                               "frozen_notice": prior["reason"], "cause": cause,
                               "cause_evidence": basis, "trigger": trigger,
                               "initial_cells": initial, "live_cells": live,
                               "initial_mm2": area * initial, "live_mm2": area * live,
                               "coverage_pct": 100 * max(0, initial - live) / initial
                               if initial else ""})
    if frozen:
        raise ValueError(f"Missing plans for frozen scopes {list(frozen)}")
    return events


def write_csv(path, fields, rows):
    with path.open("w", newline="") as output:
        writer = csv.DictWriter(output, fields, extrasaction="ignore", lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def draw_map(path, events, dump, unique_area):
    from PIL import Image, ImageDraw, ImageFont

    section = dump["section"]
    stock = section["stock_polylines"]
    protected = section["protected_polylines"]
    legal = section["centre_domain_polylines"]
    points = [p for ring in stock + protected + legal for p in ring]
    xmin, xmax = min(p[0] for p in points), max(p[0] for p in points)
    ymin, ymax = min(p[1] for p in points), max(p[1] for p in points)
    scale = min(805 / (xmax - xmin), 575 / (ymax - ymin))
    left, top = 92, 142
    width, height = (xmax - xmin) * scale, (ymax - ymin) * scale

    def plot(point):
        return left + (point[0] - xmin) * scale, top + (ymax - point[1]) * scale

    image = Image.new("RGB", (1470, 838), "#FFFFFF")
    draw = ImageDraw.Draw(image)
    fonts = {}

    def label(point, content, size=16, color="#22323D", anchor=None):
        if size not in fonts:
            fonts[size] = ImageFont.load_default(size=size)
        draw.text(point, content, fill=color, font=fonts[size], anchor=anchor)

    def ring_line(rings, color, stroke):
        for ring in rings:
            xy = [plot(p) for p in ring]
            if xy:
                draw.line([*xy, xy[0]], fill=color, width=stroke, joint="curve")

    level = dump["level"]
    label((40, 23), f"Manifold L{level} handoff footprints", 37)
    label((42, 77), f"Z {dump['depth']:.1f} mm  ·  {len(events)} fallback events  ·  "
          f"{unique_area:,.2f} sq mm unique live stock at handoff", 22, "#48616D")

    for ring in stock:
        draw.polygon([plot(p) for p in ring], fill="#F3F6F7")
    for ring in protected:
        draw.polygon([plot(p) for p in ring], fill="#DCE4E7")
    for x in range(math.ceil(xmin / 20) * 20, math.floor(xmax / 20) * 20 + 1, 20):
        px, _ = plot((x, ymin))
        draw.line((px, top, px, top + height), fill="#E0E6E8")
        label((px, top + height + 10), f"{x}", 15, "#48616D", "mt")
    for y in range(math.ceil(ymin / 20) * 20, math.floor(ymax / 20) * 20 + 1, 20):
        _, py = plot((xmin, y))
        draw.line((left, py, left + width, py), fill="#E0E6E8")
        label((left - 11, py), f"{y}", 15, "#48616D", "rm")
    label((left + width / 2, top + height + 36), "X (mm)", 16, "#48616D", "mt")
    label((left - 38, top + height / 2), "Y (mm)", 16, "#48616D", "rm")
    ring_line(stock, "#7D9097", 2)
    ring_line(protected, "#9BABB0", 1)
    ring_line(legal, "#5E7B89", 2)

    for event in events:
        basis = event["raster_basis"]
        mask = Image.new("L", image.size)
        fill = ImageDraw.Draw(mask)
        for row, lo, hi in event["live_spans"]:
            fill.polygon([plot(raster_to_world(basis, x, y)) for x, y in (
                (lo - 0.5, row - 0.5), (hi - 0.5, row - 0.5),
                (hi - 0.5, row + 0.5), (lo - 0.5, row + 0.5),
            )], fill=170)
        image.paste(CAUSES[event["cause"]], (0, 0, *image.size), mask)

    occupied_labels = []
    for event in events:
        x, y = plot(event["location"])
        color = CAUSES[event["cause"]]
        if event["kind"] == WALL:
            draw.rectangle((x - 5, y - 5, x + 5, y + 5), fill=color, outline="white", width=2)
        else:
            draw.ellipse((x - 6, y - 6, x + 6, y + 6), fill=color, outline="white", width=2)
        for dx, dy in ((16, -14), (16, 15), (-16, -14), (-16, 15), (0, -26), (0, 26), (28, 0)):
            tx, ty = x + dx, y + dy
            if all(math.hypot(tx - a, ty - b) >= 22 for a, b in occupied_labels):
                break
        occupied_labels.append((tx, ty))
        draw.line((x, y, tx, ty), fill="#526470", width=1)
        draw.ellipse((tx - 10, ty - 10, tx + 10, ty + 10), fill="white", outline=color, width=2)
        label((tx, ty), str(event["event"]), 14, anchor="mm")

    aside = 982
    draw.line((aside - 24, top - 12, aside - 24, 720), fill="#DCE4E7", width=2)
    label((aside, top - 8), "Fallback cause", 23)
    for index, (cause, color) in enumerate(CAUSES.items()):
        y = top + 34 + 29 * index
        draw.rounded_rectangle((aside, y, aside + 18, y + 18), radius=3, fill=color)
        label((aside + 31, y - 2), cause.capitalize(), 17)
    yy = top + 201
    label((aside, yy), "Event", 16, "#48616D")
    label((aside + 65, yy), "Fallback planner", 16, "#48616D")
    label((1426, yy), "Live stock (sq mm)", 16, "#48616D", "rt")
    for index, event in enumerate(events):
        y = yy + 35 + 30 * index
        color = CAUSES[event["cause"]]
        label((aside + 10, y), str(event["event"]), 18, color)
        label((aside + 65, y), "Default wall finisher" if event["kind"] == WALL
              else "Wavefront", 17)
        label((1426, y), f"{event['live_mm2']:,.2f}", 17, anchor="rt")
    label((aside, 660), "Circle  Region switch", 16, "#48616D")
    label((aside + 192, 660), "Square  Wall-finisher call", 16, "#48616D")
    label((aside, 691), "Blue-grey outline  Legal cutter-centre domain", 16, "#48616D")
    label((aside, 721), "Footprints can overlap across handoff events.", 16, "#48616D")
    image.save(path, optimize=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True, help="run22L10 whole-fallbacks.csv")
    parser.add_argument("--dumps", type=Path, required=True, help="frozen target/s5 directory")
    parser.add_argument("--mold-plan", type=Path, required=True)
    parser.add_argument("--manifold-plan", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()

    frozen = defaultdict(list)
    with args.baseline.open(newline="") as source:
        for event in csv.DictReader(source):
            if event["arm"] == "tracker-on":
                frozen[event["sample"], int(event["level"])].append(event)
    counts = defaultdict(int)
    for notices in frozen.values():
        for notice in notices:
            counts[notice["kind"]] += 1
    if counts != {REGION: 39, WALL: 17}:
        raise ValueError(f"Expected 56 frozen fallbacks, found {dict(counts)}")

    events = match_fallbacks(frozen, {"mold": args.mold_plan, "manifold": args.manifold_plan},
                             args.dumps)
    scopes = defaultdict(list)
    for event in events:
        scopes[event["sample"], event["level"]].append(event)
    levels = [{
        "sample": sample, "level": level, "events": len(group),
        "summed_live_mm2": sum(e["live_mm2"] for e in group),
        "unique_live_mm2": union_area(group),
    } for (sample, level), group in sorted(scopes.items())]
    worst = max((row for row in levels if row["sample"] == "manifold"),
                key=lambda row: (row["unique_live_mm2"], -row["level"]))
    scores = []
    for sample in ("mold", "manifold", "all"):
        for cause in CAUSES:
            group = [e for e in events if e["cause"] == cause
                     and (sample == "all" or e["sample"] == sample)]
            group_by_level = defaultdict(list)
            for event in group:
                group_by_level[event["sample"], event["level"]].append(event)
            scores.append({"sample": sample, "cause": cause, "events": len(group),
                           "summed_initial_mm2": sum(e["initial_mm2"] for e in group),
                           "summed_live_mm2": sum(e["live_mm2"] for e in group),
                           "unique_live_mm2": sum(union_area(g) for g in group_by_level.values())})

    args.output.mkdir(parents=True, exist_ok=True)
    fields = ("sample", "level", "event", "kind", "cause", "cause_evidence", "frozen_notice",
              "stage", "tracker_failure", "tracker_refusal", "trigger", "level_has_cut",
              "x_mm", "y_mm", "initial_cells", "live_cells", "initial_mm2", "live_mm2",
              "coverage_pct")
    write_csv(args.output / "fallback-events.csv", fields, events)
    write_csv(args.output / "fallback-levels.csv", tuple(levels[0]), levels)
    write_csv(args.output / "fallback-causes.csv", tuple(scores[0]), scores)
    dump = read_json(args.dumps / "manifold" / f"level-{worst['level']}.json")
    figure = args.output / f"manifold-l{worst['level']}-fallbacks.png"
    draw_map(figure, scopes["manifold", worst["level"]], dump, worst["unique_live_mm2"])
    print(json.dumps({"worst_manifold_level": worst, "figure": figure.name,
                      "totals_by_cause": [s for s in scores if s["sample"] == "all"]}, indent=2))


if __name__ == "__main__":
    main()
