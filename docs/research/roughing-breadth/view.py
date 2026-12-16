import csv
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
out = Path(sys.argv[2])


def vec(p):
    return [[round(x, 4), round(y, 4)] for x, y in p]


cases = {}
with (root / "scores.csv").open() as stream:
    for row in csv.DictReader(stream):
        k = row["case"]
        name = row["method"]
        if not k in cases:
            lines = (root / "levels" / f"{k}.txt").read_text().splitlines()
            r, w = map(float, lines[0].split())
            rings = []
            for line in lines[1:]:
                if line.startswith("M "):
                    xy = iter(map(float, line.split()[2:]))
                    rings.append(vec(zip(xy, xy)))
            cases[k] = {"stock": rings, "r": r, "w": w, "options": {}}
        path = root / "paths" / f"{k}.{name}.json"
        if row["status"] == "measured":
            ps = json.loads(path.read_text())["paths"]
            row["paths"] = [[p["t"], vec(p["p"])] for p in ps]
        cases[k]["options"][name] = row
out.write_text(
    (Path(__file__).with_name("compare.html"))
    .read_text()
    .replace("/*DATA*/", json.dumps(cases, separators=(",", ":")))
)
print(out, out.stat().st_size)
