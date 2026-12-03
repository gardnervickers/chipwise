"""Collect scheduled sample and synthetic coupon receipts for run 20c."""

import argparse
from collections import Counter, defaultdict
import csv
import json
from pathlib import Path
import re

SAMPLES = ("bracket", "manifold", "mold")
CUT = {"Cut", "WallContour"}
REFUSAL = re.compile(
    r"s5_start_refusal level=(\d+) wall=false .* reason=(.*)"
)
INVENTORY = re.compile(r"s5 front inventory L(\d+)(.*)")
BAND_QUERY = re.compile(
    r"S5_BAND_QUERY depth=(\S+) margin=(\S+) from=(\[.*?\]) to=(\[.*?\]) "
    r"off=(\w+) band=(\w+) m010=(\w+) m020=(\w+)"
)
PATH_FIELDS = (
    "after_path", "pass_tags", "lead_tags", "link_tags", "path_exceptions",
    "finish_stretches", "gaps", "fallbacks", "incoming", "replay_source_entries",
    "swept_link_certificate_required",
)


def load(path):
    return json.loads(path.read_text())


def planner_events(log):
    counts = defaultdict(Counter)
    for line in log.read_text().splitlines():
        if match := REFUSAL.fullmatch(line):
            level, reason = match.groups()
            counts[int(level)][reason] += 1
        if match := INVENTORY.fullmatch(line):
            level, pairs = match.groups()
            for entry in pairs.split():
                key, value = entry.split("=")
                counts[int(level)][key] += int(value)
    return counts


def refusal_metrics(plan, events):
    stats = plan.get("link_checks") or {}
    ends = (plan.get("wavefront") or {}).get("open_ends", {})
    counters = plan.get("counters") or {}
    lifts = stats.get("lifts", [])
    return {
        "front_start_refusals": events["front has no certified approach from cleared stock"],
        "planning_blocked_link_endpoints": counters.get("blocked_link_endpoints", 0),
        "open_pass_end_lifts": ends.get("lift", 0),
        "closed_departure_routes_refused": events["closed.departure"]
        - events["closed.departure_accepted"],
        "closed_wall_departure_lift": events["closed.departure_lift"],
        "posted_stay_down_certificate_failed": sum(
            lift["reason"] == "certificate_failed" for lift in lifts
        ),
        "posted_stay_down_no_route": sum(
            lift["reason"] == "no_cleared_route" for lift in lifts
        ),
        "posted_stay_down_route_budget": sum(
            lift["reason"] == "route_search_budget" for lift in lifts
        ),
        "posted_stay_down_outside_return_lane": sum(
            lift["reason"] == "outside_family_return_lane" for lift in lifts
        ),
        "posted_stay_down_slower_than_lift": sum(
            lift["reason"] == "route_slower_than_lift" for lift in lifts
        ),
        "posted_lifts_from_cut": sum(lift["from"]["kind"] in CUT for lift in lifts),
        "posted_lift_records": len(lifts),
        "posted_certified_stay_down_fed": stats.get("certified_stay_down_fed", 0),
        "scheduled_pass_no_arrival": events["arrival.posted_pass_no_arrival"],
        "scheduled_wall_no_arrival": events["arrival.wall_run_no_arrival"],
        "scheduled_wall_no_transfer": events["arrival.wall_run_no_transfer"],
        "scheduled_pass_load_refused": events["arrival.posted_pass_load_refused"],
        "scheduled_wall_load_refused": events["arrival.wall_run_load_refused"],
        "posted_blocked_arrivals": len(stats.get("blocked_arrivals", [])),
    }


def replay_metrics(replay):
    verify = replay.get("verification", {})
    order = replay["orderliness"]
    return {
        "residue_mm2": replay["reachable_residue_mm2"],
        "lifts": replay["lifts"],
        "replay_blended_s": replay["est_cycle_s"],
        "replay_blended_noncut_s": replay["link_s"] + replay["rapid_s"],
        "plan_ms": replay["plan_wall_ms"],
        "same_family_cut_crossings": order["same_family_cut_crossings"],
        "replay_failed_rapid_certificates": replay.get("rapid_certificate_replay", {}).get(
            "failed_chords"
        ),
        "replay_contact_chord_mm": verify.get("contact_chord_mm", (
            0.0 if verify.get("uncleared_link_chords") == 0 else None
        )),
        **{
            key: value
            for key, value in verify.items()
            if not key.startswith("first_")
        },
    }


def posted_metrics(post, level, kernel):
    side = "baseline_" if kernel else ""
    cycle = post[side + "levels"][level]["cycle_split"]
    return {
        "posted_exact_stop_s": sum(cycle.values()),
        "posted_exact_stop_noncut_s": cycle["fed_links_s"] + cycle["rapid_s"],
        "posted_rapid_collisions": len(post[side + "level_stock"][level]["rapid_collisions"]),
        "posted_omitted_cuts": None if kernel else post["omitted_cut_chords"][level],
        "posted_omitted_entries": None if kernel else post["omitted_entry_chords"][level],
        "posted_unposted_reconstructed_cuts": None if kernel else sum(
            span["last_chord"] - span["first_chord"] + 1
            for span in post["cut_chord_coverage"][level]["reconstructed_cut_moves_without_posted_motion"]
        ),
    }


def witness_records(path, replay, **scope):
    verify = replay["verification"]
    for key, value in verify.items():
        if key.startswith("first_") and value is not None:
            metric = key.removeprefix("first_").removesuffix("_at")
            yield {
                **scope,
                "metric": metric,
                "value": verify.get(metric + "_mm", verify.get(metric + "_chords")),
                "first_at": value,
                "receipt": str(path),
            }


def same_path(a, b):
    return all(a.get(key) == b.get(key) for key in PATH_FIELDS)


def sample_rows(root, witnesses):
    for sample in SAMPLES:
        baseline_plans = {}
        for mode in ("off", "on"):
            directory = root / mode / f"wavefront-{sample}"
            metrics_path = directory / "metrics.json"
            post = load(directory / "after-camcheck.json")
            events = planner_events(directory / "plan.log")
            for row in load(metrics_path)["levels"]:
                index = row["level"]
                plan = load(directory / f"level-{index}-after.json")
                if mode == "off":
                    baseline_plans[index] = plan
                    yield {
                        "sample": sample, "level": index, "mode": "kernel",
                        **replay_metrics(row["before"]),
                        **posted_metrics(post, index, kernel=True),
                    }
                replay = row["after"]
                witnesses.extend(witness_records(
                    metrics_path.relative_to(root), replay, case=sample, level=index, mode=mode
                ))
                yield {
                    "sample": sample, "level": index, "mode": mode,
                    "same_path_as_off": same_path(baseline_plans[index], plan),
                    "preparation_ms": plan["preparation_ms"],
                    **replay_metrics(replay),
                    **posted_metrics(post, index, kernel=False),
                    **refusal_metrics(plan, events[index]),
                }


def coupon_rows(root, witnesses):
    suffix = Path("wavefront-coupons/corpus")
    for state_file in sorted((root / "off" / suffix).glob("*/*/state.json")):
        name, variant = state_file.parts[-3:-1]
        baseline = load(state_file.with_name("level-0-after.json"))
        for mode in ("off", "on"):
            directory = root / mode / suffix / name / variant
            plan = load(directory / "level-0-after.json")
            metrics_path = directory / "metrics.json"
            replay = load(metrics_path)["levels"][0]["after"]
            state = load(directory / "state.json")
            witnesses.extend(witness_records(
                metrics_path.relative_to(root), replay, case=name, variant=variant, mode=mode
            ))
            yield {
                "coupon": name, "variant": variant, "mode": mode,
                "same_path_as_off": same_path(baseline, plan),
                **state,
                **replay_metrics(replay),
                **refusal_metrics(plan, planner_events(directory / "run.log")[0]),
            }


def pass_ends(root):
    for sample in SAMPLES:
        for mode in ("off", "on"):
            receipt = root / mode / f"{sample}-pass-ends.jsonl"
            for line in receipt.read_text().splitlines():
                row = json.loads(line)
                x, y = row.pop("xy")
                yield {"sample": sample, "mode": mode, "x_mm": x, "y_mm": y, **row}


def band_queries(root):
    for sample in SAMPLES:
        receipt = root / "trace-results" / sample / "plan.log"
        for line in receipt.read_text().splitlines():
            if match := BAND_QUERY.fullmatch(line):
                depth, margin, start, end, off, band, ten, twenty = match.groups()
                x0, y0 = json.loads(start)
                x1, y1 = json.loads(end)
                yield {
                    "sample": sample, "depth_mm": depth, "band_margin_mm": margin,
                    "from_x_mm": x0, "from_y_mm": y0, "to_x_mm": x1, "to_y_mm": y1,
                    "off_clear": off, "band_clear": band,
                    "m010_clear": ten, "m020_clear": twenty,
                }


def write_csv(path, rows):
    fields = dict.fromkeys(key for row in rows for key in row)
    with path.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=fields, lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    witnesses = []
    samples = list(sample_rows(args.root, witnesses))
    coupons = list(coupon_rows(args.root, witnesses))
    if len(samples) != 37 * 3 or len(coupons) != 21 * 8 * 2:
        raise ValueError(f"Expected all sample levels and coupon variants, got {len(samples)} and {len(coupons)}")
    write_csv(args.output / "levels.csv", samples)
    write_csv(args.output / "coupons.csv", coupons)
    write_csv(args.output / "pass-ends.csv", list(pass_ends(args.root)))
    write_csv(args.output / "band-queries.csv", list(band_queries(args.root)))
    with (args.output / "replay-witnesses.jsonl").open("w") as stream:
        for row in witnesses:
            print(json.dumps(row, separators=(",", ":")), file=stream)


if __name__ == "__main__":
    main()
