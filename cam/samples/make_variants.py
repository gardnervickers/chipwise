#!/usr/bin/env python3
"""Build and qualify a deterministic held-out pool with the Chipwise CAM CLI."""

import argparse
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
import hashlib
import json
import math
from pathlib import Path
import random
import re
import shutil
import subprocess
import tempfile


PARTS = ("bracket", "manifold", "mold")
POOL_DIR = "variants"
COUNT_LABELS = {
    "accepted": "Accepted",
    "cad": "CAD rejections",
    "refused": "Default adaptive refusals",
    "missing": "Missing roughing toolpaths",
    "error": "App errors",
}
STEPDOWN_MM = {6: (0.85, 1.20), 10: (2.6, 3.8), 12: (4.0, 5.6)}
MAX_STEPOVER_MM = {6: 0.65, 10: 1.5, 12: 2.2}


def seed(round_number, commit):
    data = f"{round_number}:{commit.lower()}".encode("ascii")
    return int.from_bytes(hashlib.sha256(data).digest(), "big")


def round_number(value):
    number = int(value)
    if number < 0:
        raise argparse.ArgumentTypeError("round must be nonnegative")
    return number


def commit_sha(value):
    if not re.fullmatch(r"[0-9a-fA-F]{40}", value):
        raise argparse.ArgumentTypeError("provide the full 40-digit Git commit SHA")
    return value.lower()


def add_seed_arguments(parser):
    parser.add_argument("--round", type=round_number, required=True)
    parser.add_argument("--commit", type=commit_sha, required=True)


def geometry_parameters(name, rng):
    def mm(low, high):
        return round(rng.uniform(low, high), 2)

    if name == "bracket":
        return dict(
            open_width=mm(19, 24), open_length=mm(26, 31), open_y=mm(-3, 3),
            open_draft=mm(0.5, 2.5), slot_width=mm(17, 20), slot_length=mm(31, 37),
            slot_xy=(mm(-2, 2), mm(25, 26)), pocket_xy=(mm(-11, -8), mm(-2, 0)),
            pocket_diameter=mm(21, 24), open_side=rng.choice(("-x", "+x")),
        )
    if name == "manifold":
        return dict(
            pocket_xy=(mm(-13, -11), mm(-0.8, 0.8)),
            pocket_size=(mm(59, 62), mm(44, 46)),
            pocket_depth=mm(19, 23), pocket_draft=mm(0.5, 2),
            side_pocket_x=mm(34.5, 36), side_pocket_width=mm(19, 21),
            notch_width=mm(9, 10.5), open_side=rng.choice(("+y", "-y")),
        )
    return dict(
        recess_xy=(mm(24, 28), mm(13, 17)), recess_radius=mm(14, 16),
        pocket_xy=(mm(27, 30), mm(-23, -21)), pocket_size=(mm(31, 35), mm(24, 27)),
        pocket_depth=mm(10, 13), pocket_draft=mm(4, 9), open_side=rng.choice(("-x", "+x")),
    )


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def cam_plan(cam, step, job, work):
    output = work / "plan.json"
    job_path = work / "job.json"
    write_json(job_path, job)
    result = subprocess.run(
        [cam, "plan", step, "--job", job_path, "--out", output],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    if result.returncode != 0:
        return None
    return json.loads(output.read_text())


def top_roughing_job(cam, step, stock, work):
    # An empty tool selection lets the app discover operation IDs without cutting.
    job = {"stock": stock, "setups": [{"id": "top", "side": "top"}]}
    outline = cam_plan(cam, step, {**job, "tools": {"restrict": True, "allowed": []}}, work)
    if outline is None:
        return None
    job["operations"] = [
        {"id": op["id"], "setup": op["setup"], "kind": op["kind"], "enabled": False}
        for op in outline["job"]["operations"]
    ]
    return job


def roughing_status(plan, rough, tool):
    if plan is None:
        return "error"
    outcome = next((op for op in plan["operation_outcomes"] if op["id"] == rough["id"]), {})
    if outcome.get("status") == "refused":
        return "refused"
    paths = (
        path for program in plan["programs"] if program["setup"] == "top"
        for path in program["toolpaths"]
    )
    if outcome.get("status") != "planned" or not any(
        path["op"] == rough["id"] and path["tool"] == tool and path["spans"] for path in paths
    ):
        return "missing"
    if any(op["enabled"] and op["id"] != rough["id"] for op in plan["job"]["operations"]):
        return "error"
    return "accepted"


def qualify(cam, step, stock, settings, work):
    job = top_roughing_job(cam, step, stock, work)
    if job is None:
        return "error", None
    rough_ops = [op for op in job["operations"] if op["kind"] == "roughing" and op["setup"] == "top"]
    if len(rough_ops) != 1:
        return "missing", None
    rough = rough_ops[0]
    rough["enabled"] = True
    tool = settings["tool"]
    rough["overrides"] = settings
    status = roughing_status(cam_plan(cam, step, job, work), rough, tool)
    if status != "accepted":
        return status, None
    if tool != "em12":
        rough["overrides"] = {"strategy": "adaptive", "tool": "em12"}
        status = roughing_status(cam_plan(cam, step, job, work), rough, "em12")
        if status != "accepted":
            return status, None
        rough["overrides"] = settings
    return "accepted", job


def generate_part(args, staging, name, part_seed):
    from build123d import Axis, export_step
    from make_samples import bracket, manifold, mold

    counts = Counter()
    rng = random.Random(part_seed)
    build = dict(zip(PARTS, (bracket, manifold, mold)))[name]
    folder = staging / POOL_DIR / name
    folder.mkdir(parents=True, exist_ok=True)
    work = staging / f"scratch-{name}"
    work.mkdir()
    # Keep the small cutter in the shallower blanks, where there is more
    # reach margin for whole-stock top roughing.
    diameters = [10, 12] if name == "manifold" else [6, 10, 12]
    rng.shuffle(diameters)
    for attempt in range(args.count * 12):
        parameters = geometry_parameters(name, rng)
        angle = rng.choice((90, 180, 270))
        if rng.randrange(2):
            angle += round(rng.uniform(-18, 18), 2)
        try:
            # Bake the rotation into the solid. A placed instance produces
            # an assembly with multiple STEP unit contexts.
            part = build(**parameters).rotate(Axis.Z, angle, transform=True)
            if len(part.solids()) != 1 or not part.is_valid or part.volume <= 0:
                raise ValueError("expected one valid solid")
        except (ValueError, RuntimeError):
            counts["cad"] += 1
            continue

        # Advance through tool sizes even after a refusal so a difficult
        # tool/geometry combination does not pin the remaining candidates.
        diameter = diameters[attempt % len(diameters)]
        engagement = rng.choice((45.6, 50.0, 55.0, 60.0))
        engagement_pct = 100 * math.sin(math.radians(engagement) / 2) ** 2
        radial_limit = min(diameter * engagement_pct / 100, MAX_STEPOVER_MM[diameter])
        settings = {
            "strategy": "adaptive",
            "tool": f"em{diameter}",
            "max_engagement_pct": round(engagement_pct, 6),
            "stepover_mm": round(radial_limit * rng.uniform(0.8, 0.95), 2),
            "stepdown_mm": round(rng.uniform(*STEPDOWN_MM[diameter]), 2),
        }
        stock = {
            "kind": "offsets",
            "min": [round(rng.uniform(1.5, 3.5), 2) for _ in range(2)] + [0.0],
            "max": [round(rng.uniform(1.5, 3.5), 2) for _ in range(2)]
            + [round(rng.uniform(0.8, 2.2), 2)],
        }
        step = folder / f"{name}-{counts['accepted'] + 1:03}.step"
        export_step(part, step, timestamp="2000-01-01T00:00:00")
        status, job = qualify(args.cam, step, stock, settings, work)
        counts[status] += 1
        if status != "accepted":
            step.unlink()
            continue
        write_json(step.with_suffix(".job.json"), job)
        write_json(step.with_suffix(".params.json"), {
            "part": name, "round": args.round, "commit": args.commit,
            "rotation_deg": angle, "geometry": parameters, "stock": stock,
            "tool_diameter_mm": diameter, "engagement_deg": engagement,
            "stepover_mm": settings["stepover_mm"], "stepdown_mm": settings["stepdown_mm"],
        })
        if counts["accepted"] == args.count:
            break
    return counts


def generate(args, staging, counts):
    rng = random.Random(seed(args.round, args.commit))
    with ProcessPoolExecutor(max_workers=len(PARTS)) as executor:
        parts = {
            name: executor.submit(generate_part, args, staging, name, rng.getrandbits(256))
            for name in PARTS
        }
        incomplete = []
        for name, result in parts.items():
            part_counts = result.result()
            counts.update(part_counts)
            if part_counts["accepted"] < args.count:
                incomplete.append(name)
    if incomplete:
        raise RuntimeError(f"Candidate limit reached for {', '.join(incomplete)}")
    (staging / POOL_DIR).rename(args.out / POOL_DIR)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    add_seed_arguments(parser)
    parser.add_argument("--count", type=int, required=True, help="qualified variants per part")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cam", default="chipwise-cam", help="path to the baseline CAM CLI")
    args = parser.parse_args()
    if args.count < 1:
        parser.error("--count must be positive")
    args.cam = shutil.which(args.cam)
    if args.cam is None:
        parser.error("baseline chipwise-cam is required; set --cam or put it on PATH")
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    if (args.out / POOL_DIR).exists():
        parser.error("output already contains a pool")
    counts = Counter()
    with tempfile.TemporaryDirectory(prefix=".pool-", dir=args.out) as temp:
        try:
            generate(args, Path(temp), counts)
        finally:
            for status, label in COUNT_LABELS.items():
                print(f"{label}: {counts[status]}")


if __name__ == "__main__":
    main()
