"""Build a self-contained top view of Fusion's native movement labels by level."""

import json
import sys
from itertools import pairwise
from pathlib import Path

from bench import here, read


def levels(name):
    groups = []
    pending = []
    for (_, _, a, _), (kind, m, b, _) in pairwise(read(name)):
        code = 0 if kind == "rapid" else m
        if not pending or pending[-1][0] != code:
            pending.append([code, round(a[0], 3), round(a[1], 3)])
        pending[-1].extend([round(b[0], 3), round(b[1], 3)])
        if code == 2:
            z = round(b[2], 3)
            if not groups or z != groups[-1][0]:
                groups.append([z, []])
            if len(pending) == 1 and groups[-1][1] and groups[-1][1][-1][0] == 2:
                groups[-1][1][-1].extend(pending[0][3:])
            else:
                groups[-1][1].extend(pending)
            pending = []
    return groups


if __name__ == "__main__":
    data = {
        p.stem: levels(p.stem)
        for p in sorted((here / "fusion").glob("*.json"))
        if json.loads(p.read_text())["operation"] == "adaptive"
    }
    Path(sys.argv[1]).write_text(
        (here / "levels.html")
        .read_text()
        .replace("/*DATA*/", json.dumps(data, separators=(",", ":")))
    )
