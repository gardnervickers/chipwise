"""Search whole-pocket arrival controls. Use --table for batch evidence."""

import argparse
import csv
import importlib.util
import json
import math
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from time import perf_counter
from types import SimpleNamespace

import field
import variants

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "continuous-eval"))
from evaluate import replay


def solver(tmp):
    # Apply the small variant only to a scratch copy of the archived baseline.
    src = Path(__file__).resolve().parent
    py = Path(tmp) / "speed.py"
    py.write_bytes((src / "field.py").read_bytes())
    subprocess.run(
        ["patch", "-s", str(py)],
        input=(src / "speed.patch").read_bytes(),
        cwd=tmp,
        check=True,
        stdout=subprocess.PIPE,
    )
    spec = importlib.util.spec_from_file_location("speed", py)
    model = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(model)
    return model


def screen(level, args, output, reference, r, w):
    cfg = SimpleNamespace(
        replay=args.replay,
        sample_step=0.045,
        coverage_step=0.04,
        angles=288,
        feed=600,
        link_feed=1200,
        lift_feed=1200,
        lift_seconds=0.0,
    )
    stats, bits = replay(level, output, cfg)
    s = {
        k: float(stats[k])
        for k in (
            "remaining_mm2",
            "cut_peak_deg",
            "cut_p99_deg",
            "cut_wrong_mm",
            "cut_peak_width_mm",
            "link_engaged_mm",
            "link_stock_touched_mm2",
            "cut_outside_mm",
            "link_outside_mm",
            "gaps",
            "cut_air_mm",
            "link_mm",
        )
    }
    if reference is None:
        reference = s["remaining_mm2"], bits
    s["newly_left_mm2"] = (bits & ~reference[1]).bit_count() * 0.04**2
    nominal = math.ceil(math.degrees(math.acos(1 - w / r)) / 0.625) * 0.625
    s["ok"] = (
        s["remaining_mm2"] <= reference[0] + 0.1
        and s["newly_left_mm2"] <= 0.5
        and s["cut_peak_deg"] <= nominal + 1.25
        and s["cut_p99_deg"] <= nominal + 0.625
        and s["cut_peak_width_mm"] <= 1.08 * w
        and all(
            s[k] == 0
            for k in (
                "cut_wrong_mm",
                "link_engaged_mm",
                "link_stock_touched_mm2",
                "cut_outside_mm",
                "link_outside_mm",
                "gaps",
            )
        )
    )
    return s, reference


def search(level, args, speed):
    r, w, domain = field.ring(level)
    poly = field.normalize(domain)
    mid, _ = field.entry(field.inset(poly), r)
    # Principal directions of the polygon vertex cloud, only for choosing controls.
    avg = sum(poly) / len(poly)
    u = field.rect(1, 0.5 * field.phase(sum((x - avg) ** 2 for x in poly)))
    rx = max(abs(field.dot(u, x - mid)) for x in poly)
    ry = max(abs(field.dot(1j * u, x - mid)) for x in poly)
    reference = None
    rows = []

    def best(group, controls):
        nonlocal reference
        records = {}
        start = perf_counter()
        for i, (pos, phase, direction, amp) in enumerate(controls):
            shift = u * pos * max(0, rx - r)
            a = field.rect(1, phase)

            def rate(x, direction=direction, amp=amp):
                # Elliptic, twofold angular delay, vanishing towards the pilot.
                # The signed mode delays one end, quadrupole delays both.
                z = (x - mid) / u
                xi = z.real / rx
                eta = z.imag / ry
                f = (
                    xi * xi,
                    eta * eta,
                    max(0, xi) ** 2,
                    max(0, -xi) ** 2,
                    (xi + eta) ** 2 / 4,
                    (xi - eta) ** 2 / 4,
                )[direction]
                return 1 - amp * f

            row = {
                "level": level.stem,
                "group": group,
                "pos": pos,
                "phase": phase,
                "mode": direction,
                "delay": amp,
            }
            rows.append(row)
            try:
                entry, cuts = speed.generate(r, w, poly, shift, a, rate)
                paths = field.route(poly, [(3, entry)] + field.schedule(cuts, r))
                output = variants.rounded(variants.margin(poly, paths))
            except (ValueError, ArithmeticError) as err:
                row["status"] = str(err)
                continue
            path = args.archive / f"{level.stem}.{group}.{i}.json"
            path.write_text(json.dumps(output))
            row["candidate"] = path.name
            records[path.name] = row
        if not records:
            return
        readings = subprocess.check_output(
            [args.timing, *(args.archive / file for file in records)],
            text=True,
        )
        for row, value in zip(
            records.values(), map(json.loads, readings.splitlines()), strict=True
        ):
            row.update(transfer_s=value["xyz_s"], status="slower")
        planning = perf_counter() - start
        winner = None
        for row in sorted(records.values(), key=lambda x: x["transfer_s"]):
            row["batch_s"] = planning
            if winner:
                continue
            output = json.loads((args.archive / row["candidate"]).read_text())
            stats, reference = screen(level, args, output, reference, r, w)
            row.update(stats)
            row["status"] = "rejected"
            if stats["ok"]:
                row["status"] = "winner"
                winner = row
        print(
            level.stem,
            group,
            winner and round(winner["transfer_s"], 2),
            round(perf_counter() - start, 2),
            file=sys.stderr,
            flush=True,
        )
        return winner

    best("base", [(0.0, 0.0, 0, 0.0)])
    if reference is None:
        raise ValueError("No baseline coverage mask")
    seed = best(
        "seed",
        [
            (v, phase, 0, 0.0)
            for v in (-0.5, 0, 0.5)
            for phase in (0, math.pi / 2, math.pi, 1.5 * math.pi)
            if v or phase
        ],
    )
    seeds = [(0.0, 0.0)]
    if seed:
        seeds.append((seed["pos"], seed["phase"]))
    best(
        "fit",
        [
            (v, phase, m, h)
            for v, phase in seeds
            for m in range(6)
            for h in (0.035, 0.14, 0.35)
        ],
    )
    return rows


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "--tools",
        type=Path,
        required=True,
        help="folder built by ../roughing-comparison/build.py",
    )
    p.add_argument(
        "--table", action="store_true", help="emit CSV instead of the winning paths"
    )
    p.add_argument(
        "--group",
        choices=["fit", "seed", "base", "best"],
        default="fit",
        help="default requires a nonzero field mode",
    )
    p.add_argument("levels", nargs="+", type=Path)
    args = p.parse_args()
    if len(args.levels) != 1 and not args.table:
        p.error("Use --table for multiple levels")
    args.replay = args.tools / "replay"
    args.timing = args.tools / "timing"
    with TemporaryDirectory() as tmp:
        args.archive = Path(tmp)
        speed = solver(tmp)
        rows = []
        for level in args.levels:
            rows.extend(search(level, args, speed))
        if args.table:
            out = csv.DictWriter(
                sys.stdout,
                fieldnames=list(dict.fromkeys(k for row in rows for k in row)),
            )
            out.writeheader()
            out.writerows(rows)
        else:
            ok = [
                r
                for r in rows
                if r["status"] == "winner"
                and (args.group == "best" or r["group"] == args.group)
            ]
            if not ok:
                p.error("No qualifying proposal for requested group")
            winner = min(ok, key=lambda r: r["transfer_s"])
            output = json.loads((args.archive / winner["candidate"]).read_text())
            output["group"] = winner["group"]
            output["controls"] = [winner[k] for k in ("pos", "phase", "mode", "delay")]
            print(json.dumps(output))


if __name__ == "__main__":
    main()
