"""Score schedules against the same unmodified stock and center region."""

import csv
import json
import subprocess
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "roughing-comparison"))
from score import replay, rings, validate


def run(job):
    t, k, n, modes = job
    args = SimpleNamespace(
        replay=t / "runs",
        sample_step=0.045 / n,
        coverage_step=0.04 / n,
        angles=288 * n,
        feed=600,
        link_feed=1200,
        lift_feed=18000,
        lift_seconds=0,
    )
    level = t / "levels" / f"{k}.txt"
    region = rings(level, "D")
    rows = []
    seen = {}
    for m in modes:
        path = t / "branches" / f"{k}.{m}.json"
        raw = json.loads(path.read_text())
        key = json.dumps(raw["paths"])
        if key in seen:
            rows.append(dict(seen[key], method=m))
            continue
        r, mask = replay(level, raw, args)
        if m == "margin":
            base = mask
        s = validate(raw, region)
        time = json.loads(subprocess.check_output([t / "timing", path]))["xyz_s"]
        row = {
            "case": k,
            "method": m,
            "refine": n,
            "seconds": round(time, 3),
            "turns": sum(
                int(r[a + "_" + b + "_turns_gt90"])
                for a in ("cut", "link")
                for b in ("cut", "link")
            ),
            "new_mm2": round((mask & ~base).bit_count() * args.coverage_step**2, 6),
            "overrun": s["overrun_mm"],
            "breaks": s["breaks"],
        }
        for name in [
            "reversals",
            "loaded_loaded_turns_gt90",
            "long_fraction",
            "runs",
            "cut_motions",
            "lift_motions",
            "link_mm",
            "cut_air_mm",
            "remaining_mm2",
            "cut_peak_deg",
            "cut_peak_width_mm",
            "cut_wrong_mm",
            "link_engaged_mm",
            "link_stock_touched_mm2",
        ]:
            row[name] = r[name]
        rows.append(row)
        seen[key] = row
        print(
            k,
            m,
            row["seconds"],
            row["turns"],
            row["link_engaged_mm"],
            file=sys.stderr,
            flush=True,
        )
    return rows


if __name__ == "__main__":
    t = Path(sys.argv[1])
    jobs = [(t, k, int(sys.argv[2]), sys.argv[3].split(",")) for k in sys.argv[4:]]
    assert jobs[0][-1][0] == "margin"
    out = None
    with ProcessPoolExecutor(max_workers=3) as pool:
        for rows in pool.map(run, jobs):
            if out is None:
                out = csv.DictWriter(sys.stdout, rows[0], lineterminator="\n")
                out.writeheader()
            out.writerows(rows)
            sys.stdout.flush()
