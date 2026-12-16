"""Create an offline, side-by-side viewer for the connector experiments."""

import csv
import itertools
import json
import sys
import zipfile
from pathlib import Path

from bench import contours, poly
from extended import groups, trace

pairs = {
    "Connector · change cutting radius": [
        "neck64-control",
        "neck64-minimumCuttingRadius-0p15",
    ],
    "Connector · change width": ["geom-merge-7", "geom-merge-8"],
    "Connector · return transfer": ["geom-merge-10", "geom-merge-14"],
    "Chamber and fork · turn radius": [
        "gallery100-control",
        "gallery100-minimumCuttingRadius-2",
    ],
    "Outside entry · change width": ["geom-aperture-6p8", "geom-aperture-8p5"],
    "Outside entry · add a web": ["geom-opening-0", "geom-opening-0p05"],
    "Enclosed 8 mm slot · entry diameter": [
        "slot80-control",
        "slot80-helicalRampDiameter-2p5",
    ],
    "Between islands · change spacing": ["geom-island-gap-6p4", "geom-island-gap-7p5"],
}


def panel(z, k, stats):
    meta = json.loads(z.read(k + ".json"))
    g = meta["inputs"]["geometry"]
    outer, *holes = map(poly, g["rings"])
    target = outer.intersection(poly(g["stock"]))
    for h in holes:
        target = target.difference(h)
    paths = []
    if meta.get("exported"):
        for m, p in groups(trace(z, meta)):
            # Preserve the original XY path. Split off-plane pieces so the
            # viewer only paints floor removal on coplanar segments.
            prev = None
            for a, b in itertools.pairwise(p):
                tag = (
                    m
                    if max(abs(a[2] + 2), abs(b[2] + 2)) < 1e-5
                    else -1
                    if m != 6
                    else -2
                )
                if prev != tag:
                    paths.append([tag, round(a[0], 3), round(a[1], 3)])
                paths[-1].extend([round(b[0], 3), round(b[1], 3)])
                prev = tag
    return {
        "stats": stats,
        "paths": paths,
        "rings": list(contours(target)),
        "radius": round(meta["parameters"]["minimumCuttingRadius"] * 10, 2),
        "helix": round(meta["parameters"]["helicalRampDiameter"] * 10, 2),
    }


if __name__ == "__main__":
    with Path(__file__).with_name("extended.csv").open() as f:
        stats = {r["case"]: r for r in csv.DictReader(f)}
    with zipfile.ZipFile(sys.argv[1]) as z:
        data = {
            name: [panel(z, k, stats[k]) for k in keys] for name, keys in pairs.items()
        }
    Path(sys.argv[2]).write_text(
        Path(__file__)
        .with_name("extended.html")
        .read_text()
        .replace("/*DATA*/", json.dumps(data, separators=(",", ":")))
    )
