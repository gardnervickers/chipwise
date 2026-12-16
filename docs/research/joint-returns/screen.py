"""Check swept-history containment, including outside the initial material."""

import json
import subprocess
import sys
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path


def build(t):
    here = Path(__file__).resolve().parent
    src = (here.parent / "continuous-eval/replay.rs").read_text().split("fn main()")[0]
    path = t / "screen.rs"
    path.write_text(src + (here / "screen.rs").read_text())
    subprocess.run(
        ["rustc", "--edition=2024", "-O", "-A", "dead_code", path, "-o", t / "screen"],
        check=True,
    )


def inspect(t, r, paths, n=480, step=0.027):
    command = [r, step, n, len(paths)]
    for path in paths:
        command.extend((path["t"], len(path["p"])))
        for a, b in path["p"]:
            command.extend((a, b))
    result = subprocess.check_output(
        [t / "screen"], input=" ".join(map(str, command)), text=True
    )
    bad = defaultdict(list)
    for line in result.splitlines():
        i, j = map(int, line.split())
        bad[i].append(j)
    return bad


def analyze(job):
    t, k = job
    r = float((t / "levels" / f"{k}.txt").read_text().split()[0])
    paths = json.loads((t / "branches" / f"{k}.guard.json").read_text())["paths"]
    bad = inspect(t, r, paths, 915, 0.018)
    print(
        k,
        len(bad),
        [
            (i, len(paths[i]["p"]) - 1, min(js), max(js))
            for i, js in list(bad.items())[:5]
        ],
        flush=True,
    )


if __name__ == "__main__":
    t = Path(sys.argv[1])
    build(t)
    with ProcessPoolExecutor(max_workers=3) as pool:
        list(pool.map(analyze, [(t, k) for k in sys.argv[2:]]))
