"""Replay development coupons. Prints CSV. Uses tools built by roughing-comparison/build.py."""

import argparse
import csv
import itertools
import json
import math
import os
import subprocess
import sys
from pathlib import Path

import coupons
from coupons import evaluate


def acceleration_time(paths, accel=200):
    # Circular curvature speed cap with acceleration/braking in both directions.
    # Each lift splits the in-plane motion and pays rest-to-rest for XY only.
    def duration(run):
        if not run:
            return 0
        speed = [0.0]
        for (_, u, b), (_, v, c) in itertools.pairwise(run):
            z = u.conjugate() * v
            diameter = abs(u + v) / abs(z.imag) if z.imag else math.inf
            limit = math.sqrt(accel * diameter / 2) if z.real > 0 else 0
            speed.append(min(limit, b, c))
        speed.append(0.0)
        for n in (1, -1):
            for i in range(len(run)) if n == 1 else range(len(run), 0, -1):
                j = i + n
                speed[j] = min(
                    speed[j], math.sqrt(speed[i] ** 2 + 2 * accel * run[min(i, j)][0])
                )
        total = 0
        for u, v, (d, _, cap) in zip(speed, speed[1:], run):
            peak = min(cap, math.sqrt(accel * d + (u * u + v * v) / 2))
            plateau = max(0, d - (2 * peak * peak - u * u - v * v) / (2 * accel))
            total += (2 * peak - u - v) / accel + plateau / peak
        return total

    total, run = 0.0, []
    last = None
    for m in paths:
        k = m["t"]
        pts = [complex(*xy) for xy in m["p"]]
        if k == 2 or (last is not None and abs(pts[0] - last) > 1e-6):
            total += duration(run)
            run = []
        for a, b in itertools.pairwise(pts):
            d = abs(b - a)
            if d > 1e-6:
                run.append((d, b - a, [10, 20, 300, 10][k]))
        if k == 2:
            total += duration(run)
            run = []
        last = pts[-1]
    return round(total + duration(run), 4)


def middle(paths, length):
    # Continuous subrun from first +X crossing of L/4 through first +X
    # crossing of 3L/4, clipped to the two stations and timed from rest.
    sub = []
    started = False
    for m in paths:
        for p, q in zip(m["p"], m["p"][1:]):
            a, b = complex(*p), complex(*q)
            if not started and a.real < length / 4 <= b.real:
                started = True
                a += (b - a) * ((length / 4 - a.real) / (b.real - a.real))
            if not started:
                continue
            done = a.real < length * 0.75 <= b.real
            if done:
                b = a + (b - a) * ((length * 0.75 - a.real) / (b.real - a.real))
            sub.append({"t": m["t"], "p": [[a.real, a.imag], [b.real, b.imag]]})
            if done:
                return sub
    raise ValueError("no central run")


def run(args):
    root = args.out
    coupons.main(root)
    tool = args.tools
    args.replay = tool / "replay"
    args.feed, args.link_feed, args.lift_feed, args.lift_seconds = 600, 1200, 18000, 0
    args.sample_step, args.coverage_step, args.angles = (
        (0.0225, 0.02, 576) if args.fine else (0.045, 0.04, 288)
    )
    for level in sorted(root.glob("*.txt")):
        if args.only and level.stem not in args.only:
            continue
        r = float(level.read_text().split()[0])
        env = dict(
            os.environ,
            ADAPTIVE_LINK_CLEARANCE=str(0.05 + 2.5 * r / 24),
            ADAPTIVE_MIN_WIDTH=str(0.75 * r),
            ADAPTIVE_TROCHOID_WIDTH="0",
        )
        native = [tool / "driver", level]
        proto = [sys.executable, Path(__file__).with_name("plan.py"), level]
        if level.stem == "rounded":
            proto += ["--round"]
        masks = {}
        for label, cmd in [
            ("guided", native),
            ("continuous", native + ["--continuous"]),
            ("width", proto),
            ("angle", proto + ["--angle", "55"]),
        ]:
            print(level.stem, label, file=sys.stderr)
            data = json.loads(subprocess.check_output(cmd, env=env))
            paths = data["paths"]
            if not paths:
                raise ValueError(f"empty control: {level}, {label}")
            record, residual = evaluate.replay(level, data, args)
            masks[label] = residual

            def timing(path, items):
                path.write_text(json.dumps({"paths": items}))
                return round(
                    json.loads(subprocess.check_output([tool / "timing", path]))[
                        "xyz_s"
                    ],
                    4,
                )

            xyz = timing(root / f"{level.stem}.{label}.json", paths)
            central = ""
            if level.stem in ("straight", "tight", "wide", "scale"):
                length = float(level.read_text().splitlines()[1].split()[4])
                central = timing(
                    root / f"{level.stem}.{label}.middle.json", middle(paths, length)
                )

            def turns(angle, record=record):
                return sum(
                    int(v)
                    for k, v in record.items()
                    if k.endswith(f"_turns_gt{angle}") and k.startswith(("cut", "link"))
                )

            rows = {
                "case": level.stem,
                "mode": label,
                "xyz_s": xyz,
                "central_s": central,
                "a200_s": acceleration_time(paths),
                "feed_s": record["xy_seconds"],
                "plan_ms": data["ms"],
                "chords": sum(len(p["p"]) - 1 for p in paths),
                "gt60": turns(60),
                "gt90": turns(90),
            }
            for k in (
                "cut_mm",
                "cut_air_mm",
                "link_mm",
                "helix_mm",
                "lift_mm",
                "lift_motions",
                "gaps",
                "cut_p99_deg",
                "cut_peak_deg",
                "cut_peak_width_mm",
                "cut_wrong_mm",
                "cut_wrong_peak_deg",
                "link_peak_deg",
                "link_stock_touched_mm2",
                "initial_mm2",
                "remaining_mm2",
            ):
                rows[k] = record[k]
            rows["outside_mm"] = round(
                sum(float(record[k + "_outside_mm"]) for k in ("helix", "cut", "link")),
                6,
            )
            for ref in ("guided", "continuous"):
                rows["new_vs_" + ref] = (
                    round(
                        (residual & ~masks[ref]).bit_count() * args.coverage_step**2, 6
                    )
                    if ref in masks
                    else ""
                )
            yield rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("tools", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--only", nargs="+")
    parser.add_argument("--fine", action="store_true")
    writer = None
    for row in run(parser.parse_args()):
        if not writer:
            writer = csv.DictWriter(sys.stdout, list(row), lineterminator="\n")
            writer.writeheader()
        writer.writerow(row)
        sys.stdout.flush()
