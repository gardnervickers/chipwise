#!/usr/bin/env python3
"""Level-tracking identity gate against the archived 401b85c8 planner."""

import argparse
from collections import Counter, defaultdict
import importlib.util
import json
import math
from pathlib import Path
import shutil
import sys
import time
from types import SimpleNamespace

ROOT = Path.cwd()
DESIGN = ROOT / "cam/design/multiaxis/s5/iter4"
PRIOR = Path("/tmp/s5-run22s2/final")
SCRATCH = Path("/tmp/s5-run22L")
MODE = "level-track"

spec = importlib.util.spec_from_file_location("run22s_measure", DESIGN / "run22s/measure.py")
measure = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = measure
spec.loader.exec_module(measure)


def plan(args, case):
    overrides = {"S5_LEVEL_TRACK": "1"}
    if case.sample:
        overrides["S5_POST_MODEL"] = str(ROOT / "target/s5" / case.sample / "posted-model.json")
    for repeat in range(1, 4):
        out = args.scratch / MODE / case.key / str(repeat)
        out.mkdir(parents=True, exist_ok=True)
        if (out / "wall-s").is_file() and (out / case.path_file).is_file():
            continue
        start = time.monotonic()
        measure.command([args.binary, "plan", args.reference / "inputs" / case.key, out, "--fronts", "wavefront"],
                        out / "plan.log", overrides)
        elapsed = time.monotonic() - start
        if not (out / case.path_file).is_file():
            raise RuntimeError(f"missing plan export for {case.key}, see {out / 'plan.log'}")
        (out / "wall-s").write_text(f"{elapsed:.6f}\n")
        print(f"{case.key} run {repeat} command {elapsed:.3f} s", flush=True)


def replay(args, case):
    output = args.scratch / "replay" / MODE / case.key
    output.mkdir(parents=True, exist_ok=True)
    measure.link(args.scratch / MODE / case.key / "1" / case.path_file, output / case.path_file)
    if case.sample:
        measure.posted_replay(args, case, output)
    source = args.scratch / "replay-input" / case.key
    source.mkdir(parents=True, exist_ok=True)
    original = args.reference / "replay-input" / case.key
    measure.link(original / case.dump_file, source / case.dump_file)
    summary = measure.read(original / "summary.json") if case.sample else {"sample": case.family}
    summary["radial_allowance_mm"] = 0.30 if case.sample else 0.0
    measure.write(source / "summary.json", summary)
    measure.command([args.binary, "compare", source, output, "--levels", str(case.level), "--residue-data"],
                    output / "compare.log", {"S5_SLIVER_GATES": "1"})
    print(f"{case.key} evaluator replay", flush=True)


def segments(path, tag):
    moves = path["after_path"]
    for index in range(max(1, tag["first_chord"]), tag["last_chord"] + 1):
        a, b = moves[index - 1:index + 1]
        if b["kind"] in measure.CUT:
            yield (a["x"], a["y"]), (b["x"], b["y"])


def interpolate(a, b, t):
    return tuple(x + t * (y - x) for x, y in zip(a, b))


def body(chords, inset):
    lengths = [math.dist(a, b) for a, b in chords]
    total = sum(lengths)
    cursor = 0.0
    for (a, b), length in zip(chords, lengths):
        lo = max(0.0, inset - cursor)
        hi = min(length, total - inset - cursor)
        if lo < hi:
            yield interpolate(a, b, lo / length), interpolate(a, b, hi / length)
        cursor += length


def point_distance(point, a, b):
    dx, dy = b[0] - a[0], b[1] - a[1]
    px, py = point[0] - a[0], point[1] - a[1]
    squared = dx * dx + dy * dy
    t = min(1.0, max(0.0, (px * dx + py * dy) / squared)) if squared else 0.0
    return math.hypot(px - t * dx, py - t * dy)


def within_toolpath_tolerance(source, target, inset, tolerance):
    """Prove coverage of the source body by the target's tolerance tube."""
    pitch = max(inset / 4.0, tolerance)
    cells = defaultdict(list)

    def bins(a, b):
        lo = [math.floor((min(x, y) - tolerance) / pitch) for x, y in zip(a, b)]
        hi = [math.floor((max(x, y) + tolerance) / pitch) for x, y in zip(a, b)]
        return ((x, y) for x in range(lo[0], hi[0] + 1) for y in range(lo[1], hi[1] + 1))

    for a, b in target:
        for cell in bins(a, b):
            cells[cell].append((a, b))

    def nearest(point):
        cell = tuple(math.floor(x / pitch) for x in point)
        return min((point_distance(point, a, b) for a, b in cells[cell]), default=math.inf)

    for a, b in body(source, inset):
        # Distance to the target is 1-Lipschitz. Endpoint distances plus
        # half the spacing bound the entire subchord. The lower floor can
        # leave a borderline comparison inconclusive.
        queue = [(a, b, nearest(a), nearest(b))]
        while queue:
            lo, hi, d_lo, d_hi = queue.pop()
            length = math.dist(lo, hi)
            if max(d_lo, d_hi) > tolerance:
                return False
            if max(d_lo, d_hi) + length / 2.0 <= tolerance:
                continue
            if length <= tolerance / 32.0:
                return None
            mid = interpolate(lo, hi, 0.5)
            d_mid = nearest(mid)
            queue += [(lo, mid, d_lo, d_mid), (mid, hi, d_mid, d_hi)]
    return True


def compare_passes(reference, candidate, case, archive):
    dump = measure.read(archive / "inputs" / case.key / case.dump_file)
    inset = dump["tool_radius"]
    tolerance = dump.get("toolpath_tolerance_mm") or 0.010
    previous = reference.get("pass_tags", [])
    tracked = candidate.get("pass_tags", [])
    checks = []
    for baseline_tag, candidate_tag in zip(previous, tracked):
        if baseline_tag["family"] != candidate_tag["family"]:
            checks.append(False)
            continue
        baseline = list(segments(reference, baseline_tag))
        new = list(segments(candidate, candidate_tag))
        checks.append(False if not baseline or not new else all(
            within_toolpath_tolerance(a, b, inset, tolerance) is True
            for a, b in [(baseline, new), (new, baseline)]
        ))
    return len(previous), len(tracked), sum(checks), tolerance


def result(args, case, mode):
    if mode == MODE:
        scope = args
        wall_dir = args.scratch / "replay" / MODE / case.key
    else:
        scope = SimpleNamespace(scratch=args.reference, kernel_reference=args.kernel_reference)
        wall_dir = args.reference / "wall/replay/current" / case.key
    row, checkpoints, selected, step = measure.summarize_case(scope, case, mode)
    wall = measure.read(wall_dir / "metrics.json")["levels"][0]["before" if mode == "kernel" else "after"]
    row["replayed_pass_ranges"] = len(checkpoints)
    row["removing_passes"] = wall["pass_count"]
    row["tagged_passes"] = len(selected.get("pass_tags", [])) if selected else None
    row["tagged_family_histogram"] = json.dumps(Counter(
        tag["family"] for tag in selected.get("pass_tags", [])
    ), sort_keys=True) if selected else None
    row["lateral_cut_mm"] = wall["lateral_cut_mm"]
    row.update({f"wall_{key}": value for key, value in wall["wall_skin"].items()})
    diagnostics = (selected.get("wavefront") or {}).get("level_track") or {}
    if mode == MODE:
        repeats = [measure.read(args.scratch / MODE / case.key / str(repeat) / case.path_file)
                   for repeat in (2, 3)]
        for repeat in repeats:
            candidate_diagnostics = (repeat.get("wavefront") or {}).get("level_track") or {}
            if (candidate_diagnostics != diagnostics or repeat.get("gaps") != selected.get("gaps")
                    or repeat.get("fallbacks") != selected.get("fallbacks")):
                raise RuntimeError(f"nondeterministic planning receipts for {case.key}")
        row["command_scope"] = "schedule through level" if case.sample else "single coupon"
        row["plan_time_source"] = "four-worker configured level tracking"
        for key, value in diagnostics.items():
            if key != "pass_log":
                row[f"level_track_{key}"] = value
        row["level_track_local_drops"] = sum(len(attempt["local_drops"]) for attempt in diagnostics.get("pass_log", ()))
        chords = diagnostics.get("emitted_chords", 0)
        certificates = diagnostics.get("certificates")
        row["level_track_certificates_per_chord"] = certificates / chords if chords and certificates is not None else None
    return row, checkpoints, selected


def compare_twins(rows):
    index = {(row["case"], row["variant"], row["method"]): row for row in rows}
    for row in rows:
        variant = row["variant"]
        if variant not in {"rotate", "shift", "mirror", "double"} or row["method"] == "kernel":
            continue
        base = index.get((row["case"], "base", row["method"]))
        if not base:
            continue
        scale = 2 if variant == "double" else 1
        length_delta = row["lateral_cut_mm"] / scale - base["lateral_cut_mm"]
        residue_delta = row["reachable_remaining_mm2"] / scale ** 2 - base["reachable_remaining_mm2"]
        same_families = row["tagged_family_histogram"] == base["tagged_family_histogram"]
        no_new_gate = all(not row[key] or bool(base[key]) for key in (
            "slivers_final", "cleanup_passes", "wall_over_tolerance_mm", "illegal_centre_chords",
            "non_climb_mm", "over_normal_unrecorded_mm", "same_family_crossings",
        ))
        yield dict(case=row["case"], variant=variant, method=row["method"],
                   identical_family_histogram=same_families, lateral_cut_delta_mm=length_delta,
                   reachable_residue_delta_mm2=residue_delta, no_new_gate_failure=no_new_gate,
                   twin_match=same_families and no_new_gate
                   and abs(length_delta) <= 0.03 * base["lateral_cut_mm"]
                   and abs(residue_delta) <= max(1.0, 0.03 * base["reachable_remaining_mm2"]))


def report(args, work, reference_only=False):
    rows, passes, gates, diagnostics = [], [], [], []
    modes = ("kernel", "current") if reference_only else ("kernel", "current", MODE)
    for case in work:
        matrix, plans = {}, {}
        for mode in modes:
            row, checkpoints, selected = result(args, case, mode)
            rows.append(row)
            matrix[mode] = row
            plans[mode] = selected
            if mode == MODE:
                diagnostics.append({"case": case.key, "wavefront": selected.get("wavefront"),
                                    "gaps": selected.get("gaps"), "fallbacks": selected.get("fallbacks")})
            for index, checkpoint in enumerate(checkpoints, 1):
                flat = {k: v for k, v in checkpoint.items() if k != "slivers"}
                passes.append(dict(case=case.key, method=mode, pass_number=index, **flat,
                                   sliver_count=checkpoint["slivers"]["count"],
                                   sliver_area_mm2=checkpoint["slivers"]["area_mm2"]))
        if reference_only:
            continue
        current, candidate = matrix["current"], matrix[MODE]
        previous, new, matching, tolerance = compare_passes(plans["current"], plans[MODE], case, args.reference)
        coverage = math.isclose(current["reachable_remaining_mm2"], candidate["reachable_remaining_mm2"],
                                rel_tol=0.0, abs_tol=1e-8)
        slivers = current["slivers_final"] == candidate["slivers_final"] == 0
        count = abs(new - previous) <= 0.10 * previous
        wall = candidate["wall_over_tolerance_mm"] == 0.0
        gates.append({"case": case.key, "coverage_equal": coverage, "zero_slivers": slivers,
                      "cleanup_equal": current["cleanup_passes"] == candidate["cleanup_passes"],
                      "tagged_pass_count_within_10_pct": count, "wall_skin_in_tolerance": wall,
                      "current_tagged_passes": previous, "candidate_tagged_passes": new,
                      "corresponding_pass_bodies_in_tolerance": matching,
                      "path_tolerance_mm": tolerance, "all_pass_bodies_in_tolerance": previous == new == matching,
                      "drop_gate_pass": coverage and slivers})
    args.output.mkdir(exist_ok=True, parents=True)
    suffix = "-reference" if reference_only else ""
    measure.table(args.output / f"metrics{suffix}.csv", rows)
    measure.table(args.output / f"passes{suffix}.csv", passes)
    measure.table(args.output / f"twin-gates{suffix}.csv", list(compare_twins(rows)))
    if reference_only:
        return
    measure.table(args.output / "identity-gates.csv", gates)
    (args.output / "planner-receipts.json").write_text(json.dumps(diagnostics, indent=2) + "\n")
    for case in work:
        names = {"b-convex-band/base": "b", "bracket-l3": "bracket-l3", "mold-l11": "mold-l11"}
        if case.key in names:
            image = args.scratch / "replay" / MODE / case.key / f"machinist-level-{case.level}.png"
            if image.is_file():
                shutil.copyfile(image, args.output / f"{names[case.key]}.png")
    for gate in gates:
        print(f"{gate['case']} coverage/slivers {'PASS' if gate['drop_gate_pass'] else 'FAIL'}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("plan", "replay", "report", "reference", "measure"))
    parser.add_argument("--stage", choices=("ab", "identity", "remaining", "all"), default="ab")
    parser.add_argument("--case", action="append", help="Select a case by key")
    parser.add_argument("--scratch", type=Path, default=SCRATCH / "trial")
    parser.add_argument("--reference", type=Path, default=PRIOR)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "cam/spikes/s5-front/target/release/s5")
    parser.add_argument("--baseline-archive", type=Path, default=Path("/tmp/s5-run21p/bitmap-combined"))
    parser.add_argument("--camcheck", type=Path, default=Path("/tmp/s5-run20u/review/release/deps/chipwise_cam"))
    args = parser.parse_args()
    args.scratch = args.scratch.resolve()
    args.binary = args.binary.resolve()
    args.output = args.output or args.scratch / "report"
    args.kernel_reference = measure.read(DESIGN / "run22s/kernel-reference-timings.json")
    work = list(measure.cases("gate" if args.stage in {"ab", "identity"} else args.stage))
    if args.stage == "ab":
        work = [case for case in work if case.family in measure.COUPONS[:2]]
    if args.case:
        work = [case for case in work if case.key in args.case]
    if not work:
        parser.error("no matching cases")
    if args.phase == "reference":
        report(args, work, reference_only=True)
        return
    if args.phase in {"plan", "measure"}:
        for case in work:
            plan(args, case)
    if args.phase in {"replay", "measure"}:
        for case in work:
            replay(args, case)
    if args.phase in {"report", "measure"}:
        report(args, work)


if __name__ == "__main__":
    main()
