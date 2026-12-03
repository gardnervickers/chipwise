#!/usr/bin/env python3
"""Run the run-16 twins serially and localize the first S5 planning difference."""

import argparse
from collections import Counter
from itertools import zip_longest
import json
import math
from pathlib import Path

import run16


def transform(point, variant, inverse=False):
    x, y = point
    if variant == "rotate":
        angle = math.radians(-37 if inverse else 37)
        return [math.cos(angle) * x - math.sin(angle) * y,
                math.sin(angle) * x + math.cos(angle) * y]
    if variant == "shift":
        sign = -1 if inverse else 1
        return [x + sign * 0.37, y - sign * 1.13]
    if variant == "mirror":
        return [-x, y]
    if variant == "double":
        scale = 0.5 if inverse else 2.0
        return [x * scale, y * scale]
    return [x, y]


def probe_points(level):
    points = level["section"]["removable_polylines"]
    if not points:
        points = level["section"]["centre_domain_polylines"]
    if not points:
        return []
    flat = [p for loop in points for p in loop]
    centre = [sum(p[axis] for p in flat) / len(flat) for axis in range(2)]
    return [[centre[axis] + fraction * (p[axis] - centre[axis]) for axis in range(2)]
            for loop in points for p in loop[::max(1, len(loop) // 16)]
            for fraction in (0.25, 0.5, 0.75)]


def largest_delta(a, b):
    return max((abs(x - y) for x, y in zip(a, b)), default=0.0)


def first_trace_delta(base, twin, variant, radius):
    # A raster seed, sampled distance, or contour length alone need not change
    # a choice. Keep the first measurable discrepancy and the first count
    # discrepancy separately.
    numeric = discrete = None
    scale = 2 if variant == "double" else 1
    for index, (a, b) in enumerate(zip_longest(base, twin)):
        stage = (a or b)["stage"]
        if a is None or b is None or (a["stage"], a["kind"], a["count"]) != (
                b["stage"], b["kind"], b["count"]):
            discrete = [stage, index, a and [a["kind"], a["count"]], b and [b["kind"], b["count"]]]
            break
        if stage == "field":
            units = scale if a["kind"] == "initial stock distance" else 1
            delta = largest_delta(a["values"], [v / units for v in b["values"]])
            tolerance = radius / 64 if a["kind"].startswith("initial") else 0.02
        elif stage == "regions":
            mapped = [transform(p, variant, True) for p in b["points"]]
            delta = max((min(math.dist(p, q) for q in mapped) for p in a["points"]),
                        default=0.0)
            tolerance = radius / 8
        else:
            av = a["values"]
            bv = b["values"]
            if stage == "fronts":
                if abs(av[0] - bv[0]) > 1 / 4096 and numeric is None:
                    numeric = [stage, index, "isovalue", round(abs(av[0] - bv[0]), 6)]
                av = sorted(av[1::2])
                bv = sorted(v / scale for v in bv[1::2])
            else:
                av = [av[0], *sorted(av[1::2])]
                bv = [bv[0] / scale, *sorted(v / scale for v in bv[1::2])]
            delta = largest_delta(av, bv)
            tolerance = radius / 4
        if delta > tolerance and numeric is None:
            numeric = [stage, index, a["kind"], round(delta, 6)]
    return {"numeric": numeric, "discrete": discrete}


def point(path_point):
    return [path_point["x"], path_point["y"]]


def summarize(out, level, variant, trace_enabled=True):
    path = out / f"level-{level}-after.json"
    state = run16.read(out / "state.json")
    if state["plan"] != "pass" or not path.exists():
        return {"error": state}
    plan = run16.read(path)
    path = plan["after_path"]
    trace = out / f"level-{level}-orientation.json"
    reach = run16.read(out / f"reach-{level}.json")
    mapped_reach = out / "mapped" / f"reach-{level}.json"

    def verification(directory):
        metrics = directory / "metrics.json"
        if metrics.exists():
            after = run16.read(metrics)["levels"][0]["after"]
            return {key: after[key] for key in ("verification", "rapid_certificate_replay")}
        return None

    scale = 2 if variant == "double" else 1
    directions = [p["kind"] in ("Cut", "WallContour") for p in path]
    tags = plan["pass_tags"]
    passes = [
        {"family": tag["family"], "start": transform(point(path[tag["first_chord"] - 1]), variant, True),
         "end": transform(point(path[tag["last_chord"]]), variant, True)}
        for tag in tags
    ]
    records = run16.read(trace) if trace.exists() and trace_enabled else []
    stock = next((r["count"] for r in records if r["stage"] == "regions"), None)
    native_verification = verification(out)
    mapped_verification = native_verification if variant == "base" else None
    if variant in ("rotate", "shift", "double"):
        mapped_verification = verification(out / "mapped")
    return {
        "regions": len(plan["region_methods"]),
        "pockets": [
            {"region": a["region"], "recovery": a["pocket_recovery"], "complete": a["complete"]}
            for a in plan["solved_attempts"] if "pocket_recovery" in a
        ],
        "stock_components": stock,
        "passes": passes,
        "families": dict(Counter(p["family"] for p in passes)),
        "cut_mm": sum(math.dist(point(a), point(b)) for a, b, cut
                      in zip(path, path[1:], directions[1:]) if cut) / scale,
        "reach": reach,
        "mapped_reach": run16.read(mapped_reach) if mapped_reach.exists() else reach,
        "native_verification": native_verification,
        "mapped_verification": mapped_verification,
        "links": plan["link_tags"],
        "link_lengths": [
            [b["kind"], math.dist(point(a), point(b)) / scale] for a, b in zip(path, path[1:])
            if b["kind"] in ("Rapid", "Link", "Lead")
        ],
        "trace": records,
    }


def compare(base, twin, variant, radius):
    if "error" in base or "error" in twin:
        return {"first": "plan failed"}
    result = first_trace_delta(base["trace"], twin["trace"], variant, radius)
    base_passes, twin_passes = base["passes"], twin["passes"]
    starts = [math.dist(a["start"], b["start"]) for a, b in zip(base_passes, twin_passes)]
    stations = []
    for a, b in zip(base_passes, twin_passes):
        directed = max(math.dist(a["start"], b["start"]), math.dist(a["end"], b["end"]))
        reversed_pass = max(math.dist(a["start"], b["end"]), math.dist(a["end"], b["start"]))
        stations.append(min(directed, reversed_pass) if variant == "mirror" else directed)
    base_links, twin_links = base["link_lengths"], twin["link_lengths"]
    link_delta = largest_delta([link[1] for link in base_links], [link[1] for link in twin_links])
    result.update(
        regions_match=base["regions"] == twin["regions"],
        passes_match=len(base_passes) == len(twin_passes),
        families_match=base["families"] == twin["families"],
        family_order_match=[p["family"] for p in base_passes] == [p["family"] for p in twin_passes],
        first_start_mismatch=next((i for i, delta in enumerate(starts) if delta > radius / 8), None),
        max_start_delta_mm=max(starts, default=0.0),
        first_station_mismatch=next((i for i, delta in enumerate(stations) if delta > radius / 8), None),
        max_station_delta_mm=max(stations, default=0.0),
        link_kinds_match=[p[0] for p in base_links] == [p[0] for p in twin_links],
        max_link_delta_mm=link_delta,
        cut_delta_mm=twin["cut_mm"] - base["cut_mm"],
    )
    result["cut_match"] = abs(result["cut_delta_mm"]) <= 0.03 * base["cut_mm"]
    a = base["mapped_reach"]["remaining_reachable_mm2"]
    b = twin["mapped_reach"]["remaining_reachable_mm2"]
    result["residue_delta_mm2"] = b - a
    result["residue_match"] = abs(b - a) <= max(1, 0.03 * a)
    result["first"] = (
        result["discrete"][0] if result["discrete"] else
        next((stage for stage, matched in [
            ("regions", result["regions_match"]), ("passes", result["passes_match"]),
            ("families", result["families_match"]), ("order", result["family_order_match"]),
            ("stations", result["first_station_mismatch"] is None), ("links", result["link_kinds_match"]),
            ("link lengths", link_delta <= radius / 8),
            ("cut length", result["cut_match"]), ("residue", result["residue_match"]),
        ] if not matched), None)
    )
    return result


def replay_mapped_coverage(source, out, level, variant, replay):
    """Measure all sweeps on the same independent run-16 reach lattice."""
    name = f"level-{level}-after.json"
    artifact = out / name
    if variant == "base" or run16.read(out / "state.json")["plan"] != "pass" or not artifact.exists():
        return
    mapped = out / "mapped"
    mapped.mkdir(exist_ok=True)
    # Reflection exchanges the loaded side. Coverage commutes with the
    # mapping, but a physical climb certificate must use the reflected input.
    replay = replay and variant != "mirror"
    plan = run16.read(artifact)
    scale = 2 if variant == "double" else 1
    for p in plan["after_path"]:
        p["x"], p["y"] = transform(point(p), variant, True)
        p["z_chart_depth"] /= scale
    plan["finish_stretch_mm"] /= scale
    for stretch in plan["finish_stretches"]:
        for key in ("from", "to"):
            stretch[key] = transform(stretch[key], variant, True)
        stretch["length_mm"] /= scale
    (mapped / name).write_text(json.dumps(plan if replay else {"after_path": plan["after_path"]}))
    run16.spike(["coupons", "reach", source, mapped], log=out / "run.log")
    if replay:
        run16.spike(["compare", source, mapped, "--levels", str(level)], log=out / "run.log")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--pictures", type=Path)
    parser.add_argument("--bin", type=Path, default=run16.BIN)
    parser.add_argument("--without-trace", action="store_true", help="use an archived executable")
    parser.add_argument("--mapped-replay", action="store_true", help="also verify mapped path certificates")
    parser.add_argument("cases", nargs="*", help="exact case names, or all cases when omitted")
    args = parser.parse_args()
    run16.OUT = args.out.resolve()
    run16.REPORT = args.pictures or run16.OUT / "pictures"
    run16.BIN = args.bin.resolve()
    run16.OUT.mkdir(parents=True, exist_ok=True)
    results = {}
    available = run16.setups(not args.cases or any(name in run16.SAMPLES for name in args.cases))
    unknown = set(args.cases) - {name for name, _, _ in available}
    if unknown:
        parser.error(f"unknown cases: {sorted(unknown)}")
    for name, level, source in available:
        if args.cases and name not in args.cases:
            continue
        original = run16.read(source / f"level-{level}.json")
        probes = probe_points(original)
        variants = run16.OUT / "inputs" / name
        run16.spike(["coupons", "twins", source, variants])
        case = {}
        for variant in ("base", *run16.TWINS):
            inputs = source if variant == "base" else variants / variant
            witness = variants / f"probes-{variant}.json"
            witness.write_text(json.dumps([transform(p, variant) for p in probes]))
            run16.audit((name, level, variant, inputs), probes=None if args.without_trace else witness)
            out = run16.OUT / "corpus" / name / variant
            replay_mapped_coverage(source, out, level, variant, args.mapped_replay)
            case[variant] = summarize(out, level, variant, not args.without_trace)
        case["comparison"] = {
            v: compare(case["base"], case[v], v, original["tool_radius"]) for v in run16.TWINS
        }
        for variant, delta in case["comparison"].items():
            print(f"{name}/{variant}: first={delta['first']} detail={delta.get('discrete')}"
                  f" numeric={delta.get('numeric')}", flush=True)
        results[name] = case
        (run16.OUT / "orientation.json").write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
