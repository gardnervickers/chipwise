"""Compare adaptive-drv paths using a shared, independent planar stock replay."""

import argparse
import csv
import json
import math
from pathlib import Path
import shlex
import subprocess
import sys


def rectangle(left, bottom, right, top):
    return [(left, bottom), (right, bottom), (right, top), (left, top)]


def arc(x, y, radius, a, b):
    angles = [a + (b - a) * i / 64 for i in range(65)]
    return [(x + radius * math.cos(q), y + radius * math.sin(q)) for q in angles]


def bend(clearance, theta):
    pi = math.pi
    points = (
        arc(0, 0, clearance, pi / 2, 3 * pi / 2)
        + arc(48, 10, 10 + clearance, -pi / 2, pi / 2)
        + arc(0, 20, clearance, pi / 2, 3 * pi / 2)
        + arc(48, 10, 10 - clearance, pi / 2, -pi / 2)
    )
    c, s = math.cos(theta), math.sin(theta)
    return [(c * x - s * y, s * x + c * y) for x, y in points]


def write_level(path, radius, width, domain, material):
    with path.open("w") as out:
        print(radius, width, file=out)
        for tag, rings in [("D", domain), ("M", material)]:
            for ring in rings:
                print(tag, len(ring), *(v for p in ring for v in p), file=out)


def coupons(out):
    out.mkdir(parents=True, exist_ok=True)
    for i, (r, w, k, theta) in enumerate(
        [(3, 0.9, 1.66, 0), (4, 1.2, 2.24, 0.43), (2, 0.6, 1.68, -0.3)]
    ):
        write_level(out / f"u{i}.txt", r, w, [bend(k, theta)], [bend(k + r, theta)])
    write_level(
        out / "open-shoulder.txt", 3, 0.9,
        [rectangle(-7, -10, 77, 10)], [rectangle(0, -4, 70, 8)],
    )
    write_level(
        out / "island.txt", 3, 0.9,
        [rectangle(0, 0, 60, 24), rectangle(14, 7, 46, 17)],
        [rectangle(-2, -2, 62, 26), rectangle(17, 10, 43, 14)],
    )
    write_level(
        out / "partial.txt", 3, 0.9,
        [rectangle(0, -1.7, 75, 1.7)],
        [rectangle(8, -4.7, 17, 4.7), rectangle(28, -4.7, 37, 4.7),
         rectangle(51, -4.7, 72, 4.7)],
    )


def level_protocol(path):
    lines = [line.split() for line in path.read_text().splitlines() if line.strip()]
    radius, width = map(float, lines[0])
    if not all(math.isfinite(x) and x > 0 for x in (radius, width)):
        raise ValueError(f"{path}: expected finite positive radius and width")
    rings = {"D": [], "M": []}
    for tag, size, *coords in lines[1:]:
        if int(size) < 3 or len(coords) != 2 * int(size):
            raise ValueError(f"{path}: invalid {tag} ring")
        if not all(math.isfinite(float(v)) for v in coords):
            raise ValueError(f"{path}: non-finite coordinate")
        rings[tag].append(" ".join([size, *coords]))
    tokens = []
    for tag in ("D", "M"):
        tokens.extend([str(len(rings[tag])), *rings[tag]])
    return radius, width, tokens


def replay(level, output, args):
    radius, width, tokens = level_protocol(level)
    paths = output["paths"]
    command_input = [
        str(radius), str(args.sample_step or radius / 32),
        str(args.coverage_step or radius / 40), str(args.angles), *tokens, str(len(paths)),
    ]
    for path in paths:
        kind, points = path["t"], path["p"]
        if type(kind) is not int or kind not in range(4):
            raise ValueError(f"{level}: invalid motion type {kind}")
        if not all(len(p) == 2 and all(math.isfinite(v) for v in p) for p in points):
            raise ValueError(f"{level}: invalid motion points")
        command_input.extend([str(kind), str(len(points))])
        command_input.extend(str(v) for p in points for v in p)
    result = subprocess.run(
        [args.replay], input=" ".join(command_input), capture_output=True, text=True
    )
    if result.returncode:
        raise RuntimeError(f"{level}: replay failed\n{result.stderr}")
    measurements = dict(line.split(" ", 1) for line in result.stdout.splitlines())
    residual = int(measurements.pop("remaining_cells"), 16)
    seconds = 60 * (
        (float(measurements["cut_mm"]) + float(measurements["helix_mm"])) / args.feed
        + float(measurements["link_mm"]) / args.link_feed
        + float(measurements["lift_mm"]) / args.lift_feed
    ) + int(measurements["lift_motions"]) * args.lift_seconds
    return {
        "radius_mm": radius,
        "width_mm": width,
        "sample_step_mm": args.sample_step or radius / 32,
        "coverage_step_mm": args.coverage_step or radius / 40,
        "angle_bins": args.angles,
        "xy_seconds": round(seconds, 4),
        **{f"driver_{k}": v for k, v in output.items() if k != "paths"},
        **measurements,
    }, residual


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--make-coupons", type=Path, metavar="DIR")
    parser.add_argument("--replay", type=Path, metavar="BINARY")
    parser.add_argument(
        "--driver", action="append", default=[], metavar="LABEL=COMMAND",
        help="shell-split without executing a shell. Include {level} at the desired input position.",
    )
    parser.add_argument(
        "--saved", nargs=3, action="append", default=[], metavar=("LABEL", "LEVEL", "JSON"),
    )
    parser.add_argument("--archive", type=Path, help="write each driver JSON here")
    parser.add_argument("--sample-step", type=float, help="maximum distance between samples, default R/32")
    parser.add_argument("--coverage-step", type=float, help="coverage lattice pitch, default R/40")
    parser.add_argument("--angles", default=144, type=int, help="angular bins spanning the leading 180 degrees")
    parser.add_argument("--feed", default=600, type=float, help="cut and helix XY mm/min")
    parser.add_argument("--link-feed", default=1200, type=float, help="stay-down link XY mm/min")
    parser.add_argument("--lift-feed", default=1200, type=float, help="lift XY mm/min")
    parser.add_argument("--lift-seconds", default=0.0, type=float, help="fixed addition per lift")
    parser.add_argument("levels", nargs="*", type=Path)
    args = parser.parse_args()
    if args.make_coupons:
        coupons(args.make_coupons)
        if not (args.levels or args.saved):
            return
    if not (args.saved or args.levels and args.driver):
        parser.error("provide --saved or levels and at least one --driver")
    if args.replay is None:
        parser.error("provide --replay")
    args.replay = args.replay.resolve()
    positive = (args.feed, args.link_feed, args.lift_feed, args.sample_step, args.coverage_step)
    if (args.angles < 2 or args.angles % 2
        or any(value is not None and (not math.isfinite(value) or value <= 0) for value in positive)
        or not math.isfinite(args.lift_seconds) or args.lift_seconds < 0):
        parser.error("use a positive even bin count, positive spacings and feeds, and finite lift seconds")
    if args.archive:
        args.archive.mkdir(parents=True, exist_ok=True)
    rows = []
    reference = {}
    failed = False

    def record(label, level, output):
        metrics, residual = replay(level, output, args)
        reference_label, reference_residual = reference.setdefault(
            level.resolve(), (label, residual)
        )
        cell_area = metrics["coverage_step_mm"] ** 2
        rows.append(
            {
                "label": label,
                "level": level.name,
                "status": "ok",
                "detail": "",
                "coverage_reference_label": reference_label,
                "newly_left_mm2": round((residual & ~reference_residual).bit_count() * cell_area, 6),
                "newly_removed_mm2": round((reference_residual & ~residual).bit_count() * cell_area, 6),
                **metrics,
            }
        )
        print(f"{label} {level.name}", file=sys.stderr, flush=True)

    for label, level, saved in args.saved:
        record(label, Path(level), json.loads(Path(saved).read_text()))
    commands = [value.split("=", 1) for value in args.driver]
    for level in args.levels:
        for label, command in commands:
            parts = shlex.split(command)
            if any("{level}" in part for part in parts):
                parts = [part.replace("{level}", str(level)) for part in parts]
            else:
                parts.append(str(level))
            result = subprocess.run(parts, capture_output=True, text=True)
            if result.returncode:
                detail = " ".join(result.stderr.split()) or f"driver exit {result.returncode}"
                rows.append({"label": label, "level": level.name, "status": "driver_error",
                             "detail": detail})
                print(f"{label} {level.name} {detail}", file=sys.stderr, flush=True)
                failed = True
                continue
            raw = result.stdout
            output = json.loads(raw)
            if args.archive:
                (args.archive / f"{level.name}.{label}.json").write_text(raw)
            record(label, level, output)
    columns = list(dict.fromkeys(key for row in rows for key in row))
    writer = csv.DictWriter(sys.stdout, fieldnames=columns)
    writer.writeheader()
    writer.writerows(rows)
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
