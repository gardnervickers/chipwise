"""Inspect directed, posted finishing cuts at selected plate edges.

Run with one plate_plan output directory per argument. Report cutter-centre
travel. A cut label denotes the posted motion role; actual removal is
measured separately from chronological replay.
"""

import argparse
import csv
import json
from collections import defaultdict
from pathlib import Path

MOUTH_X = 88.0
TOL_MM = 0.001
# Within 0.1 mm of nominal tool tangency to each selected west wall, away
# from its corner radii. In the cavity, +X points away from that wall.
WEST_SECTIONS = {
    "Finish keyway floor": (64.0, 25.0, 33.0),
    "Finish keyway walls": (64.0, 25.0, 33.0),
    "Finish lower bowl floor": (18.0, 25.0, 33.0),
    "Finish lower bowl walls": (18.0, 25.0, 33.0),
    "Finish bowl shelf": (14.0, 25.0, 33.0),
    "Finish shelf walls": (14.0, 25.0, 33.0),
}


def inside_west_section(start, end, section):
    x, y_min, y_max = section
    if max(start[1], end[1]) < y_min or min(start[1], end[1]) > y_max:
        return False
    # Inspect the part of the segment within the central Y window.
    delta_y = end[1] - start[1]
    if abs(delta_y) <= TOL_MM:
        clip = [0.0, 1.0]
    else:
        clip = sorted((y - start[1]) / delta_y for y in (y_min, y_max))
        clip = [max(0.0, clip[0]), min(1.0, clip[1])]
    xs = [start[0] + t * (end[0] - start[0]) for t in clip]
    return min(xs) <= x + 0.1 and max(xs) >= x - 0.1


def direction(start, end):
    delta_x = end[0] - start[0]
    if abs(delta_x) <= TOL_MM:
        return "along"
    return "toward_minus_x" if delta_x < 0 else "toward_plus_x"


def examine(source):
    summary = json.loads((source / "summary.json").read_text())
    names = {operation["id"]: operation["name"] for operation in summary["operations"]}
    details = defaultdict(lambda: defaultdict(list))
    with (source / "motion.csv").open(newline="") as file:
        for row in csv.DictReader(file):
            if row["kind"] != "Cut":
                continue
            start, end = (
                tuple(float(row[f"{axis}{index}"]) for axis in "xyz") for index in (0, 1)
            )
            if abs(start[2] - end[2]) > TOL_MM or start[:2] == end[:2]:
                continue
            name = names.get(row["operation"])
            if name in WEST_SECTIONS:
                if not inside_west_section(start, end, WEST_SECTIONS[name]):
                    continue
            elif name in ("Finish edge relief walls", "Finish edge relief floor"):
                if all(abs(x - MOUTH_X) > TOL_MM for x in (start[0], end[0])):
                    continue
            else:
                continue
            details[name][direction(start, end)].append(
                {"line": int(row["line"]), "from": start, "to": end}
            )
    return {
        name: {
            heading: {"segments": len(records), "first": records[0]}
            for heading, records in directions.items()
        }
        for name, directions in details.items()
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", type=Path, nargs="+")
    arguments = parser.parse_args()
    print(json.dumps({str(path): examine(path) for path in arguments.runs}, indent=2))
