#!/usr/bin/env python3
"""Compare reachable residue cell-for-cell and plot the three held-out paths."""

import argparse
from pathlib import Path
import sys

from PIL import Image, ImageDraw, ImageFont

from coupon_matrix import ARMS, HELD_OUT, WALL_DUMP, execute, measure

PICTURES = {
    "t-wall-wedge-30/wall-minus": ("30° wall wedge  /  wall-minus", "wedge-30-wall-minus-comparison.png"),
    "f-two-bosses/wall-plus": ("Two bosses  /  wall-plus", "two-boss-wall-plus-comparison.png"),
}
COLOURS = {"wall": "#138376", "poisson": "#754d92", "rate": "#194875"}
STOCK = "#dee3df"
DOMAIN = "#a5b2b5"
INK = "#21343d"
RESIDUE = "#cf5727"
SHARED = "#8d222a"


def raster(args, case, arm, plan_file, archived):
    source = args.scratch / "inputs" / case
    runs = args.scratch / "comparison" / arm / case
    directory = runs / ("archived-residue-replay" if archived else "residue-replay")
    directory.mkdir(parents=True, exist_ok=True)
    measure.link(plan_file, directory / plan_file.name)
    receipt = directory / "residue-data" / "level-0.json"
    if not receipt.is_file() or "world_chart" not in measure.read(receipt):
        code, log = execute([args.evaluator, "compare", source, directory, "--levels", "0", "--residue-data"],
                            directory, "compare.log", args.timeout,
                            S5_SLIVER_GATES="1", S5_TRACE_LEVEL_GEOMETRY="1")
        if code:
            raise ValueError(f"replay exited {code}, see {log}")
    return measure.read(plan_file), measure.read(receipt)


def coordinates(doc):
    cells = {(x, y) for y, lo, hi in doc["patched"]["spans"] for x in range(lo, hi)}
    cell_area = (doc["radius_mm"] * doc["pitch_r"]) ** 2
    if abs(cell_area * len(cells) - doc["patched"]["area_mm2"]) > 1e-6:
        raise ValueError("residue cell count disagrees with independent area")
    return cells, cell_area


def world_chart(doc):
    origin, u, v = doc["world_chart"]
    return lambda p: tuple(origin[i] + (u[i] - origin[i]) * p[0] + (v[i] - origin[i]) * p[1]
                           for i in range(2))


def plot(path, title, receipt, plans, cells):
    width, height = 470, 437
    image = Image.new("RGB", (3 * width, height), "#f6f6f2")
    draw = ImageDraw.Draw(image)
    heading = ImageFont.load_default(size=21)
    body = ImageFont.load_default(size=14)
    draw.text((23, 15), title, fill=INK, font=heading)
    loops = receipt["stock_r"] + receipt["protected_r"]
    corners = [point for loop in loops for point in loop]
    lo = tuple(min(p[i] for p in corners) for i in range(2))
    hi = tuple(max(p[i] for p in corners) for i in range(2))
    scale = min((width - 52) / (hi[0] - lo[0]), (height - 147) / (hi[1] - lo[1]))
    project = world_chart(receipt)
    pitch = receipt["pitch_r"]
    origin = receipt["origin_r"]
    common = set.intersection(*cells.values())

    for index, arm in enumerate(ARMS):
        dx = index * width
        left = dx + (width - (hi[0] - lo[0]) * scale) * 0.5
        top = 96 + (height - 135 - (hi[1] - lo[1]) * scale) * 0.5

        def xy(point):
            return left + (point[0] - lo[0]) * scale, top + (hi[1] - point[1]) * scale

        draw.text((dx + 23, 58), arm.capitalize(), fill=COLOURS[arm], font=heading)
        for polygon in receipt["stock_r"]:
            draw.polygon([xy(p) for p in polygon], fill=STOCK, outline=DOMAIN)
        for polygon in receipt["protected_r"]:
            draw.polygon([xy(p) for p in polygon], fill="#b9c6ca", outline="#9bafb5")
        for loop in receipt["centre_domain_r"]:
            if loop:
                draw.line([xy(p) for p in [*loop, loop[0]]], fill=DOMAIN)
        for a, b in zip(plans[arm]["after_path"], plans[arm]["after_path"][1:]):
            if b["kind"] in measure.CUT:
                draw.line([xy(project((p["x"], p["y"]))) for p in (a, b)], fill=COLOURS[arm])
        d = max(0.6, pitch * scale * 0.6)
        for x, y in cells[arm]:
            at = origin[0] + (x + 0.5) * pitch, origin[1] + (y + 0.5) * pitch
            px, py = xy(at)
            draw.rectangle((px - d, py - d, px + d, py + d), fill=SHARED if (x, y) in common else RESIDUE)
        if arm == "rate":
            decisions = (plans[arm].get("wavefront") or {}).get("level_track", {}).get("family_decisions", [])
            for decision in decisions:
                if decision.get("family") in COLOURS:
                    px, py = xy(project(decision["seed"]))
                    colour = COLOURS[decision["family"]]
                    fill, outline = (colour, "white") if decision["outcome"] == "tracked" else ("white", colour)
                    draw.ellipse((px - 3, py - 3, px + 3, py + 3), fill=fill, outline=outline)
    for x, colour, label in ((25, SHARED, "Residue in all arms"), (250, RESIDUE, "Other residue"),
                             (500, COLOURS["wall"], "Rate chose Wall"),
                             (730, COLOURS["poisson"], "Rate chose Poisson")):
        draw.ellipse((x, height - 23, x + 10, height - 13), fill=colour)
        draw.text((x + 16, height - 28), label, fill=INK, font=body)
    image.save(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--evaluator", required=True, type=Path)
    parser.add_argument("--scratch", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--wall-dump-archive", type=Path)
    args = parser.parse_args()
    cases = [f"{name}/{variant}" for name, variants in HELD_OUT.items() for variant in variants]
    rows = []
    for case in cases:
        plans, cells = {}, {}
        files = {arm: args.scratch / "comparison" / arm / case / "1" / "level-0-after.json" for arm in ARMS}
        archived = case == WALL_DUMP and not files["wall"].is_file() and args.wall_dump_archive is not None
        if archived:
            files["wall"] = args.wall_dump_archive
        if not all(path.is_file() for path in files.values()):
            continue
        reference = None
        for arm in ARMS:
            plans[arm], receipt = raster(args, case, arm, files[arm], archived and arm == "wall")
            grid = tuple(receipt[key] for key in ("origin_r", "pitch_r", "world_chart", "radius_mm"))
            if reference is not None and reference != grid:
                raise ValueError(f"{case} compares different independent replay grids")
            reference = grid
            cells[arm], area = coordinates(receipt)
        wall, poisson, rate = (cells[arm] for arm in ARMS)
        rows.append({"case": case,
                     "wall_source": "22L6 isolated Wall diagnostic" if archived else "22L8",
                     **{f"{arm}_area_mm2": len(cells[arm]) * area for arm in ARMS},
                     "all_arms_area_mm2": len(wall & poisson & rate) * area,
                     "rate_residue_wall_clears_mm2": len(rate - wall) * area,
                     "rate_residue_poisson_clears_mm2": len(rate - poisson) * area,
                     "rate_residue_both_pure_clear_mm2": len(rate - (wall | poisson)) * area})
        if case in PICTURES:
            title, filename = PICTURES[case]
            plot(args.output / filename, title, receipt, plans, cells)
    measure.table(args.output / "held-out-residue-overlap.csv", rows)


if __name__ == "__main__":
    sys.exit(main())
