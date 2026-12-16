"""Run the development set against the same settings as roughing-comparison/score.py."""

import argparse
import csv
import json
import os
import subprocess
import sys
from pathlib import Path
from time import perf_counter
from types import SimpleNamespace

import field
import variants

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "continuous-eval"))
from evaluate import replay


def run(level, args):
    r, w, domain = field.ring(level)
    poly = field.normalize(domain)
    env = dict(
        os.environ,
        ADAPTIVE_TROCHOID_WIDTH=str(1.25 * r),
        ADAPTIVE_MIN_WIDTH=str(max(0.5 * r, min(0.75 * r, 3.0))),
        ADAPTIVE_LINK_CLEARANCE=str(0.05 + 2.5 * r / 24),
    )
    cfg = SimpleNamespace(
        replay=args.tools / "replay",
        sample_step=0.045,
        coverage_step=0.04,
        angles=288,
        feed=600,
        link_feed=1200,
        lift_feed=18000,
        lift_seconds=0,
    )
    reference = None

    def control(*opts):
        return json.loads(
            subprocess.check_output([args.tools / "driver", level, *opts], env=env)
        )

    for label, make in [
        ("continuous", lambda: control("--continuous")),
        ("wave", control),
        ("field", lambda: variants.rounded(field.solve(r, w, poly))),
        (
            "margin",
            lambda: variants.rounded(variants.margin(poly, field.solve(r, w, poly))),
        ),
    ]:
        start = perf_counter()
        output = make()
        ms = (perf_counter() - start) * 1000
        path = args.archive / f"{level.stem}.{label}.json"
        path.write_text(json.dumps(output))
        xyz = json.loads(subprocess.check_output([args.tools / "timing", path]))[
            "xyz_s"
        ]
        data, bits = replay(level, output, cfg)
        if reference is None:
            reference = bits
        detail = {
            k: data[k]
            for k in (
                "initial_mm2",
                "remaining_mm2",
                "xy_seconds",
                "cut_mm",
                "cut_air_mm",
                "link_mm",
                "lift_motions",
                "helix_mm",
                "gaps",
                "cut_p99_deg",
                "cut_peak_deg",
                "cut_peak_width_mm",
                "cut_wrong_mm",
                "link_engaged_mm",
                "link_stock_touched_mm2",
                "cut_outside_mm",
                "link_outside_mm",
                "loaded_loaded_turns_gt90",
            )
        }
        turns = sum(
            int(data[f"{a}_{b}_turns_gt90"])
            for a in ("cut", "link")
            for b in ("cut", "link")
        )
        yield dict(
            level=level.stem,
            method=label,
            r=r,
            w=round(w, 6),
            xyz_s=round(xyz, 4),
            newly_left_mm2=round((bits & ~reference).bit_count() * 0.04**2, 6),
            newly_removed_mm2=round((reference & ~bits).bit_count() * 0.04**2, 6),
            chords=sum(len(m["p"]) - 1 for m in output["paths"]),
            turns_gt90=turns,
            driver_wall_ms=round(ms, 2),
            **detail,
        )


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--tools", type=Path, required=True)
    p.add_argument("--archive", type=Path, required=True)
    p.add_argument("levels", nargs="+", type=Path)
    args = p.parse_args()
    args.archive.mkdir(parents=True, exist_ok=True)
    writer = None
    for level in args.levels:
        for row in run(level, args):
            if writer is None:
                writer = csv.DictWriter(
                    sys.stdout, fieldnames=list(row), lineterminator="\n"
                )
                writer.writeheader()
            writer.writerow(row)
            sys.stdout.flush()
        print(level.stem, file=sys.stderr, flush=True)


if __name__ == "__main__":
    main()
