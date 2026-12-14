#!/usr/bin/env python3
"""Side and 3D close-ups of a few Cross finish passes, before vs after.

Usage: closeup.py BEFORE_DIR AFTER_DIR OUT_PNG [--x0 20 --x1 24]
Each DIR is an analyse.py --out directory holding data/mold-top-toolpaths.json.gz.
"""

import argparse
import base64
import gzip
import json
import struct
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
from mpl_toolkits.mplot3d.art3d import Line3DCollection

COLORS = {
    "cut": "#8a8a8a",
    "lead": "#d9a400",
    "ramp": "#ff7f00",
    "plunge": "#b000b0",
    "link": "#ff1a1a",
    "retract": "#ff1a1a",
    "rapid": "#2b6cff",
}


def op_lines(directory, op_prefix="top-parallel_finish"):
    paths = json.load(gzip.open(Path(directory) / "data" / "mold-top-toolpaths.json.gz", "rt"))
    op = next((op for op in paths["ops"] if op["id"].startswith(op_prefix)), None)
    if op is None:
        return []
    raw = base64.b64decode(op["segments"])
    segs = [struct.unpack_from("<6f", raw, k) for k in range(0, len(raw), 24)]
    out, k = [], 0
    for motion in op["motions"]:
        n = motion["segments"]
        out += [(motion["move"], s) for s in segs[k : k + n]]
        k += n
    return out


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("before")
    parser.add_argument("after")
    parser.add_argument("out")
    parser.add_argument("--x0", type=float, default=20.0)
    parser.add_argument("--x1", type=float, default=23.0)
    parser.add_argument("--zmin", type=float, default=-40.0)
    args = parser.parse_args()
    fig = plt.figure(figsize=(16, 11), dpi=110)
    for col, (label, directory) in enumerate([("before (Incoming)", args.before), ("after (Rolling)", args.after)]):
        lines = [
            (kind, s)
            for kind, s in op_lines(directory)
            if args.x0 <= min(s[0], s[3]) and max(s[0], s[3]) <= args.x1
        ]
        side = fig.add_subplot(2, 2, 1 + col)
        for kind, color in COLORS.items():
            chosen = [((s[1], s[2]), (s[4], s[5])) for k, s in lines if k == kind]
            if chosen:
                from matplotlib.collections import LineCollection

                side.add_collection(
                    LineCollection(
                        chosen,
                        colors=color,
                        linewidths=0.4 if kind in ("cut", "rapid") else 1.2,
                        linestyles="dashed" if kind == "rapid" else "solid",
                        label=kind,
                    )
                )
        side.autoscale()
        side.set_ylim(bottom=max(side.get_ylim()[0], args.zmin))
        side.set_xlabel("Y mm")
        side.set_ylabel("Z mm")
        if not lines:
            label += " — op not generated"
        side.set_title(f"{label}: passes with {args.x0} ≤ X ≤ {args.x1}, side view (Y-Z)", fontsize=9)
        side.legend(fontsize=7, loc="lower right")
        ax = fig.add_subplot(2, 2, 3 + col, projection="3d")
        for kind, color in COLORS.items():
            chosen = [((s[0], s[1], s[2]), (s[3], s[4], s[5])) for k, s in lines if k == kind]
            if chosen:
                ax.add_collection3d(
                    Line3DCollection(chosen, colors=color, linewidths=0.4 if kind in ("cut", "rapid") else 1.0)
                )
        xs = [v for _, s in lines for v in (s[0], s[3])]
        ys = [v for _, s in lines for v in (s[1], s[4])]
        zs = [v for _, s in lines for v in (s[2], s[5])]
        if xs:
            ax.set_xlim(min(xs), max(xs))
            ax.set_ylim(min(ys), max(ys))
            ax.set_zlim(max(min(zs), args.zmin), max(zs))
        ax.view_init(elev=25, azim=-60)
        ax.set_title(f"{label}: 3D", fontsize=9)
    fig.tight_layout()
    fig.savefig(args.out)


if __name__ == "__main__":
    main()
