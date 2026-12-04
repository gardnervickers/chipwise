#!/usr/bin/env python3
"""Score each frozen S5 wall-finisher handoff in three evaluator replays."""

import argparse
from collections import defaultdict
import csv
import json
import math
from pathlib import Path

from attribute import AffineInverse, RowRanges, cells, components
from fallback_analysis import WALL, REGION, cell_area, cell_count, raster_to_world


ARMS = {
    "baseline": "22L10 with default finisher",
    "tracker": "Tracker only",
    "wavefront": "Wavefront only",
}
METRICS = ("slivers", "sliver_mm2", "residue_mm2", "wall_over_tolerance_mm")


def read_json(path):
    with path.open() as stream:
        return json.load(stream)


def read_csv(path):
    with path.open(newline="") as stream:
        return list(csv.DictReader(stream))


def write_csv(path, rows):
    with path.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(rows[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def world_bounds(basis, spans):
    corners = (
        raster_to_world(basis, x, y)
        for row, left, right in spans
        for x in (left - 0.5, right - 0.5)
        for y in (row - 0.5, row + 0.5)
    )
    xs, ys = zip(*corners, strict=True)
    return [min(xs), min(ys), max(xs), max(ys)]


def component_rows(footprint):
    basis = footprint["raster_basis"]
    stock = set(cells(footprint["live_spans"]))
    all_pieces = sorted(
        components(stock.copy()),
        key=lambda piece: (-len(piece), min(piece)),
    )
    across = math.dist(basis[0], basis[1])
    along = math.dist(basis[0], basis[2])
    rows = []
    for index, piece in enumerate(all_pieces, 1):
        length = math.fsum(
            along * (((x - 1, y) not in stock) + ((x + 1, y) not in stock))
            + across * (((x, y - 1) not in stock) + ((x, y + 1) not in stock))
            for x, y in piece
        )
        box = world_bounds(basis, ((y, x, x + 1) for x, y in piece))
        area = len(piece) * cell_area(basis)
        rows.append({
            "piece": index,
            "live_cells": len(piece),
            "live_mm2": area,
            "perimeter_mm": length,
            "strip_width_proxy_mm": 2 * area / length,
            "x_min_mm": box[0],
            "y_min_mm": box[1],
            "x_max_mm": box[2],
            "y_max_mm": box[3],
        })
    return rows


def trace_geometry(trace, mask, basis):
    to_world = AffineInverse(trace["world_chart"])
    to_planner = AffineInverse(basis)
    origin_x, origin_y = trace["origin_r"]
    pitch = trace["pitch_r"]
    radius = trace["radius_mm"]

    def world_cell(cell):
        x, y = cell
        return to_world(origin_x + (x + 0.5) * pitch, origin_y + (y + 0.5) * pitch)

    def in_mask(point):
        x, y = to_planner(*point)
        return mask.contains(math.floor(x + 0.5), math.floor(y + 0.5))

    patched = trace["patched"]
    kept = set()
    for cell in cells(patched["spans"]):
        if in_mask(world_cell(cell)):
            kept.add(cell)
    sliver_cells = set(cells(patched["sliver_spans"]))
    clipped = sliver_cells & kept
    slivers = sum(any(cell in clipped for cell in piece) for piece in components(sliver_cells))
    walls = []
    for sample in patched["wall_excess_samples"]:
        sx, sy = sample["surface_r"]
        nx, ny = sample["normal"]
        depth_r = sample["excess_mm"] / (2 * radius)
        middle = to_world(sx + nx * depth_r, sy + ny * depth_r)
        if in_mask(middle):
            walls.append((to_world(sx, sy), to_world(sx - ny, sy + nx), sample["length_mm"]))

    area = (pitch * radius) ** 2
    score = {
        "slivers": slivers,
        "sliver_mm2": len(clipped) * area,
        "residue_mm2": len(kept) * area,
        "wall_over_tolerance_mm": math.fsum(wall[2] for wall in walls),
    }
    return score, (kept, clipped, walls, world_cell, pitch * radius, to_world)


def replay_file(root, arm, sample, level):
    case = root / sample if arm == "baseline" else root / "wallfin" / arm / sample
    return case / "replay" / "residue-data" / f"level-{level}.json"


def split_rows(points):
    rows = defaultdict(list)
    for col, row in points:
        rows[row].append(col)
    for row, columns in rows.items():
        ordered = sorted(columns)
        first = last = ordered[0]
        for col in ordered[1:]:
            if col != last + 1:
                yield row, first, last + 1
                first = col
            last = col
        yield row, first, last + 1


def draw_map(path, event, footprint, data, ranking):
    from PIL import Image, ImageDraw, ImageFont

    background = "#F5F6F3"
    ink = "#1D3036"
    muted = "#475F65"
    colors = {
        "handoff": "#E2C989",
        "residue": "#923A59",
        "sliver": "#C32325",
        "wall": "#106F90",
        "domain": "#647F86",
        "protected": "#A4AFB0",
    }
    image = Image.new("RGB", (1632, 730), background)
    canvas = ImageDraw.Draw(image)
    fonts = {}

    def label(point, content, size=20, color=ink, anchor=None):
        if size not in fonts:
            fonts[size] = ImageFont.load_default(size=size)
        canvas.text(point, content, font=fonts[size], fill=color, anchor=anchor)

    level = event["level"]
    label((36, 24), f"Manifold L{level} wall-finisher handoff", 34)
    label((36, 70), f"Rank {ranking} by baseline residual area  ·  "
          f"{event['live_mm2']:.2f} sq mm at handoff  ·  {event['piece_count']} connected pieces", 21, muted)
    label((36, 102), f"Tracker refusal at handoff  ·  {event['frozen_notice']}", 18, muted)

    box = [event[key] for key in ("x_min_mm", "y_min_mm", "x_max_mm", "y_max_mm")]
    basis = footprint["raster_basis"]
    for column, (arm, arm_data) in enumerate(data.items()):
        trace, score, geometry = arm_data
        kept, clipped, walls, world_cell, pixel_pitch, to_world = geometry
        x0 = 36 + column * 524
        y0 = 178
        width, height = 512, 388
        xmin, ymin, xmax, ymax = box
        midx, midy = (xmin + xmax) / 2, (ymin + ymax) / 2
        scale = min((width - 38) / (xmax - xmin), (height - 38) / (ymax - ymin))
        panel = Image.new("RGB", (width, height), "#FFFFFF")
        plot = ImageDraw.Draw(panel)

        def xy(point):
            return width / 2 + (point[0] - midx) * scale, height / 2 - (point[1] - midy) * scale

        def rings(rings, color, width_px):
            for ring in rings:
                coords = [xy(to_world(*p)) for p in ring]
                if len(coords) > 1:
                    plot.line([*coords, coords[0]], fill=color, width=width_px, joint="curve")

        for row, first, end in footprint["live_spans"]:
            plot.polygon(
                [xy(raster_to_world(basis, x, y)) for x, y in (
                    (first - 0.5, row - 0.5), (end - 0.5, row - 0.5),
                    (end - 0.5, row + 0.5), (first - 0.5, row + 0.5),
                )],
                fill=colors["handoff"],
            )

        rings(trace["protected_r"], colors["protected"], 1)
        rings(trace["centre_domain_r"], colors["domain"], 1)
        thickness_screen = max(1, math.ceil(pixel_pitch * scale))
        for key, pixels in (("residue", kept), ("sliver", clipped)):
            for row, first, end in split_rows(pixels):
                plot.line([xy(world_cell((first - 0.5, row))), xy(world_cell((end - 0.5, row)))],
                          fill=colors[key], width=thickness_screen)

        for place, tangent, length in walls:
            dx, dy = tangent[0] - place[0], tangent[1] - place[1]
            factor = 0.5 * length / math.hypot(dx, dy)
            ends = [(place[0] + s * factor * dx, place[1] + s * factor * dy) for s in (-1, 1)]
            plot.line([xy(p) for p in ends], fill=colors["wall"], width=2)

        bar_mm = 10 if scale * 10 <= width * 0.25 else 5
        bar_width = int(bar_mm * scale)
        plot.rectangle((10, height - 37, bar_width + 35, height - 5), fill="white")
        plot.line((20, height - 15, 20 + bar_width, height - 15), fill=ink, width=2)
        plot.text((20, height - 34), f"{bar_mm} mm", fill=ink, font=ImageFont.load_default(size=12))

        image.paste(panel, (x0, y0))
        label((x0, 144), ARMS[arm], 24)
        label((x0, 578), f"{score['slivers']} slivers  ·  {score['residue_mm2']:.2f} sq mm residue", 17, muted)
        label((x0, 603), f"{score['wall_over_tolerance_mm']:.2f} mm wall over tolerance", 17, muted)

    for idx, (description, key) in enumerate((
        ("Handoff footprint", "handoff"),
        ("Final residue", "residue"),
        ("Sliver cells", "sliver"),
        ("Wall above tolerance", "wall"),
        ("Legal cutter-centre boundary", "domain"),
    )):
        x = 36 + 299 * idx
        canvas.rounded_rectangle((x, 655, x + 20, 675), radius=3, fill=colors[key])
        label((x + 29, 654), description, 17, muted)
    label((36, 693), "All panels use one crop, scale and frozen handoff mask.", 17, muted)
    image.save(path, optimize=True)


def write_report(path, results, worst, baseline_only):
    lines = [
        "# Wall-finisher handoffs",
        "",
        "The 17 events are level-wide fallback calls. Each call can receive several disconnected "
        "pieces of stock. The active-component loop first gives the tracker its component attempts "
        "and can switch a stalled component to wavefront if its reachable stock misses the regional "
        "coverage floor or the level still has no cut. When the active-component loop ends, the tracker "
        "mode has a separate wall-stock gate. It counts live residue reachable within one cutter "
        "radius of the legal centre domain, with points in exact-fit cavities excluded. A nonempty "
        "wall scope below 90% coverage of its initial reachable stock calls the default finisher. "
        "Every recorded wall call passed that gate, following the exact-wall refusal shown in the "
        "ledger or the general exhaustion notice at Mold L15.",
        "",
        "Eight calls reported that the candidate start station failed the swept-clear approach check. "
        "Four reported that the split wall span exhausted its certified approaches from cleared stock. "
        "Four reported a wall candidate with insufficient sustained right-side cutting. "
        "Mold L15 recorded the wall coverage gate with the general exhaustion notice.",
        "",
        "The area and bounds describe each frozen planning mask immediately before the finisher. "
        "Pieces use edge-connected planning cells. The largest piece is identified by its cell area. "
        "The piece ledger also shows perimeter and twice area divided by perimeter, a strip-width "
        "proxy for elongated pieces. Wavefront overlap measures intersection with any earlier "
        "regional wavefront handoff on the same level.",
        "",
        "Both offline arms rebuild incoming stock from the same frozen chronological path before each "
        "measured level. They keep the individual planner's roughing logic and skip the dedicated default "
        "finisher, tracker-to-wavefront switches and final empty-level replacement. Each evaluator "
        "scores reachable residue using its own raster. Evaluator cell centres "
        "and wall-thickness midpoints are mapped to the same frozen planning mask for all three arms. "
        "Slivers are the evaluator's edge-connected thin components that intersect that mask. "
        "Each such component counts once within the call, with only its in-mask cells contributing "
        "sliver area. The original plurality-assignment count remains in the comparison ledger as "
        "`baseline_assigned_slivers`.",
        "",
        "| Sample | Comparison | Slivers | Residue mm² | Wall over tolerance mm |",
        "| --- | --- | ---: | ---: | ---: |",
    ]
    for sample in ("mold", "manifold"):
        rows = [row for row in results if row["sample"] == sample]
        for arm in ("baseline",) if baseline_only else ARMS:
            totals = {metric: math.fsum(row[f"{arm}_{metric}"] for row in rows) for metric in METRICS}
            lines.append(f"| {sample.title()} | {ARMS[arm]} | {totals['slivers']:.0f} | "
                         f"{totals['residue_mm2']:.3f} | {totals['wall_over_tolerance_mm']:.3f} |")
    lines += [
        "",
        "| Level | Terminal tracker evidence | Pieces | Handoff mm² | 22L10 residue mm² | Tracker residue mm² | Wavefront residue mm² |",
        "| --- | --- | ---: | ---: | ---: | ---: | ---: |",
    ]
    for result in results:
        tracker = "—" if baseline_only else f"{result['tracker_residue_mm2']:.3f}"
        wavefront = "—" if baseline_only else f"{result['wavefront_residue_mm2']:.3f}"
        lines.append(
            f"| {result['sample'].title()} L{result['level']} | {result['frozen_notice']} | {result['piece_count']} | "
            f"{result['live_mm2']:.3f} | {result['baseline_residue_mm2']:.3f} | {tracker} | {wavefront} |"
        )
    lines += ["", "The two worst Manifold calls are ranked by baseline residual area within the frozen mask.", ""]
    for event in worst:
        lines.append(f"- Manifold L{event['level']} retained {event['baseline_residue_mm2']:.3f} mm² "
                     f"of reachable material after 22L10. [Comparison](manifold-l{event['level']}-wallfin.png)")
    lines.extend(["", "[Per-call area, shape and replay results](wallfin-regions.csv) · "
                  "[Connected-piece geometry](wallfin-pieces.csv)"])
    path.write_text("\n".join(lines) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scratch", type=Path, default=Path("/tmp/s5-run22L11"))
    parser.add_argument("--fallback-events", type=Path, required=True)
    parser.add_argument("--slivers-by-source", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--baseline-only", action="store_true")
    args = parser.parse_args()

    events = [row for row in read_csv(args.fallback_events) if row["kind"] == WALL]
    by_level = { (row["sample"], int(row["level"])): row
                 for row in read_csv(args.slivers_by_source) if row["source"] == "default_wall_finisher" }
    if len(events) != 17 or len({(row["sample"], row["level"]) for row in events}) != 17:
        raise ValueError("Expected 17 wall calls on separate sample levels.")
    args.out.mkdir(parents=True, exist_ok=True)
    results, pieces = [], []
    for event in events:
        sample, level = event["sample"], int(event["level"])
        plan = read_json(args.scratch / sample / "plan" / f"level-{level}-after.json")
        all_footprints = plan["wavefront"]["fallback_footprints"]
        index = int(event["event"]) - 1
        footprint = all_footprints[index]
        live_spans = footprint["live_spans"]
        basis = footprint["raster_basis"]
        if footprint["kind"] != WALL or cell_count(live_spans) != int(event["live_cells"]):
            raise ValueError(f"Wall call footprint changed in {sample} L{level}.")
        mask = RowRanges(live_spans)
        regional = set(cells(
            span
            for prior in all_footprints[:index]
            if prior["kind"] == REGION
            for span in prior["live_spans"]
        ))
        overlap = sum(mask.contains(x, y) for x, y in regional) * cell_area(basis)
        shape = component_rows(footprint)
        pieces.extend({"sample": sample, "level": level, "event": int(event["event"]), **item}
                      for item in shape)
        result = {key: event[key] for key in ("sample", "level", "event", "frozen_notice", "cause",
                                               "x_mm", "y_mm", "level_has_cut", "trigger")}
        bounds = world_bounds(basis, live_spans)
        existing = by_level[sample, level]
        result.update(
            initial_mm2=float(event["initial_mm2"]),
            live_mm2=float(event["live_mm2"]),
            coverage_pct=float(event["coverage_pct"]),
            piece_count=len(shape),
            largest_piece_mm2=shape[0]["live_mm2"],
            largest_piece_strip_width_proxy_mm=shape[0]["strip_width_proxy_mm"],
            x_min_mm=bounds[0],
            y_min_mm=bounds[1],
            x_max_mm=bounds[2],
            y_max_mm=bounds[3],
            earlier_wavefront_overlap_mm2=overlap,
            baseline_assigned_slivers=int(existing["slivers"]),
        )
        for arm in ("baseline",) if args.baseline_only else ARMS:
            trace = read_json(replay_file(args.scratch, arm, sample, level))
            if trace["level"] != level:
                raise ValueError(f"Wrong {arm} trace for {sample} L{level}.")
            score, _ = trace_geometry(trace, mask, basis)
            result.update({f"{arm}_{metric}": score[metric] for metric in METRICS})
        for measured, archived in (
            ("sliver_mm2", "sliver_mm2"),
            ("residue_mm2", "reachable_residue_mm2"),
            ("wall_over_tolerance_mm", "wall_over_tolerance_mm"),
        ):
            if not math.isclose(result[f"baseline_{measured}"], float(existing[archived]), abs_tol=1e-7):
                raise ValueError(f"Baseline {measured} drifted in {sample} L{level}.")
        results.append(result)

    worst = sorted(
        (row for row in results if row["sample"] == "manifold"),
        key=lambda row: (-row["baseline_residue_mm2"], int(row["level"])),
    )[:2]
    write_csv(args.out / "wallfin-regions.csv", results)
    write_csv(args.out / "wallfin-pieces.csv", pieces)
    write_report(args.out / "wallfin.md", results, worst, args.baseline_only)
    for ranking, result in enumerate(worst, 1):
        sample, level = result["sample"], int(result["level"])
        plan = read_json(args.scratch / sample / "plan" / f"level-{level}-after.json")
        footprint = plan["wavefront"]["fallback_footprints"][int(result["event"]) - 1]
        mask = RowRanges(footprint["live_spans"])
        data = {}
        for arm in ("baseline",) if args.baseline_only else ARMS:
            trace = read_json(replay_file(args.scratch, arm, sample, level))
            score, geometry = trace_geometry(trace, mask, footprint["raster_basis"])
            data[arm] = (trace, score, geometry)
        draw_map(args.out / f"manifold-l{level}-wallfin.png", result, footprint, data, ranking)
    print(f"Scored {len(results)} wall calls and {len(pieces)} connected pieces.")
    for result in worst:
        print(f"Manifold L{result['level']} baseline residue {result['baseline_residue_mm2']:.3f} mm²")


if __name__ == "__main__":
    main()
