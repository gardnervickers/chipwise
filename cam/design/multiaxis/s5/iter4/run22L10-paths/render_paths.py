#!/usr/bin/env python3
"""Draw S5 tracker-on (link choice on) level paths as planned, from existing 22L10/22L11 outputs.

Cuts are coloured by the planner that produced them (tracker, wavefront fallback region,
default wall finisher), links are thin, residue is shaded and slivers are outlined in red.
No re-planning: reads level-N-after.json, the section dump and (where present) the evaluator
residue replay.
"""

import argparse
import json
import math
from collections import Counter, defaultdict
from pathlib import Path

import matplotlib
import numpy as np

matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.collections import LineCollection, PatchCollection
from matplotlib.patches import Rectangle, Polygon
from matplotlib.lines import Line2D
from matplotlib.path import Path as MPath
from matplotlib.patches import PathPatch

TRACKER, FALLBACK, WALLFIN = "tracker", "wavefront_fallback", "default_wall_finisher"
COLORS = {TRACKER: "#1f6fb2", FALLBACK: "#e07b00", WALLFIN: "#8e2bb0"}
LABELS = {
    TRACKER: "Level tracker cut",
    FALLBACK: "Wavefront fallback region cut",
    WALLFIN: "Default wall-finisher cut",
}
CUT_KINDS = {"Cut", "WallContour"}


class Affine:
    """Map from lattice/chart coordinates given images of (0,0), (1,0), (0,1)."""

    def __init__(self, basis):
        (self.ox, self.oy), (x1, y1), (x2, y2) = basis
        self.ax, self.ay = x1 - self.ox, y1 - self.oy
        self.bx, self.by = x2 - self.ox, y2 - self.oy

    def forward(self, u, v):
        return self.ox + u * self.ax + v * self.bx, self.oy + u * self.ay + v * self.by

    def inverse(self, x, y):
        det = self.ax * self.by - self.ay * self.bx
        dx, dy = x - self.ox, y - self.oy
        return (self.by * dx - self.bx * dy) / det, (-self.ay * dx + self.ax * dy) / det


def row_ranges(spans):
    rows = defaultdict(list)
    for row, start, end in spans:
        rows[row].append((start, end))
    return rows


def contains(rows, col, row):
    return any(a <= col < b for a, b in rows.get(row, ()))


class Source:
    """Attribute a cut to the fallback that owns it by tool-disk overlap with handoff stock.

    A footprint's live cells are stock still present when the tracker handed the region off.
    A chord cut before the handoff cannot overlap them (it would have removed them), so a
    chord whose tool disk, shrunk by two raster cells, reaches a live cell was cut by that
    fallback. Wall-finisher footprints take precedence over region fallbacks.
    """

    def __init__(self, footprints, radius):
        self.points = {}
        if not footprints:
            return
        lattice = Affine(footprints[0]["raster_basis"])
        step = math.hypot(lattice.ax, lattice.ay)
        self.reach = radius - 2 * step
        for label, kind in ((WALLFIN, "tracker_wall_fallback"), (FALLBACK, "tracker_region_fallback")):
            cells = [lattice.forward(col, row)
                     for f in footprints if f["kind"] == kind
                     for row, a, b in f["live_spans"] for col in range(a, b)]
            if cells:
                self.points[label] = np.array(cells)

    def classify_all(self, mids):
        labels = np.full(len(mids), TRACKER, dtype=object)
        if not len(mids):
            return labels
        mids = np.asarray(mids)
        for label in (FALLBACK, WALLFIN):  # wall last so it wins
            cells = self.points.get(label)
            if cells is None:
                continue
            hit = np.zeros(len(mids), dtype=bool)
            for i in range(0, len(mids), 256):
                chunk = mids[i:i + 256]
                d2 = ((chunk[:, None, :] - cells[None, :, :]) ** 2).sum(axis=2)
                hit[i:i + 256] = (d2 <= self.reach ** 2).any(axis=1)
            labels[hit] = label
        return labels


def components(cells):
    cells = set(cells)
    while cells:
        stack = [cells.pop()]
        comp = []
        while stack:
            c, r = stack.pop()
            comp.append((c, r))
            for n in ((c - 1, r), (c + 1, r), (c, r - 1), (c, r + 1)):
                if n in cells:
                    cells.remove(n)
                    stack.append(n)
        yield comp


def draw_polylines(ax, polylines, **style):
    for line in polylines or []:
        xs, ys = zip(*line)
        ax.plot(xs, ys, **style)


def render(args):
    plan = json.loads(Path(args.plan).read_text())
    section = json.loads(Path(args.section).read_text())["section"]
    footprints = (plan.get("wavefront") or {}).get("fallback_footprints", [])
    source = Source(footprints, float(json.loads(Path(args.section).read_text())["tool_radius"]))

    fig, ax = plt.subplots(figsize=(13, 9.5), dpi=args.dpi)
    ax.set_aspect("equal")
    ax.set_facecolor("white")

    # Part (protected) filled, stock outline.
    rings = section.get("protected_polylines") or []
    if rings:
        verts, codes = [], []
        for ring in rings:
            verts += [tuple(q) for q in ring] + [tuple(ring[0])]
            codes += [MPath.MOVETO] + [MPath.LINETO] * (len(ring) - 1) + [MPath.CLOSEPOLY]
        ax.add_patch(PathPatch(MPath(verts, codes), facecolor="#d9dee3", edgecolor="#8a96a3", lw=0.6, zorder=1))
    draw_polylines(ax, section.get("stock_polylines"), color="#4b5563", lw=0.8, zorder=1)

    # Residue and slivers from the evaluator replay.
    residue_mm2 = sliver_mm2 = None
    slivers = 0
    if args.residue and Path(args.residue).exists():
        rep = json.loads(Path(args.residue).read_text())
        chart = Affine(rep["world_chart"])  # world -> r
        ox, oy, p = rep["origin_r"][0], rep["origin_r"][1], rep["pitch_r"]
        cell_mm = p * rep["radius_mm"]

        def world(c, r):
            return chart.inverse(ox + p * c, oy + p * r)

        patched = rep["patched"]
        rects = []
        for row, a, b in patched["spans"]:
            x0, y0 = world(a, row)
            x1, y1 = world(b, row + 1)
            rects.append(Rectangle((min(x0, x1), min(y0, y1)), abs(x1 - x0), abs(y1 - y0)))
        ax.add_collection(PatchCollection(rects, facecolor="#f4c27a", edgecolor="none", alpha=0.75, zorder=2))
        sliver_cells = [(c, r) for r, a, b in patched["sliver_spans"] for c in range(a, b)]
        srects = []
        for r, a, b in patched["sliver_spans"]:
            x0, y0 = world(a, r)
            x1, y1 = world(b, r + 1)
            srects.append(Rectangle((min(x0, x1), min(y0, y1)), abs(x1 - x0), abs(y1 - y0)))
        ax.add_collection(PatchCollection(srects, facecolor="#d62728", edgecolor="none", alpha=0.9, zorder=3))
        for comp in components(sliver_cells):
            slivers += 1
            cs = [c for c, _ in comp]
            rs = [r for _, r in comp]
            (x0, y0), (x1, y1) = world(min(cs), min(rs)), world(max(cs) + 1, max(rs) + 1)
            pad = 0.6
            ax.add_patch(Rectangle((min(x0, x1) - pad, min(y0, y1) - pad), abs(x1 - x0) + 2 * pad,
                                   abs(y1 - y0) + 2 * pad, fill=False, edgecolor="#d62728", lw=0.7, zorder=6))
        residue_mm2 = sum(b - a for _, a, b in patched["spans"]) * cell_mm * cell_mm
        sliver_mm2 = len(sliver_cells) * cell_mm * cell_mm

    # Paths.
    pts = plan["after_path"]
    cuts = defaultdict(list)
    fed, air = [], []
    cut_mm = Counter()
    cut_segs = []
    for a, b in zip(pts, pts[1:]):
        seg = ((a["x"], a["y"]), (b["x"], b["y"]))
        if b["kind"] in CUT_KINDS:
            cut_segs.append(seg)
        elif b["kind"] in ("Link", "Ramp"):
            fed.append(seg)
        else:  # Rapid, Retract, Plunge
            air.append(seg)
    mids = [((a[0] + b[0]) / 2, (a[1] + b[1]) / 2) for a, b in cut_segs]
    for seg, label in zip(cut_segs, source.classify_all(mids)):
        cuts[label].append(seg)
        cut_mm[label] += math.dist(*seg)
    ax.add_collection(LineCollection(air, colors="#9aa3ad", linewidths=0.35, linestyles=(0, (2, 2)), zorder=4))
    ax.add_collection(LineCollection(fed, colors="#3a8f5a", linewidths=0.45, zorder=4))
    for label in (TRACKER, FALLBACK, WALLFIN):
        if cuts[label]:
            ax.add_collection(LineCollection(cuts[label], colors=COLORS[label], linewidths=0.9, zorder=5))

    # Fallback events.
    for f in plan.get("fallbacks", []):
        if f["kind"] in ("tracker_region_fallback", "tracker_wall_fallback"):
            x, y = f["location"]
            ax.plot([x], [y], marker="X", ms=7, mec="black", mew=0.5,
                    color=COLORS[FALLBACK if f["kind"] == "tracker_region_fallback" else WALLFIN], zorder=7)

    xs = [q["x"] for q in pts] + [x for poly in section.get("stock_polylines") or [] for x, _ in poly]
    ys = [q["y"] for q in pts] + [y for poly in section.get("stock_polylines") or [] for _, y in poly]
    m = 3
    ax.set_xlim(min(xs) - m, max(xs) + m)
    ax.set_ylim(min(ys) - m, max(ys) + m)
    ax.tick_params(labelsize=7)
    ax.set_xlabel("x mm", fontsize=8)
    ax.set_ylabel("y mm", fontsize=8)

    total = sum(cut_mm.values()) or 1
    parts = [f"{LABELS[k].split(' cut')[0].lower()} {cut_mm[k]:.0f} mm ({100 * cut_mm[k] / total:.0f}%)"
             for k in (TRACKER, FALLBACK, WALLFIN) if cut_mm[k]]
    title = f"{args.title}"
    sub = "Cut length: " + ", ".join(parts)
    if residue_mm2 is not None:
        sub += f"\nResidue {residue_mm2:.1f} mm²  ·  {slivers} slivers ({sliver_mm2:.1f} mm²)"
    else:
        sub += "\nResidue overlay not available for this level (no evaluator residue data saved)"
    ev = Counter(f["kind"] for f in plan.get("fallbacks", []) if f["kind"].startswith("tracker_"))
    sub += f"  ·  fallback events: {ev['tracker_region_fallback']} region, {ev['tracker_wall_fallback']} wall finisher"
    ax.set_title(sub, fontsize=8.5, loc="left", color="#333")
    fig.suptitle(title, x=0.02, ha="left", fontsize=13, fontweight="bold")

    handles = [Line2D([], [], color=COLORS[k], lw=2, label=LABELS[k]) for k in (TRACKER, FALLBACK, WALLFIN)]
    handles += [
        Line2D([], [], color="#3a8f5a", lw=0.8, label="Fed link / ramp (stay down)"),
        Line2D([], [], color="#9aa3ad", lw=0.8, ls=(0, (2, 2)), label="Rapid / lift"),
        Rectangle((0, 0), 1, 1, facecolor="#f4c27a", label="Residue left"),
        Rectangle((0, 0), 1, 1, facecolor="#d62728", label="Sliver (boxed)"),
        Line2D([], [], marker="X", ls="", color="#888", mec="black", label="Fallback event"),
        Rectangle((0, 0), 1, 1, facecolor="#d9dee3", edgecolor="#8a96a3", label="Part"),
    ]
    ax.legend(handles=handles, loc="upper center", bbox_to_anchor=(0.5, -0.07), ncol=5, fontsize=7.5, frameon=False)
    fig.tight_layout()
    fig.savefig(args.out, dpi=args.dpi)
    print(args.out, dict(cut_mm), residue_mm2, slivers)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--plan", required=True)
    p.add_argument("--section", required=True)
    p.add_argument("--residue")
    p.add_argument("--title", required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--dpi", type=int, default=150)
    render(p.parse_args())
