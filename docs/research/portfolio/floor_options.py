"""Build flat-finish option experiments from the saved plate recipe."""

import json
import sys
from pathlib import Path

CASES = {
    "aliases": {
        "Finish lower bowl floor": {
            "pattern": "offset-outside-in",
            "pass_angle_deg": 41,
        },
        "Finish bowl shelf": {"pattern": "offset"},
        "Finish keyway floor": {"pattern": "zigzag", "linking": "one-way"},
        "Finish edge relief floor": {
            "pattern": "parallel",
            "linking": "zigzag",
            "pass_angle_deg": 90,
        },
    },
    "inside": {
        "Finish lower bowl floor": {"pattern": "offset"},
        "Finish bowl shelf": {"pass_angle_deg": 58},
        "Finish keyway floor": {"floor_entry": "ramp"},
        "Finish edge relief floor": {"max_stay_down_mm": 0.0},
    },
    "rate": {
        "Finish lower bowl floor": {"surface_finish_ra": 1.6},
        "Finish bowl shelf": {"surface_finish_ra": 0.2},
        "Finish keyway floor": {"surface_finish_ra": 0.4},
        "Finish edge relief floor": {"surface_finish_ra": 0.1},
    },
    "tight": {
        name: {"surface_finish_ra": 0.01}
        for name in [
            "Finish lower bowl floor",
            "Finish bowl shelf",
            "Finish keyway floor",
            "Finish edge relief floor",
        ]
    },
    "reverse": {
        "Finish lower bowl floor": {"cut_direction": "conventional"},
        "Finish bowl shelf": {"cut_direction": "conventional"},
        "Finish keyway floor": {"cut_direction": "conventional"},
        "Finish edge relief floor": {"cut_direction": "conventional"},
    },
    "defaults": {
        name: {"tool": tool}
        for name, tool in [
            ("Finish lower bowl floor", "em6"),
            ("Finish keyway floor", "em4"),
            ("Finish bowl shelf", "em6"),
            ("Finish edge relief floor", "em6"),
        ]
    },
}
if __name__ == "__main__":
    root = Path(sys.argv[1])
    root.mkdir(parents=True, exist_ok=True)
    for tag, changes in CASES.items():
        recipe = json.loads(
            (
                Path(__file__).resolve().parents[1] / "prismatic" / "recipe.json"
            ).read_text()
        )
        for op in recipe["operations"]:
            if op["name"] in changes:
                if tag == "defaults":
                    op["settings"].clear()
                op["settings"].update(changes[op["name"]])
        (root / (tag + ".json")).write_text(json.dumps(recipe, indent=2) + "\n")


def review(root):
    import csv
    import hashlib
    from collections import defaultdict

    for tag in ["original", "zigzag", *CASES]:
        run = root / tag
        if not (run / "summary.json").exists():
            continue
        s = json.loads((run / "summary.json").read_text())
        rows = defaultdict(list)
        with (run / "motion.csv").open() as f:
            for row in csv.DictReader(f):
                rows[row["operation"]].append(
                    tuple(
                        row[k]
                        for k in (
                            "kind",
                            "motion",
                            "tool",
                            "x0",
                            "y0",
                            "z0",
                            "x1",
                            "y1",
                            "z1",
                        )
                    )
                )
        for op in s["operations"]:
            if op["kind"] != "flat_finish":
                continue
            motion = rows[op["id"]]
            settings = {k: v["value"] for k, v in op["params"].items()}
            print(
                tag,
                op["name"],
                settings.get("pattern"),
                settings.get("linking"),
                settings.get("stepover_mm"),
                round(settings.get("feed_mm_min", 0), 3),
                len(motion),
                hashlib.sha256(repr(motion).encode()).hexdigest()[:12],
                round(op.get("motion", {}).get("machine_s", 0), 2),
                op.get("reason") or "",
            )


if __name__ == "__main__":
    review(Path(sys.argv[1]))
