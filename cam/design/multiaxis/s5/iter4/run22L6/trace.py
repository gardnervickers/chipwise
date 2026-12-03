#!/usr/bin/env python3
"""Attribute the replay's final stock and over-tolerance wall samples."""

import argparse
import csv
import json
import os
from pathlib import Path
import subprocess

import numpy as np
from PIL import Image, ImageDraw
from scipy.spatial import cKDTree


CAUSES = {
    "Opposite-wall meeting": "#8241b5",
    "Converging gap": "#2769bd",
    "No legal normal centre": "#388364",
    "Clipped at cleared bank": "#d47a15",
    "Start or arrival refusal": "#bd3659",
    "No remaining field site": "#4f8291",
    "Field handoff retired": "#8d631f",
    "Unresolved": "#393632",
}


def read(path):
    return json.loads(path.read_text())


ROOT = Path(__file__).resolve().parents[6]


def replay(binary, scratch, cases):
    def run(args, log, **overrides):
        env = {k: v for k, v in os.environ.items() if not k.startswith("S5_")}
        env.update(S5_LEVEL_TRACK="1", S5_LEVEL_FAMILY="wall", S5_LEVEL_BRIDGES="1",
                   S5_TRACE_LEVEL_GEOMETRY="1", S5_SLIVER_GATES="1", RAYON_NUM_THREADS="4",
                   CARGO_BUILD_JOBS="8", RUST_TEST_THREADS="8", **overrides)
        with log.open("w") as stream:
            subprocess.run([binary, *args], env=env, stdout=stream, stderr=subprocess.STDOUT,
                           check=True, timeout=300)

    for sample in ("bracket", "mold"):
        source = ROOT / "target/s5" / sample
        levels = [n for name, n, _ in cases if name.lower().startswith(sample)]
        prefix = scratch / f"{sample}-prefix"
        prefix.mkdir(exist_ok=True)
        for n in range(max(levels) + 1):
            name = f"level-{n}.json"
            (prefix / name).symlink_to(source / name)
        out = scratch / sample
        out.mkdir(exist_ok=True)
        run(["plan", prefix, out, "--fronts", "wavefront"], out / "plan.log",
            S5_POST_MODEL=str(source / "posted-model.json"))
        for n in levels:
            scope = scratch / f"input-{n}"
            scope.mkdir()
            (scope / f"level-{n}.json").symlink_to(source / f"level-{n}.json")
            (scope / "summary.json").write_text(json.dumps(
                {"sample": sample, "radial_allowance_mm": 0.30}))
            receipt = scratch / f"replay-{n}"
            receipt.mkdir()
            name = f"level-{n}-after.json"
            (receipt / name).symlink_to(out / name)
            run(["compare", scope, receipt, "--levels", str(n), "--residue-data"],
                receipt / "compare.log")


def segments(polylines, close=False):
    for points in polylines:
        yield from zip(points, points[1:])
        if close and len(points) > 2 and not np.array_equal(points[0], points[-1]):
            yield points[-1], points[0]


class Boundary:
    """Nearest boundary and inside tests in the independent replay chart."""

    def __init__(self, edges, pitch):
        self.edges = np.array([pair for pair in edges if not np.array_equal(*pair)])
        self.points = []
        self.source = []
        for i, (a, b) in enumerate(self.edges):
            count = max(1, int(np.ceil(np.linalg.norm(b - a) / pitch)))
            self.points.extend(a + (b - a) * np.linspace(0, 1, count + 1)[:, None])
            self.source.extend([i] * (count + 1))
        self.source = np.array(self.source)
        self.tree = cKDTree(self.points)

    def nearest(self, points):
        _, index = self.tree.query(points)
        a, b = self.edges[self.source[index]].transpose(1, 0, 2)
        d = b - a
        t = np.einsum("ij,ij->i", points - a, d) / np.einsum("ij,ij->i", d, d)
        hit = a + d * t.clip(0, 1)[:, None]
        return hit, np.linalg.norm(hit - points, axis=1)

    def inside(self, points):
        x, y = points.T
        inside = np.zeros(len(x), dtype=bool)
        for (ax, ay), (bx, by) in self.edges:
            if ay == by:
                continue
            crossing = np.flatnonzero((ay > y) != (by > y))
            cx = ax + (bx - ax) * (y[crossing] - ay) / (by - ay)
            inside[crossing] ^= x[crossing] < cx
        return inside

    def opposing(self, points, tolerance):
        hit, near = self.nearest(points)
        direction = points - hit
        other = np.full(len(points), np.inf)
        slope = np.zeros(len(points))
        reach = near + tolerance
        lower, upper = points - reach[:, None], points + reach[:, None]
        # Find the competing front from the opposite side of the centre.
        # Only offsets within the stencil's geometric resolution can meet.
        for a, b in self.edges:
            lo, hi = np.minimum(a, b), np.maximum(a, b)
            idx = np.flatnonzero((lower[:, 0] <= hi[0]) & (lower[:, 1] <= hi[1])
                                 & (upper[:, 0] >= lo[0]) & (upper[:, 1] >= lo[1]))
            if not len(idx):
                continue
            d = b - a
            t = (((points[idx] - a) @ d) / (d @ d)).clip(0, 1)
            outward = points[idx] - (a + t[:, None] * d)
            gap = np.linalg.norm(outward, axis=1)
            normal = direction[idx]
            dot = np.einsum("ij,ij->i", normal, outward)
            cross = normal[:, 0] * outward[:, 1] - normal[:, 1] * outward[:, 0]
            mask = (dot < 0) & (gap <= reach[idx]) & (gap < other[idx])
            other[idx[mask]] = gap[mask]
            slope[idx[mask]] = np.abs(cross[mask]) / (near[idx[mask]] * gap[mask])
        return np.isfinite(other), slope


def proximity(points, witnesses):
    if not len(witnesses):
        return np.full(len(points), np.inf)
    return cKDTree(witnesses).query(points)[0]


def classify(points, domain, walls, offsets, sites, starts, clips, retired, pitch, field_pitch, band):
    hit, gap = domain.nearest(points)
    inside = domain.inside(points)
    centres = np.where(inside[:, None], points, hit)
    wall_hit, wall_gap = walls.nearest(points)
    normal = (points - wall_hit) / np.maximum(wall_gap[:, None], band)
    ideal = wall_hit + normal
    _, ideal_gap = domain.nearest(ideal)
    corner = ((wall_gap <= 1) & (wall_gap > band)
              & ~domain.inside(ideal) & (ideal_gap > band + pitch))

    active = proximity(points, sites) <= 1 + pitch
    candidates = np.flatnonzero(active & (inside | (gap <= field_pitch)))
    meeting, slope = offsets.opposing(centres[candidates], field_pitch)
    clipped = proximity(points, clips) <= 1 + field_pitch
    started = proximity(points, starts) <= 1 + field_pitch
    labels = np.full(len(points), "Unresolved", dtype=object)
    labels[~active] = "No remaining field site"
    labels[active & (proximity(points, retired) <= 1 + pitch)] = "Field handoff retired"
    labels[clipped] = "Clipped at cleared bank"
    labels[started] = "Start or arrival refusal"
    labels[candidates[meeting & (slope <= pitch)]] = "Opposite-wall meeting"
    labels[candidates[meeting & (slope > pitch)]] = "Converging gap"
    labels[corner] = "No legal normal centre"
    return labels


def figure(path, receipt, stock, labels, case):
    loops = receipt["stock_r"] + receipt["protected_r"]
    lo = np.min(np.concatenate(loops), axis=0)
    hi = np.max(np.concatenate(loops), axis=0)
    scale = 1040 / (hi - lo)[0]
    margin, top = 38, 86
    height = int((hi - lo)[1] * scale)
    image = Image.new("RGB", (1116, top + height + 110), "#f7f6f2")
    draw = ImageDraw.Draw(image)
    plot = Image.new("RGB", (1041, height + 1), "#f7f6f2")
    layers = ImageDraw.Draw(plot)

    def xy(point):
        x, y = (point - lo) * scale
        return x, height - y

    draw.text((margin, 23), f"{case}  /  Wall distance", fill="#24292e", font_size=30)
    draw.text((margin, 61), "Final reachable residue by geometric and pass-trace evidence",
              fill="#48535a", font_size=17)
    for loop in receipt["stock_r"]:
        layers.polygon([xy(p) for p in loop], fill="#eeeee8", outline="#929a9b")
    for loop in receipt["protected_r"]:
        layers.polygon([xy(p) for p in loop], fill="#dadfdf", outline="#849093")
    for loop in receipt["centre_domain_r"]:
        layers.line([xy(p) for p in [*loop, loop[0]]], fill="#99a4a5", width=1)
    d = max(1.1, receipt["pitch_r"] * scale * 0.55)
    for (x, y), label in zip(map(xy, stock), labels):
        layers.rectangle((x - d, y - d, x + d, y + d), fill=CAUSES[label])
    image.paste(plot, (margin, top))
    for index, (label, colour) in enumerate(CAUSES.items()):
        x = margin + (index % 3) * 347
        y = top + height + 24 + (index // 3) * 25
        draw.rectangle((x, y, x + 13, y + 13), fill=colour)
        draw.text((x + 22, y - 3), label, fill="#24292e", font_size=17)
    image.save(path)


def trace(scratch, case, level, output, picture):
    replay = scratch / f"replay-{level}"
    receipt = read(replay / "residue-data" / f"level-{level}.json")
    plan = read(replay / f"level-{level}-after.json")
    evaluated = read(replay / "metrics.json")["levels"][0]["after"]
    radius = receipt["radius_mm"]
    pitch = receipt["pitch_r"]
    chart = np.array(receipt["world_chart"])
    world_to_replay = lambda points: np.array(points).reshape(-1, 2) @ (chart[1:] - chart[0]) + chart[0]
    wf = plan["wavefront"]
    walls = Boundary(segments([pts for kind, pts in receipt["edges_r"] if kind == "Closed"]), pitch)
    centres = Boundary(segments(receipt["centre_domain_r"], close=True), pitch)
    offsets = Boundary(segments([world_to_replay(loop) for loop in wf["trace_walls"]], close=True), pitch)
    attempts = wf["level_track"]["pass_log"]
    starts = world_to_replay(
        [p["geometry"]["seed"] for p in attempts if p["end"] == "no exterior start"]
        + [g["location"] for g in plan["gaps"] if "arrival" in g["reason"]]
        + [w["at"] for w in wf.get("wall_refusals", [])
           if "arrival" in w["reason"] or "approach" in w["reason"]])
    clips = world_to_replay([p["geometry"]["end"] for p in attempts
                            if p["end"] == "cleared bank" and p["geometry"]["end"] is not None])
    sites = world_to_replay(wf.get("residue_sites", []))
    retired = world_to_replay([p for event in wf.get("field_retirements", [])
                              if event["stage"] != "bite handoff" for p in event["sites"]])
    dump = read(scratch / f"input-{level}" / f"level-{level}.json")
    tolerances = [dump["section"].get(key) or {}
                  for key in ("protected_geometry", "wall_geometry", "domain_geometry")]
    approx = [item.get("approximation", {}) for item in tolerances]
    band = (sum(a.get("chord_error_mm", 0) for a in approx[:2])
            + max(a.get("quantization_grid_mm", 0) for a in approx)) / radius or 1 / 4096
    field_pitch = wf["trace_pitch_r"]
    attribute = lambda points: classify(points, centres, walls, offsets, sites,
                                       starts, clips, retired, pitch, field_pitch, band)
    stock = np.array([(x, y) for y, lo, hi in receipt["patched"]["spans"] for x in range(lo, hi)])
    stock = np.array(receipt["origin_r"]) + (stock + 0.5) * pitch
    stock_labels = attribute(stock)
    excess = evaluated["wall_skin"]["excess_samples"]
    surface = np.array([s["surface_r"] for s in excess])
    sample_excess = np.array([s["excess_mm"] for s in excess])
    mid = surface + np.array([s["normal"] for s in excess]) * sample_excess[:, None] / (2 * radius)
    wall_labels = attribute(mid)
    # The independent wall gate includes stock within the retained buffer.
    # Compute its own attribution rather than using a nearest sliver label.
    lengths = np.array([s["length_mm"] for s in excess])
    assert np.isclose(len(stock) * (radius * pitch)**2, receipt["patched"]["area_mm2"])
    assert np.isclose(sum(lengths), evaluated["wall_skin"]["over_tolerance_mm"])
    if picture:
        figure(output / picture, receipt, stock, stock_labels, case)
    for cause in CAUSES:
        on_wall = wall_labels == cause
        yield {
            "case": case, "cause": cause,
            "residue_mm2": round(np.count_nonzero(stock_labels == cause) * (radius * pitch)**2, 6),
            "excess_wall_mm": round(sum(lengths[on_wall]), 6),
            "peak_excess_mm": round(max(sample_excess[on_wall], default=0), 6),
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("--binary", type=Path, help="Run Wall and the independent replay first")
    parser.add_argument("--output", type=Path, default=Path(__file__).parent)
    args = parser.parse_args()
    cases = [(f"Bracket L{n}", n, "bracket-l3-causes.png" if n == 3 else None)
             for n in range(3, 7)] + [("Mold L11", 11, "mold-l11-causes.png")]
    if args.binary:
        args.scratch.mkdir(exist_ok=True)
        replay(args.binary.resolve(), args.scratch.resolve(), cases)
    rows = [row for case, level, picture in cases
            for row in trace(args.scratch, case, level, args.output, picture)]
    with (args.output / "causes.csv").open("w") as stream:
        writer = csv.DictWriter(stream, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


if __name__ == "__main__":
    main()
