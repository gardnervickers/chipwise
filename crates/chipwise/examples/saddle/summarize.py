"""Summarize the saddle example's --compare JSON lines for a spreadsheet."""

import csv
import json
import sys


def summarize(case):
    label = dict(
        coupon=case["coupon"],
        ball=case["tool"],
        target_um=1000 * case["target_mm"],
        pattern=case["raster"],
        error=case.get("error", ""),
    )
    if label["error"]:
        return label
    surfaces = case["surface"]
    relief = surfaces[-1]["relief"]
    grids = [g for s in surfaces for g in s["grids"]]
    low = max(grids, key=lambda g: g["max_gouge_mm"])
    high = max(grids, key=lambda g: g["max_excess_mm"])
    rows = case["rows_y_mm"]
    pitches = [b - a for a, b in zip(rows, rows[1:])]

    def um(value):
        return None if value is None else 1000 * value

    return dict(
        **label,
        rows=len(rows) or None,
        min_pitch_mm=min(pitches, default=None),
        max_pitch_mm=max(pitches, default=None),
        peak_feed_mm_min=case["peak_feed_mm_min"],
        cutting_mm=case["cutting_mm"],
        machine_s=case["machine_s"],
        replay_s=case["replay_s"],
        spacing_ms=case["spacing_ms"],
        cold_ms=case["cold_ms"],
        edit_ms=case["edit_ms"],
        p95_um=um(relief["p95_mm"]),
        max_um=um(relief["max_mm"]),
        max_all_steps_um=um(max((s["relief"]["max_mm"] for s in surfaces
                                 if s["relief"]["max_mm"] is not None), default=None)),
        crests=relief["count"],
        bracket_fraction=relief["coverage"],
        sweep_fraction=relief["sweep_coverage"],
        wide_count=relief["gap_count"],
        wide_max_um=um(relief["max_gap_relief_mm"]),
        excess_um=um(high["max_excess_mm"]),
        high_x_mm=high["high_xy"][0],
        high_y_mm=high["high_xy"][1],
        gouge_um=um(low["max_gouge_mm"]),
        low_x_mm=low["low_xy"][0],
        low_y_mm=low["low_xy"][1],
        area_over_50um_mm2=max(g["area_over_50um_mm2"] for g in grids),
    )


if __name__ == "__main__":
    records = [summarize(json.loads(line)) for line in sys.stdin]
    columns = dict.fromkeys(key for row in records for key in row)
    writer = csv.DictWriter(sys.stdout, columns, lineterminator="\n")
    writer.writeheader()
    for row in records:
        writer.writerow({k: round(v, 6) if isinstance(v, float) else v for k, v in row.items()})
