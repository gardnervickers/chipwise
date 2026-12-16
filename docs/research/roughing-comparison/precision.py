"""Ablate field output quantization and boundary density on original inputs."""

import argparse
import json
import sys
from pathlib import Path

from score import rings
from shapely.geometry.polygon import orient

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "removal-field"))
import field


def probe(level, compress):
    radius, width, poly = field.ring(level)
    if compress:
        region = rings(level, "D")
        step = radius / 300
        reduced = region.simplify(step).buffer(-1.1 * step, join_style="mitre")
        if (
            reduced.is_empty
            or reduced.geom_type != "Polygon"
            or reduced.interiors
            or not region.covers(reduced)
        ):
            raise ValueError("No single contained simplified region")
        poly = [complex(x, y) for x, y in list(orient(reduced).exterior.coords)[:-1]]
    paths = field.solve(radius, width, poly)
    return {
        "paths": [
            {"t": kind, "p": [[pt.real, pt.imag] for pt in points]}
            for kind, points in paths
        ]
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("level", type=Path)
    parser.add_argument("--compress", action="store_true")
    args = parser.parse_args()
    json.dump(probe(args.level, args.compress), sys.stdout)
