#!/usr/bin/env python3
"""Measure the three tracked level families against frozen inputs and stock replay."""

import argparse
from collections import Counter
import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import sys
import time

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("run22s_measure", HERE.parent / "run22s/measure.py")
measure = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = measure
spec.loader.exec_module(measure)

ARMS = ("poisson", "wall", "harmonic")
LOAD_FIELDS = (
    "cut_length",
    "under_half_aim_length",
    "nominal_sampled_cut_length",
    "nominal_over_ceiling_length",
)
FIGURES = {"l-asymmetric-skin/base": "l", "mold-l11": "mold-l11"}


def cases(full_bracket):
    yield from measure.cases("coupons")
    for level in range(7) if full_bracket else (0, 3, 5):
        yield measure.Case(f"bracket-l{level}", "base", level, "bracket")
    yield measure.Case("mold-l11", "base", 11, "mold")


def plan_case(args, case, arm):
    source = args.reference / "inputs" / case.key
    if case.sample == "bracket" and case.level == 6:
        source = measure.ROOT / "target/s5/bracket"
    overrides = {
        "S5_LEVEL_TRACK": "1",
        "S5_LEVEL_FAMILY": arm,
        "S5_LEVEL_BRIDGES": "1",
    }
    if case.sample:
        overrides["S5_POST_MODEL"] = str(
            measure.ROOT / "target/s5" / case.sample / "posted-model.json"
        )
    for repeat in range(1, 4):
        out = args.scratch / arm / case.key / str(repeat)
        out.mkdir(parents=True, exist_ok=True)
        if (out / "wall-s").is_file() and (out / case.path_file).is_file():
            continue
        start = time.monotonic()
        measure.command([args.binary, "plan", source, out, "--fronts", "wavefront"],
                        out / "plan.log", overrides)
        elapsed = time.monotonic() - start
        if not (out / case.path_file).is_file():
            raise RuntimeError(f"missing {case.path_file}, see {out / 'plan.log'}")
        (out / "wall-s").write_text(f"{elapsed:.6f}\n")
        print(f"{arm} {case.key} run {repeat} command {elapsed:.3f} s", flush=True)


def share_plan(args, case, prefix, arm):
    for repeat in range(1, 4):
        source = args.scratch / arm / prefix.key / str(repeat)
        out = args.scratch / arm / case.key / str(repeat)
        out.mkdir(parents=True, exist_ok=True)
        for name in (case.path_file, "wall-s"):
            measure.link(source / name, out / name)


def replay_case(args, case, prefix, arm):
    out = args.scratch / "replay" / arm / case.key
    out.mkdir(parents=True, exist_ok=True)
    measure.link(args.scratch / arm / case.key / "1" / case.path_file, out / case.path_file)
    if case.sample:
        if case.key == prefix.key:
            measure.posted_replay(args, case, out)
        else:
            for name in ("after-camcheck.json", "posted-status"):
                measure.link(args.scratch / "replay" / arm / prefix.key / name, out / name)
    source = args.scratch / "replay-input" / case.key
    source.mkdir(parents=True, exist_ok=True)
    if case.sample:
        original = measure.ROOT / "target/s5" / case.sample
        summary = measure.read(original / "summary.json")
    else:
        original = args.reference / "replay-input" / case.key
        summary = {"sample": case.family}
    measure.link(original / case.dump_file, source / case.dump_file)
    summary["radial_allowance_mm"] = 0.30 if case.sample else 0.0
    measure.write(source / "summary.json", summary)
    measure.command([args.binary, "compare", source, out, "--levels", str(case.level), "--residue-data"],
                    out / "compare.log", {"S5_SLIVER_GATES": "1"})
    print(f"{arm} {case.key} evaluator replay", flush=True)


def load_shares(load):
    cut = load.get("cut_length", 0)
    sampled = load.get("nominal_sampled_cut_length", 0)
    return {
        "tracker_under_half_aim_pct": 100 * load["under_half_aim_length"] / cut if cut else None,
        "tracker_nominal_sampled_pct": 100 * sampled / cut if cut else None,
        "tracker_nominal_over_ceiling_pct": (
            100 * load["nominal_over_ceiling_length"] / sampled if sampled else None
        ),
    }


def collect(args, case, arm):
    row, _, plan, stepper = measure.summarize_case(args, case, arm)
    out = args.scratch / "replay" / arm / case.key
    evaluated = measure.read(out / "metrics.json")["levels"][0]["after"]
    wavefront = plan.get("wavefront") or {}
    tracker = wavefront.get("level_track") or {}
    production = measure.read(out / "after-camcheck.json") if case.sample else {}
    for repeat in (2, 3):
        other = measure.read(args.scratch / arm / case.key / str(repeat) / case.path_file)
        if (((other.get("wavefront") or {}).get("level_track") or {}) != tracker
                or any(other.get(key) != plan.get(key) for key in ("gaps", "fallbacks"))):
            raise ValueError(f"non-repeatable {arm} {case.key} planner receipts")
    load_totals = Counter()
    passes = []
    end_counts = Counter()
    lowers = Counter()
    for i, attempt in enumerate(tracker.get("pass_log", []), 1):
        load = {k: attempt.get("load", {}).get(k, 0) for k in LOAD_FIELDS}
        load_totals.update(load)
        drops = Counter(drop["refusal"] for drop in attempt["local_drops"])
        lowers.update(drops)
        end_counts[attempt["end"]] += 1
        passes.append(dict(
            arm=arm, case=case.key, attempt=i, scalar_family=attempt.get("scalar_family"),
            end=attempt["end"], removed=attempt["removed"], field_level=attempt["level"],
            clearance_floor=attempt["bracket_floor"], sampled_peak_deg=attempt["sampled_peak_degrees"],
            lookahead=attempt["lookahead"], lowerings=drops.total(),
            lowerings_by_cause=json.dumps(drops, sort_keys=True),
            leftover_stretches=len(attempt["leftovers"]),
            **load, **load_shares(load),
        ))
    if posted := evaluated.get("posted"):
        exact_entry = posted["cycle"]["entry_s"]
        exact_other = posted["cycle"]["other_s"]
    else:
        path = plan["after_path"]
        exact_entry = sum(measure.block_seconds(a, b) for a, b in zip(path, path[1:])
                          if b["kind"] in {"Ramp", "Plunge"})
        exact_other = 0.0
    certificates = tracker.get("certificates")
    emitted_chords = tracker.get("emitted_chords")
    row.update(
        case_key=case.key,
        command_scope="Bracket prefix" if case.sample == "bracket" else
                      "Mold prefix" if case.sample else "single coupon",
        tagged_passes=len(plan["pass_tags"]), removing_passes=evaluated["pass_count"],
        lateral_cut_mm=evaluated["lateral_cut_mm"],
        tagged_families=json.dumps(Counter(tag["family"] for tag in plan["pass_tags"]), sort_keys=True),
        wall_over_tolerance_mm=evaluated["wall_skin"]["over_tolerance_mm"],
        wall_excess_max_mm=evaluated["wall_skin"]["excess_max_mm"],
        exact_stop_entry_s=exact_entry, exact_stop_other_s=exact_other,
        blended_entry_s=evaluated["est_entry_s"],
        posted_prefix_entry_violations=production.get("entry_violations"),
        tracker_passes=tracker.get("passes"), tracker_end_causes=json.dumps(end_counts, sort_keys=True),
        tracker_attempted_families=json.dumps(tracker.get("field_attempts", {}), sort_keys=True),
        bite_end_causes=json.dumps(stepper.get("pass_ends", {}), sort_keys=True),
        open_departures=json.dumps(wavefront.get("open_ends", {}), sort_keys=True),
        lowerings=lowers.total(), lowerings_by_cause=json.dumps(lowers, sort_keys=True),
        tracker_boundary_chords=tracker.get("boundary_chords"),
        tracker_cheap_load_samples=tracker.get("cheap_load_samples"),
        tracker_certificates=certificates, tracker_emitted_chords=emitted_chords,
        tracker_certificates_per_emitted_chord=(
            certificates / emitted_chords if certificates is not None and emitted_chords else None
        ),
        tracker_bite_handoffs=tracker.get("bite_handoffs"),
        tracker_leftover_handoffs=tracker.get("leftover_handoffs"),
        tracker_bridges=len(tracker.get("air_bridges", {}).get("taken", [])),
        leftover_bridges=len(stepper.get("leftover_bridges", {}).get("taken", [])),
        **{key: load_totals[key] for key in LOAD_FIELDS}, **load_shares(load_totals),
    )
    if name := FIGURES.get(case.key):
        shutil.copyfile(out / f"machinist-level-{case.level}.png", args.output / f"{arm}-{name}.png")
    return row, passes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("plan", "replay", "report", "measure"))
    parser.add_argument("--arm", action="append", choices=ARMS)
    parser.add_argument("--case", action="append", help="Select a case by key")
    parser.add_argument("--full-bracket", action="store_true", help="Replay Bracket L0–L6")
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--scratch", type=Path, required=True)
    parser.add_argument("--output", type=Path, default=HERE)
    parser.add_argument("--reference", type=Path, default=Path("/tmp/s5-run22s2/final"))
    parser.add_argument("--baseline-archive", type=Path, default=Path("/tmp/s5-run21p/bitmap-combined"))
    parser.add_argument("--camcheck", type=Path, default=Path("/tmp/s5-run20u/review/release/deps/chipwise_cam"))
    args = parser.parse_args()
    args.binary = args.binary.resolve(strict=True)
    args.scratch = args.scratch.resolve()
    args.scratch.mkdir(parents=True, exist_ok=True)
    identity = hashlib.sha256(args.binary.read_bytes()).hexdigest() + "\n"
    stamp = args.scratch / "binary-sha256"
    if stamp.exists() and stamp.read_text() != identity:
        parser.error("scratch belongs to a different binary")
    stamp.write_text(identity)
    all_cases = list(cases(args.full_bracket))
    work = [case for case in all_cases if not args.case or case.key in args.case]
    if not work or set(args.case or ()) - {case.key for case in work}:
        parser.error("unknown or empty case selection")
    bracket_prefix = next(case for case in reversed(all_cases) if case.sample == "bracket")
    rows, passes = [], []
    args.output.mkdir(parents=True, exist_ok=True)
    for arm in args.arm or ARMS:
        scopes = {case: bracket_prefix if case.sample == "bracket" else case for case in work}
        if args.phase in {"plan", "measure"}:
            for prefix in dict.fromkeys(scopes.values()):
                plan_case(args, prefix, arm)
            for case, prefix in scopes.items():
                if prefix != case:
                    share_plan(args, case, prefix, arm)
        if args.phase in {"replay", "measure"}:
            for prefix in dict.fromkeys(scopes.values()):
                replay_case(args, prefix, prefix, arm)
            for case, prefix in scopes.items():
                if prefix != case:
                    replay_case(args, case, prefix, arm)
        if args.phase in {"report", "measure"}:
            for case in work:
                row, attempts = collect(args, case, arm)
                rows.append(row)
                passes.extend(attempts)
    if rows:
        measure.table(args.output / "metrics.csv", rows)
        measure.table(args.output / "pass-ends.csv", passes)


if __name__ == "__main__":
    main()
