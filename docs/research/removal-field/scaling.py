"""Median extraction times without stock evaluation or serialization."""

import csv
import resource
import statistics
import sys
import time

from coupons import oval, rectangle
from field import solve
from variants import polar


def profile():
    writer = csv.writer(sys.stdout)
    writer.writerow(
        [
            "case",
            "size",
            "edges",
            "method",
            "median_ms",
            "chords",
            "links",
            "process_peak_raw",
        ]
    )
    for kind, size, shape in [
        *(("circle", 15, oval(15, 15, n)) for n in [100, 200, 400, 800]),
        *(("ellipse", 20, oval(20, 10, n)) for n in [100, 200, 400, 800]),
        *(("strip", k, rectangle(0, 0, k, 10)) for k in [40, 80, 160, 320]),
        *(("square", k, rectangle(0, 0, k, k)) for k in [12, 24, 48, 96]),
    ]:
        p = [complex(x, y) for x, y in shape]
        for what in ("march", "polar") if kind in ("circle", "ellipse") else ("march",):
            runs = []
            for _ in range(4):
                start = time.perf_counter_ns()
                path = (
                    solve(3, 0.9, p)
                    if what == "march"
                    else polar(3, 0.9, p, 0, 1, 1, 1, 1)
                )
                runs.append((time.perf_counter_ns() - start) * 1e-6)
            writer.writerow(
                [
                    kind,
                    size,
                    len(p),
                    what,
                    round(statistics.median(runs[1:]), 2),
                    sum(len(ps) - 1 for _, ps in path),
                    sum(k == 1 for k, _ in path),
                    resource.getrusage(resource.RUSAGE_SELF).ru_maxrss,
                ]
            )
            sys.stdout.flush()


if __name__ == "__main__":
    profile()
