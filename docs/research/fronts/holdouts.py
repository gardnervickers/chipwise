"""Three further planar challenges for the frozen scheduling rules."""

import os
import subprocess
import sys
from pathlib import Path

from shapely import affinity, box, union_all
from shapely.geometry.polygon import orient

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "continuous-eval"))
from evaluate import write_level


def cases():
    yield (
        "offset",
        2.5,
        affinity.rotate(
            union_all([box(-7, -6, 7, 6), box(6, -5, 21, -1), box(18, -11, 28, 8)]), 27
        ),
    )
    yield (
        "tee",
        3,
        union_all([box(-21, 0, 21, 8), box(-4, -17, 4, 3), box(-8, -20, 8, -10)]),
    )
    yield (
        "stairs",
        2,
        union_all(
            [
                box(0, 0, 11, 14),
                box(9, 3, 17, 14),
                box(15, 6, 25, 14),
                box(22, 10, 33, 14),
            ]
        ),
    )


if __name__ == "__main__":
    root = Path(sys.argv[1])
    for k, r, p in cases():
        level = root / "levels" / f"{k}.txt"
        ring = lambda poly: list(orient(poly).exterior.coords)[:-1]
        write_level(level, r, 0.3 * r, [ring(p)], [ring(p.buffer(r, quad_segs=96))])
        env = dict(
            os.environ,
            ADAPTIVE_TROCHOID_WIDTH=str(1.25 * r),
            ADAPTIVE_MIN_WIDTH=str(max(0.5 * r, min(0.75 * r, 3.0))),
            ADAPTIVE_LINK_CLEARANCE=str(0.05 + 2.5 * r / 24),
        )
        path = root / "branches" / f"{k}.continuous.json"
        path.write_bytes(
            subprocess.check_output([root / "driver", level, "--continuous"], env=env)
        )
