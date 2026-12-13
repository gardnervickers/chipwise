"""Generate controlled floor pattern trials or inspect decoded planar feeds."""

import csv
import json
import math
import sys
from pathlib import Path

from floor_check import analyze, footprints

FLOORS = {
    "Finish lower bowl floor": 6,
    "Finish keyway floor": 11,
    "Finish edge relief floor": 9,
}
TRIALS = {
    "across": (0, False, 1),
    "along": (90, False, 1),
    "diagonal": (45, False, 1),
    "zigzag": (90, True, 1),
    "fine": (90, False, 0.5),
    "no_cleanup": (90, False, 1),
    "fine_only": (90, False, 0.5),
    "mixed": (90, True, 1),
}


def generate(folder):
    folder.mkdir(parents=True, exist_ok=True)
    for name, (angle, zig, spacing) in TRIALS.items():
        recipe = json.loads(Path(__file__).with_name("recipe.json").read_text())
        for op in recipe["operations"]:
            if op["name"] in FLOORS and not (
                name == "mixed" and FLOORS[op["name"]] == 6
            ):
                settings = op["settings"]
                settings.update(
                    pattern="zigzag" if zig else "parallel",
                    linking="zigzag" if zig else "one-way",
                    pass_angle_deg=angle,
                    boundary_cleanup=name not in ("no_cleanup", "fine_only"),
                )
                settings["stepover_mm"] *= spacing
        (folder / (name + ".json")).write_text(json.dumps(recipe, indent=2) + "\n")


if __name__ == "__main__" and sys.argv[1] == "generate":
    generate(Path(sys.argv[2]))


def direction_map(moves, face, z, radius, angle, pitch=0.125):
    """Classify the last planar feed covering each interior sample."""
    import numpy as np
    import shapely

    lo, bottom, hi, top = face.bounds
    xs, ys = (
        np.arange(lo + pitch / 2, hi, pitch),
        np.arange(bottom + pitch / 2, top, pitch),
    )
    inside = shapely.contains_xy(face.buffer(-0.1), xs[None, :], ys[:, None])
    labels = np.where(inside, 1, 0).astype("uint8")
    planar = []
    for m in moves:
        if (
            m["motion"] == "Rapid"
            or max(abs(float(m["z" + i]) - z) for i in "01") > 0.001
        ):
            continue
        x, y, u, v = (float(m[k]) for k in ("x0", "y0", "x1", "y1"))
        dx, dy = u - x, v - y
        if dx * dx + dy * dy < 1e-12:
            continue
        planar.append([round(a, 4) for a in (x, y, u, v)])
        diff = (math.degrees(math.atan2(dy, dx)) - angle) % 360
        label = 2 if min(diff, 360 - diff) <= 5 else 3 if abs(diff - 180) <= 5 else 4
        i, j = np.searchsorted(
            xs, [min(x, u) - radius, max(x, u) + radius], side="left"
        )
        k, l = np.searchsorted(
            ys, [min(y, v) - radius, max(y, v) + radius], side="left"
        )
        X, Y = xs[None, i:j] - x, ys[k:l, None] - y
        t = np.clip((X * dx + Y * dy) / (dx * dx + dy * dy), 0, 1)
        mask = (X - t * dx) ** 2 + (Y - t * dy) ** 2 <= radius**2
        labels[k:l, i:j][mask & inside[k:l, i:j]] = label
    shares = np.bincount(labels.ravel(), minlength=5)[1:] / inside.sum()
    return [round(float(a) * 100, 2) for a in shares], labels, planar


def report(folder, variant, maps):
    from PIL import Image

    from floor_check import targets

    s = json.loads((folder / "summary.json").read_text())
    with (folder / "motion.csv").open() as f:
        motion = list(csv.DictReader(f))
    swept = footprints(motion, {"31": 25, "5": 8, "3": 4, "4": 6})
    checks = {m["z_mm"]: m for m in analyze(swept, 0.1)}
    result = {
        "variant": variant,
        "planned_s": s["plan_s"],
        "model_s": s["machine_s"],
        "stock": s["stock"],
        "released": all(r["eligible"] for r in s["release"]),
        "omitted": s["omitted"],
        "trimmed": list(s["pass_omissions"]),
        "complete": s["stock_chain_complete"],
        "verified": s["posted_replay"],
        "floors": [],
    }
    for op in s["operations"]:
        if op["name"] not in FLOORS:
            continue
        z = FLOORS[op["name"]]
        feature, face = targets()[z]
        moves = [r for r in motion if r["operation"] == op["id"]]
        if not moves:
            result["floors"].append({"feature": feature, "reason": op["reason"]})
            continue
        params = {k: v["value"] for k, v in op["params"].items()}
        angle = params.get("pass_angle_deg", 90 if z != 6 else 0)
        tool_radius = {"em4": 2, "em6": 3}[params["tool"]]
        shares, labels, paths = direction_map(moves, face, z, tool_radius, angle)
        info = {
            "feature": feature,
            "angle": angle,
            "pattern": params["pattern"],
            "step": params["stepover"],
            "feed": params["feed"],
            "model_s": op["motion"]["machine_s"],
            "plunges": sum(r["kind"] == "Plunge" for r in moves),
            "uncovered_mm2": checks[z]["interior_uncovered_mm2"],
            "shares": shares,
        }
        if maps:
            maps.mkdir(exist_ok=True, parents=True)
            img = Image.fromarray(labels[::-1])
            img.putpalette(
                [18, 28, 41, 232, 74, 92, 56, 196, 174, 122, 151, 255, 238, 177, 84]
            )
            img.save(maps / f"{variant}-{feature}.png")
            (maps / f"{variant}-{feature}.json").write_text(json.dumps(paths))
        result["floors"].append(info)
    return result


if __name__ == "__main__" and sys.argv[1] == "report":
    base = Path(sys.argv[2])
    results = [report(base / v, v, base / "maps") for v in sys.argv[3:]]
    print(json.dumps(results, indent=2))
