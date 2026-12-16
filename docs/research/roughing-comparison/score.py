"""Run or rescore a collection of levels with paired controls. No machine output."""

import argparse
import csv
import json
import math
import os
import shlex
import subprocess
import sys
from pathlib import Path
from time import perf_counter
from types import SimpleNamespace

from shapely import LineString, Polygon, difference, union_all

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "continuous-eval"))
from evaluate import replay


def rings(level, tag):
    rings = []
    for line in level.read_text().splitlines()[1:]:
        if not line.startswith(tag + " "):
            continue
        coords = iter(map(float, line.split()[2:]))
        rings.append(Polygon(zip(coords, coords)))
    # Even-odd fill for islands and holes.
    result = Polygon()
    for ring in rings:
        result = result.symmetric_difference(ring)
    return result


def material_left(data, material, radius, segments):
    # Cross-check the sampled residual independently in vector geometry.
    # Break long coiled sweeps into pieces before offsetting. Arc joins
    # remain approximations, so compare again with twice the resolution.
    pieces = []
    for motion in data["paths"]:
        if motion["t"] in (0, 3):
            pts = motion["p"]
            for i in range(0, len(pts) - 1, 50):
                pieces.append(
                    LineString(pts[i : i + 51]).buffer(radius, quad_segs=segments)
                )
    return material.difference(union_all(pieces))


def validate(data, region):
    # adaptive-drv rounds XY to four places. Allow the half diagonal of
    # the rounding box on either endpoint, including at motion seams.
    guard = region.buffer(0.000072)
    prev = None
    gaps = 0
    outside = 0.0
    max_offset = 0.0
    chords = 0
    for motion in data["paths"]:
        k, pts = motion["t"], motion["p"]
        if type(k) is not int or k not in range(4) or len(pts) < 2:
            raise ValueError("malformed motion")
        if not all(len(p) == 2 and all(math.isfinite(v) for v in p) for p in pts):
            raise ValueError("invalid coordinates")
        gaps += int(prev is not None and math.dist(pts[0], prev) > 0.000145)
        prev = pts[-1]
        chords += len(pts) - 1
        if k != 2:
            line = LineString(pts)
            if not guard.covers(line):
                outside += difference(line, guard).length
                # Estimate the furthest departure, as distinct from path
                # length spent out of bounds. Includes chord interiors.
                lo, hi = 0.0, max(1.0, max_offset)
                while not region.buffer(hi, quad_segs=64).covers(line):
                    hi *= 2
                for _ in range(16):
                    mid = (lo + hi) / 2
                    if region.buffer(mid, quad_segs=64).covers(line):
                        hi = mid
                    else:
                        lo = mid
                max_offset = max(max_offset, hi)
    if not chords:
        raise ValueError("empty path")
    return {
        "chords": chords,
        "breaks": gaps,
        "outside_mm": round(outside, 5),
        "overrun_mm": round(max_offset, 5),
    }


def run(level, path, command, timeout):
    r = float(level.read_text().split()[0])
    env = dict(
        os.environ,
        ADAPTIVE_TROCHOID_WIDTH=str(1.25 * r),
        ADAPTIVE_MIN_WIDTH=str(max(0.5 * r, min(0.75 * r, 3.0))),
        ADAPTIVE_LINK_CLEARANCE=str(0.05 + 2.5 * r / 24),
    )
    parts = [s.replace("{level}", str(level)) for s in shlex.split(command)]
    # Only Wavefront uses the short-pass cutoff. Leave the continuous
    # kernel's separate entry and guide policy intact.
    if "--continuous" in parts:
        env.pop("ADAPTIVE_MIN_WIDTH", None)
    start = perf_counter()
    proc = subprocess.run(
        parts, capture_output=True, timeout=timeout, env=env, check=False
    )
    elapsed = perf_counter() - start
    if proc.returncode:
        raise ValueError(proc.stderr.decode(errors="replace")[-300:])
    data = json.loads(proc.stdout)
    path.write_bytes(proc.stdout)
    return data, round(elapsed * 1000, 2)


def score(args, level):
    region = rings(level, "D")
    material = rings(level, "M")
    controls = {}
    for name, cmd in args.methods:
        path = args.out / f"{level.stem}.{name}.json"
        row = {"case": level.stem, "method": name}
        try:
            if cmd is None:
                data, ms = json.loads(path.read_text()), ""
            else:
                data, ms = run(level, path, cmd, args.timeout)
            row.update(wall_ms=ms, **validate(data, region))
            model = json.loads(subprocess.check_output([args.tools / "timing", path]))
            row.update(model)
            opts = SimpleNamespace(
                replay=args.tools / "replay",
                sample_step=0.045 / args.refine,
                coverage_step=0.04 / args.refine,
                angles=288 * args.refine,
                feed=600,
                link_feed=1200,
                lift_feed=18000,
                lift_seconds=0,
            )
            metrics, mask = replay(level, {"paths": data["paths"]}, opts)
            for key in [
                "xy_seconds",
                "initial_mm2",
                "remaining_mm2",
                "cut_mm",
                "cut_air_mm",
                "link_mm",
                "lift_motions",
                "helix_motions",
                "helix_mm",
                "cut_peak_deg",
                "cut_p99_deg",
                "cut_peak_width_mm",
                "cut_wrong_mm",
                "cut_wrong_peak_deg",
                "link_engaged_mm",
                "link_stock_touched_mm2",
                "loaded_loaded_turns_gt90",
            ]:
                row[key] = metrics[key]
            left = material_left(data, material, metrics["radius_mm"], 64 * args.refine)
            row["vector_left_mm2"] = round(left.area, 5)
            if name in ("wavefront", "continuous"):
                controls[name] = mask, left
            for base, (other, shape) in controls.items():
                row[f"vector_new_vs_{base}"] = round(left.difference(shape).area, 5)
                area = opts.coverage_step**2
                row[f"new_vs_{base}"] = round((mask & ~other).bit_count() * area, 5)
                row[f"extra_vs_{base}"] = round((other & ~mask).bit_count() * area, 5)
            row["status"] = "measured"
        except (
            ValueError,
            subprocess.SubprocessError,
            KeyError,
            TypeError,
            OSError,
        ) as err:
            row.update(status="unmeasured", reason=" ".join(str(err).split())[:300])
        print(
            level.stem,
            name,
            row.get("xyz_s", row.get("reason")),
            file=sys.stderr,
            flush=True,
        )
        yield row


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tools", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("levels", type=Path, nargs="+")
    parser.add_argument(
        "--method", action="append", default=[], help="label=command {level}"
    )
    parser.add_argument("--saved", action="store_true")
    parser.add_argument("--refine", type=int, choices=[1, 2], default=1)
    parser.add_argument("--timeout", type=int, default=120)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    driver = shlex.quote(str(args.tools / "driver")) + " {level}"
    args.methods = [("wavefront", driver), ("continuous", driver + " --continuous")]
    for opt in args.method:
        name, _, command = opt.partition("=")
        if not name.isidentifier() or not command or name in dict(args.methods):
            parser.error("provide a unique method identifier and command")
        args.methods.append((name, command))
    if len({p.stem for p in args.levels}) != len(args.levels):
        parser.error("duplicate case name")
    if args.saved:
        args.methods = [(label, None) for label, _ in args.methods]
    rows = [row for level in args.levels for row in score(args, level)]
    writer = csv.DictWriter(
        sys.stdout, fieldnames=list(dict.fromkeys(k for row in rows for k in row))
    )
    writer.writeheader()
    writer.writerows(rows)
    if not rows or any(r["status"] != "measured" for r in rows):
        sys.exit(1)
