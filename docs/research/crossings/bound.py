"""Relax a single ordered tour to a minimum assignment of possible neighbors."""

import csv
import json
import sys
from pathlib import Path

import numpy as np
from order import predecessors
from scipy.optimize import linear_sum_assignment
from scipy.spatial.distance import cdist


def assignment(cuts, pred):
    n = len(cuts)
    before = []
    after = [0] * n
    for j, mask in enumerate(pred):
        if j:
            mask |= 1
        for i in range(j):
            if mask >> i & 1:
                mask |= before[i]
        before.append(mask)
        for i in range(j):
            if mask >> i & 1:
                after[i] |= 1 << j
    # Column zero is a free finish. Entry feeds stroke zero.
    distance = cdist([p[-1] for p in cuts], [p[0] for p in cuts])
    distance[:, 0] = 0
    for i in range(n):
        if after[i]:
            distance[i, 0] = np.inf
        for j in range(1, n):
            if i == j or before[i] >> j & 1 or after[i] & before[j]:
                distance[i, j] = np.inf
    indices = linear_sum_assignment(distance)
    return float(distance[indices].sum())


def row(t, k):
    f = t / "branches"
    r = float((t / "levels" / f"{k}.txt").read_text().split()[0])
    cuts = [
        p["p"]
        for p in json.loads((f / f"{k}.guard.json").read_text())["paths"]
        if p["t"] == 0
    ]
    study = json.loads((f / f"{k}.order").read_text())
    lower = assignment(cuts, predecessors(cuts, r))
    free = assignment(cuts, [0] * len(cuts))
    assert (
        free <= lower + 1e-6 and lower <= min(study["original"], study["found"]) + 1e-6
    )
    return {
        "case": k,
        "strokes": len(cuts),
        "original_mm": round(study["original"], 4),
        "beam_mm": round(min(study["original"], study["found"]), 4),
        "ordered_floor_mm": round(lower, 4),
        "free_floor_mm": round(free, 4),
        "truncated_steps": study["pruned"],
    }


if __name__ == "__main__":
    rows = [row(Path(sys.argv[1]), k) for k in sys.argv[2:]]
    out = csv.DictWriter(sys.stdout, rows[0], lineterminator="\n")
    out.writeheader()
    out.writerows(rows)
