#!/usr/bin/env python3
"""Render the S5 run 12 comparison, timing, and public replay evidence."""

import argparse
import json
import math
from collections import Counter
from pathlib import Path


SAMPLES = {"bracket": 3.0, "manifold": 3.0, "mold": 5.0, "coupon": 1.0}
TINY_GATES = {"tiny moves", "short family passes", "fed air"}
REPLAY_TRAVEL = {"Rapid", "Retract"}
REPLAY_ENTRY = {"Ramp", "Plunge"}


def read(path):
    return json.loads(path.read_text())


def number(value, digits=0):
    return "—" if value is None else f"{value:.{digits}f}"


def percent(value):
    return "—" if value is None else f"{value:.2%}"


def sequence(items, render=str):
    return " → ".join(str(render(item)) for item in items)


def table(headings, rows):
    def line(cells):
        return "| " + " | ".join(str(cell).replace("|", r"\|") for cell in cells) + " |"

    return ["", line(headings), line(["---:"] + ["---"] * (len(headings) - 1)),
            *(line(row) for row in rows), ""]


def names(items):
    return ", ".join(items) or "—"


def location(at):
    return f"({at[0]:.3f}, {at[1]:.3f})"


def event_count(orderliness, kind):
    events = orderliness[kind]
    return f"{sum(event['exception'] is None for event in events)}/{len(events)}"


def motion_times(points):
    """Match the junction model in src/eval/motion.rs for earlier path dumps."""
    acceleration = 2000.0
    corner_deviation = 0.02
    segments = []
    for start, end in zip(points, points[1:]):
        delta = [end[axis] - start[axis] for axis in ("x", "y", "z_chart_depth")]
        length = math.hypot(math.hypot(*delta[:2]), delta[2])
        if length <= 1e-10:
            continue
        kind = end["kind"]
        speed = 200.0 if kind in REPLAY_TRAVEL else 50.0
        segments.append((kind, length, speed, [value / length for value in delta]))

    junctions = [0.0] * (len(segments) + 1)
    for index, (left, right) in enumerate(zip(segments, segments[1:]), start=1):
        _, left_length, left_speed, left_axis = left
        _, right_length, right_speed, right_axis = right
        if left_speed != right_speed:
            continue
        dot = sum(a * b for a, b in zip(left_axis, right_axis))
        half_angle = 0.5 * math.acos(max(-1.0, min(1.0, dot)))
        cosine = math.cos(half_angle)
        relation = corner_deviation * cosine / (1 - cosine) if cosine < 1 else math.inf
        tangent = math.tan(half_angle)
        cap = 0.5 * min(left_length, right_length) / tangent if tangent > 0 else math.inf
        junctions[index] = min(left_speed, math.sqrt(acceleration * min(relation, cap)))

    for index, (_, length, _, _) in enumerate(segments):
        reachable = math.hypot(junctions[index], math.sqrt(2 * acceleration * length))
        junctions[index + 1] = min(junctions[index + 1], reachable)

    total = entry = 0.0
    for index in range(len(segments) - 1, -1, -1):
        kind, length, speed, _ = segments[index]
        end = junctions[index + 1]
        reachable = math.hypot(end, math.sqrt(2 * acceleration * length))
        start = junctions[index] = min(junctions[index], reachable)
        peak = min(speed, math.sqrt(acceleration * length + 0.5 * (start**2 + end**2)))
        accel = max(0.0, (peak**2 - start**2) / (2 * acceleration))
        decel = max(0.0, (peak**2 - end**2) / (2 * acceleration))
        seconds = (2 * peak - start - end) / acceleration + max(0, length - accel - decel) / peak
        total += seconds
        if kind in REPLAY_ENTRY:
            entry += seconds
    return total, entry


def entry_time(path, metrics):
    total, entry = motion_times(path)
    if not math.isclose(total, metrics["est_cycle_s"], rel_tol=1e-7, abs_tol=2e-5):
        raise ValueError(f"Entry time replay did not reproduce cycle time: {total} vs {metrics['est_cycle_s']}")
    return entry


def verify_determinism(plan, repeat):
    ignored = {"plan_wall_ms", "stage_ms"}

    def stable(fields):
        result = {k: v for k, v in fields.items() if k not in ignored}
        if "solved_attempts" in result:
            result["solved_attempts"] = [{k: v for k, v in attempt.items() if k != "solve_ms"}
                                         for attempt in result["solved_attempts"]]
        return result

    return stable(plan) == stable(repeat)


def load_sample(current, old, dumps, sample):
    sample_dir = current / sample
    report = read(sample_dir / "metrics.json")
    old_report = read(old / sample / "metrics.json")
    previous_levels = {item["level"]: item for item in old_report["levels"]}
    if report["sample"] != sample or old_report["sample"] != sample:
        raise ValueError(f"Unexpected metrics sample for {sample}")
    if previous_levels.keys() != {item["level"] for item in report["levels"]}:
        raise ValueError(f"Level count changed for {sample}")
    totals = (report["totals"]["before"], old_report["totals"]["after"], report["totals"]["after"])
    repeats = {1: sample_dir}
    for index in (2, 3):
        location = current / "timing" / str(index) / sample
        if location.exists():
            repeats[index] = location

    slots = []
    for latest in report["levels"]:
        level = latest["level"]
        previous = previous_levels[level]
        baseline_fields = ("cut_mm", "aim_deg", "in_cut_reversals", "short_passes", "est_cycle_s",
                           "reachable_residue_mm2", "enclosed_reachable_residue_mm2", "total_residue_mm2")
        if (any(latest[key] != previous[key] for key in ("top", "depth", "local_refinement"))
                or any(latest["before"][key] != previous["before"][key] for key in baseline_fields)):
            raise ValueError(f"{sample} L{level} differs from the run 11 baseline")
        filename = f"level-{level}-after.json"
        plans = [read(path / filename) for path in repeats.values()]
        if any(not verify_determinism(plans[0], repeat) for repeat in plans[1:]):
            raise ValueError(f"{sample} L{level} changed its path, tags, or counters between timing repeats")
        before_dump = read(dumps / sample / f"level-{level}.json")
        old_plan = read(old / sample / filename)
        path = plans[0]["after_path"]
        if any(
            b["kind"] in {"Cut", "WallContour"}
            and max(abs(p["z_chart_depth"] - latest["depth"]) for p in (a, b)) > 1e-8
            for a, b in zip(path, path[1:])
        ):
            raise ValueError(f"{sample} L{level} moved a lateral cut off the recorded floor")
        snapshots = (latest["before"], previous["after"], latest["after"])
        entries = tuple(entry_time(path, metrics) for path, metrics in zip(
            (before_dump["before_path"], old_plan["after_path"], path), snapshots))
        slots.append({
            "level": level,
            "metrics": snapshots,
            "entries": entries,
            "aim": latest["after"]["aim_deg"],
            "raw_misses": (previous["legacy_gate_misses"], latest["legacy_gate_misses"]),
            "timings": [plan["plan_wall_ms"] for plan in plans],
            "work": [(plan["counters"], plan["stage_ms"]) for plan in (old_plan, plans[0])],
            "methods": plans[0].get("region_methods"),
            "solved_attempts": plans[0].get("solved_attempts", []),
            "notices": plans[0]["fallbacks"],
            "gaps": plans[0]["gaps"],
            "link_types": Counter(tag["kind"] for tag in plans[0].get("link_tags", [])),
            "pocket_checks": plans[0].get("pocket_checks", []),
        })
    return report, slots, totals, list(repeats)


def legacy_rows(slots, totals):
    def row(label, values, entries, timing):
        return [label,
                sequence(values, lambda m: m["in_cut_reversals"]),
                sequence(values, lambda m: m["short_passes"]),
                sequence(values, lambda m: number(m["est_cycle_s"], 2)),
                sequence(entries, lambda t: number(t, 2)),
                sequence(values, lambda m: number(m["reachable_residue_mm2"], 2)),
                sequence(values, lambda m: number(m["enclosed_reachable_residue_mm2"], 2)),
                sequence(values, lambda m: number(m["total_residue_mm2"], 2)),
                sequence(values, lambda m: number(m["engagement_p95_deg"], 1)),
                sequence(timing, lambda t: number(t, 2)),
                sequence(values, lambda m: m["lifts"])]

    for slot in slots:
        before, old, after = slot["metrics"]
        yield row(slot["level"], slot["metrics"], slot["entries"], (
            before.get("kernel_level_ms"), old["plan_wall_ms"], after["plan_wall_ms"]))
    yield row("**Total**", totals, [sum(times) for times in zip(*(s["entries"] for s in slots))],
              [m["plan_wall_ms"] for m in totals])


def order_rows(slots):
    for slot in slots:
        orders = [m["orderliness"] for m in slot["metrics"]]
        yield [slot["level"],
               sequence(orders, lambda o: f'{number(o["neighbour_p95_deg"], 1)}/'
                                          f'{number(o["neighbour_p95_mod_180_deg"], 1)}'),
               sequence(orders, lambda o: number(o["worst_spacing_cv"], 3)),
               sequence(orders, lambda o: percent(o["monotonicity"])),
               sequence(orders, lambda o: event_count(o, "early_region_switches")),
               sequence(orders, lambda o: f'{o["pattern_count"]}/{len(o["regions"])}'),
               sequence(orders, lambda o: event_count(o, "non_tangent_leads")),
               sequence(orders, lambda o: event_count(o, "inconsistent_leads")),
               sequence(orders, lambda o: event_count(o, "heading_jumps")),
               sequence(orders, lambda o: f'{o["cut_crossings"]}/{o["geometric_cut_crossings"]}')]


def tiny_rows(slots, totals):
    for slot in slots:
        orders = [m["orderliness"] for m in slot["metrics"]]
        yield [slot["level"],
               sequence(orders, lambda o: event_count(o, "tiny_moves")),
               sequence(orders, lambda o: number(o["tiny_moves_mm"], 2)),
               sequence(orders, lambda o: event_count(o, "short_family_passes")),
               sequence(orders, lambda o: percent(o["fed_air_share"])),
               sequence(slot["metrics"], lambda m: number(m["short_run_s"], 2)),
               sequence(slot["metrics"], lambda m: number(m["station_return_s"], 2))]
    yield ["**Total**", "—", "—", "—", "—",
           sequence(totals, lambda m: number(m["short_run_s"], 2)),
           sequence(totals, lambda m: number(m["station_return_s"], 2))]


def gate_rows(slots):
    for slot in slots:
        orders = [m["orderliness"] for m in slot["metrics"]]
        geometric = orders[-1]["geometric_cut_crossings"]
        verification = slot["metrics"][-1]["verification"]
        verify_misses = [f"{key.replace('_', ' ')} {value}" for key, value in verification.items()
                         if not key.startswith("first_")
                         and (not value if key == "finish_budget_ok" else value != 0)]
        order_misses = [[gate for gate in o["gate_misses"] if gate not in TINY_GATES] for o in orders]
        order_misses[-1].extend(["geometric cut crossings"] if geometric else [])
        yield [slot["level"],
               sequence(slot["raw_misses"], names),
               sequence(order_misses, names),
               sequence(([g for g in o["gate_misses"] if g in TINY_GATES] for o in orders), names),
               names(verify_misses) if verify_misses else "Pass"]


def timings_rows(slots):
    for slot in slots:
        before, _, _ = slot["metrics"]
        kernel = before.get("kernel_level_ms")
        readings = slot["timings"]
        status = "Unavailable" if kernel is None else "Pass" if min(readings) <= kernel else "Miss"
        counters, stages = zip(*slot["work"])
        yield [slot["level"], number(kernel, 2), ", ".join(number(ms, 2) for ms in readings),
               number(min(readings), 2), status,
               sequence(stages, lambda stage: number(stage["fields"], 2)),
               sequence(counters, lambda count: count["chord_checks"])]


def region_rows(slots):
    for slot in slots:
        by_region = {attempt["region"]: attempt for attempt in slot["solved_attempts"]}
        for method in slot["methods"] or ():
            region = method["region"]
            attempt = by_region.get(region)
            if attempt is None:
                field_columns = ["—"] * 7
            else:
                grid = " × ".join(map(str, attempt["grid"])) if attempt["grid"] else (
                    "Direct wall" if attempt["complete"] and attempt["wall_branches"] else "—")
                neck = attempt["nearest_sub_pitch_neck"]
                neck_text = f'{neck[1]:.6f} at {location(neck[0])}' if neck else "—"
                field_columns = [
                    "Open" if attempt["open"] else "Closed", grid, number(attempt["solve_ms"], 3),
                    neck_text, number(attempt["phase"], 8),
                    f'{attempt["rungs"]}/{attempt["passes"]}/{attempt["wall_branches"]}',
                    "Yes" if attempt["complete"] else "No",
                ]
            yield [slot["level"], region, location(method["first_vertex"]),
                   method["method"].replace("_", " "), *field_columns]


def region_notice_rows(slots):
    for slot in slots:
        for kind, message, at in dict.fromkeys(
            (notice["kind"], notice["reason"], tuple(notice["location"])) for notice in slot["notices"]
            if notice["kind"] in {"solved_field_wall", "solved_field_blocked",
                                  "solved_field_region_fallback", "wall_distance_exact_band",
                                  "wall_distance_entry_fallback", "wall_distance_residue_fallback"}
        ):
            yield [slot["level"], location(at), kind.replace("_", " "), message]


def gap_rows(slots):
    for slot in slots:
        patches = sorted((gap for gap in slot["gaps"] if gap["kind"] == "uncut_stock"),
                         key=lambda gap: -gap["area_mm2"])
        if patches:
            patch = patches[0]
            yield [slot["level"], len(patches), number(patch["area_mm2"], 2),
                   location(patch["location"]), patch["reason"]]


def tip_rows(slots):
    for slot in slots:
        for tip in slot["pocket_checks"]:
            rejection = tip["last_rejection"]
            check = "—" if rejection is None else (
                f'{rejection["check"].replace("_", " ")} at {location(rejection["at"])} '
                f'with {rejection["measured"]:.4f} against {rejection["limit"]:.4f}')
            yield [slot["level"], location(tip["tip"]), tip["reachable_samples"], check]


def motion_witness_rows(slots):
    for slot in slots:
        order = slot["metrics"][-1]["orderliness"]
        for metric, label in (("tiny_moves", "Tiny move"), ("short_family_passes", "Short family pass"),
                              ("fed_air", "Fed air"), ("non_tangent_leads", "Non-tangent lead"),
                              ("heading_jumps", "Heading jump")):
            eligible = [event for event in order[metric] if event["exception"] is None]
            rank = max if metric == "fed_air" else min
            event = rank(eligible, key=lambda item: item["length_mm"], default=None)
            if event is not None:
                yield [slot["level"], label, number(event["length_mm"], 4), location(event["at"]),
                       f'{event["first_chord"]}–{event["last_chord"]}']


def sample_report(sample_dir, report, slots, totals, repeats):
    sample = report["sample"]
    first = slots[0]["metrics"][-1]
    aim = ", ".join(f'{value:.2f}°' for value in sorted({slot["aim"] for slot in slots}))
    machinist = " · ".join(f'[L{s["level"]}]({sample}/machinist-level-{s["level"]}.png)' for s in slots)
    pair_links = []
    for slot in slots:
        level = slot["level"]
        filename = f"{sample}-level-{level}-before-after.png"
        if (sample_dir / filename).exists():
            pair_links.append(f"[L{level}]({sample}/{filename})")
    pairs = " · ".join(pair_links)
    method_rows = list(region_rows(slots))
    choices = list(region_notice_rows(slots))
    tips = list(tip_rows(slots))
    witnesses = list(motion_witness_rows(slots))
    return [
        f"## {sample.capitalize()}", "",
        f'Lateral aim {aim}. Kernel {report["kernel_profile"]}, {report["kernel_threads"]} thread. '
        f'Spike {first["plan_profile"]}, {first["plan_threads"]} thread.',
        f"Machinist views {machinist}.", "",
        f"Before and after pairs {pairs}. [Full replay metrics]({sample}/metrics.json).", "",
        "### Legacy metrics", "",
        "Entry seconds sum the incoming Ramp and Plunge chords under the same three-dimensional "
        "junction-deviation model as the spike cycle estimate. CycleSplit totals below use the posted speeds.",
        *table(["L", "Reversals", "Short passes", "Cycle s", "Entry s", "Reachable mm²", "Enclosed mm²",
                "Total mm²", "Lateral p95 °", "Reported plan ms", "Lifts"], legacy_rows(slots, totals)),
        "### Orderliness", "",
        "Event cells show unexcepted/total. Family cells show family count/region count. "
        "Crossing cells show loaded/geometric crossings.",
        *table(["L", "Neighbour p95 directed/axial °", "Spacing CV", "Adjacency", "Early switches", "Families/regions",
                "Non-tangent leads", "Lead radius misses", "Heading jumps >30°", "Crossings"],
               order_rows(slots)),
        "### Tiny moves and cycle costs", "",
        "Tiny and short-family cells show unexcepted/total. Short runs and station returns use the spike "
        "definitions. Fed air uses the share of fed motion in stretches with more than half their length below 5°.",
        *table(["L", "Tiny", "Tiny mm", "Short family", "Fed air", "Short-run s", "Station-return s"],
               tiny_rows(slots, totals)),
        "### Gate misses by level", "",
        "Legacy lists show run 11 → run 12 against the kernel. Orderliness and tiny lists include the kernel. "
        "The verification column checks the run 12 path. The separate timing table exposes repeat-sensitive results.",
        *table(["L", "Legacy", "Orderliness", "Tiny moves and fed air", "Spike chord verification"],
               gate_rows(slots)),
        *([
            "The shortest unexcepted motion witness and the longest fed-air witness per diagnostic "
            "locate the affected chords in the path JSON.",
            *table(["L", "Diagnostic", "Length mm", "Chart point", "Chords"], witnesses),
        ] if witnesses else []),
        "### Plan-time repeats and solver work", "",
        f'Repeats {", ".join(map(str, repeats))}. Candidate-level legacy timing uses the run that yielded the '
        "reported path. The min column diagnoses repeat sensitivity. The planner stage time and chord-check "
        "count show run 11 → run 12.",
        *table(["L", "Kernel ms", "Run 12 readings ms", "Min ms", "Min vs kernel",
                "Fields ms", "Chord checks"], timings_rows(slots)),
        *([
            "### Planner regions and field trials", "",
            "Region numbers index positive rings in the dumped legal centre domain. A form that reaches "
            "the wall may still roll back when the planner's pocket residue check fails. Failed trials "
            "show their last admissible phase and work before rollback. Direct wall contours skip the grid.",
            *table(["L", "Region", "First chart vertex", "Retained method", "Boundary", "Field nodes",
                    "Solve ms", "Sub-pitch neck mm and chart point", "Last phase",
                    "Rungs/passes/wall branches", "Complete"], method_rows),
        ] if method_rows else []),
        *([
            "Selected planner notices give the geometric location and reasons for choosing a fallback.",
            *table(["L", "Chart point", "Decision", "Reason"], choices),
        ] if choices else []),
        "### Largest planner residue patch per level", "",
        "These patch estimates use the planning grid. The legacy table uses the independent replay grid.",
        *table(["L", "Patches", "Largest mm²", "Chart point", "Reason"], gap_rows(slots)),
        *([
            "### Terminal pocket checks", "",
            *table(["L", "Centre tip", "Reachable planning samples", "Final rejected chord"], tips),
        ] if tips else []),
    ]


def budget_table(results):
    rows = []
    for sample, budget in SAMPLES.items():
        if sample not in results:
            rows.append([sample.capitalize(), f"{budget:.2f}", "—", "—", "—", "—", "Not exercised"])
            continue
        _, slots, totals, repeats = results[sample]
        kernel, run11, _ = totals
        readings = [sum(ms) / 1000 for ms in zip(*(slot["timings"] for slot in slots))]
        best = min(readings)
        status = "Pass" if best <= budget else "Miss"
        if len(repeats) < 3:
            status += f" provisional ({len(repeats)}/3)"
        rows.append([sample.capitalize(), f"{budget:.2f}", number(kernel["plan_wall_ms"] / 1000, 3),
                     number(run11["plan_wall_ms"] / 1000, 3),
                     ", ".join(number(reading, 3) for reading in readings), number(best, 3), status])
    return [
        "## Operation plan-time budgets", "",
        "The comparison uses release with one thread. The run 12 value is the lowest sum of isolated level-plan "
        "times from any complete repeat. The budget specifies minimum of three at four workers. The spike "
        "runs serially, and its timer covers the planner on precomputed level sections. The kernel operation "
        "timing is the recorded single-thread dump timing.",
        *table(["Sample", "Budget s", "Kernel operation s", "Run 11 sum s",
                "Run 12 repeat sums s", "Run 12 min s", "Min vs budget"], rows),
    ]


def outcome_table(results):
    rows = []
    for sample, (_, slots, _, _) in results.items():
        passes = []
        crossings = []
        for index, misses_index in ((1, 0), (2, 1)):
            orders = [slot["metrics"][index]["orderliness"] for slot in slots]
            passed = sum(not (order["gate_misses"] or order["geometric_cut_crossings"]
                              or slot["raw_misses"][misses_index])
                         for slot, order in zip(slots, orders))
            passes.append(f"{passed}/{len(slots)}")
            crossings.append(sum(order["geometric_cut_crossings"] for order in orders))
        rows.append([sample.capitalize(), sequence(passes), sequence(crossings)])
    return table(["Sample", "All planar gates passed by level, run 11 → run 12",
                  "Geometric crossings, run 11 → run 12"], rows)


def bridge_report(path):
    if not path.exists():
        return []
    evidence = read(path)
    rows = []
    witnesses = []
    origins = []
    slab_rows = []
    for bridge in evidence["bridges"]:
        side = bridge["name"].capitalize()
        rows.append([side, location(bridge["left_tip"]), location(bridge["right_tip"]),
                     number(bridge["separation_mm"], 6), number(bridge["tip_overlap_along_axis_mm"], 6),
                     number(bridge["spike_residue_mm2"], 3),
                     number(bridge["patch_reachable_from_either_tip_mm2"], 3),
                     number(bridge["patch_reachable_from_both_tips_mm2"], 3),
                     number(bridge["kernel_cleared_mm2"], 3),
                     number(bridge["kernel_common_residue_mm2"], 3),
                     number(bridge["candidate_common_residue_mm2"], 3)])
        for chord in bridge["top_clearing_kernel_chords"][:3]:
            witnesses.append([side, chord["lobe"], chord["kind"], chord["chord"], location(chord["from"]),
                              location(chord["to"]), number(chord["z"], 3),
                              number(chord["first_removed_mm2"], 6)])
        sources = bridge["kernel_cleared_by_lobe_mm2"]
        origins.append([side, *(number(sources.get(name, 0.0), 3) for name in ("left", "right", "other")),
                        number(bridge["kernel_cleared_within_either_tip_reach_mm2"], 3)])
        slab = evidence["slab"]["sides"][bridge["name"]]
        slab_rows.append([side, *(number(slab[key], 3) for key in (
            "initial_mm2", "reachable_left_mm2", "reachable_right_mm2", "reachable_either_mm2",
            "reachable_both_mm2", "kernel_residue_mm2", "run11_residue_mm2",
            "candidate_residue_mm2", "kernel_only_mm2"))])
    west, east = evidence["slab"]["chart_x_mm"]
    split = evidence["slab"]["split_chart_y_mm"]
    return [
        "## Manifold L5 bridge reach", "",
        f'The reported centre separations are polygon vertex-to-segment minima on the two halves of the '
        f'dump. Each lobe is a separate component. A continuous cutter-centre wrap would have to leave the '
        f'legal domain. The {evidence["tool_radius_mm"]:.0f} mm cutter discs at the opposing tips overlap '
        f'and can sweep stock from both lobes. The patch table uses connected Run 11 reachable residue '
        f'components on the {evidence["pitch_mm"]:.5f} mm independent replay grid.',
        *table(["Bridge", "Left tip", "Right tip", "Centre gap mm", "Axial disc overlap mm", "Run 11 patch mm²",
                "Either tip mm²", "Both tips mm²", "Kernel-only clearance mm²", "Kernel patch mm²", "Run 12 patch mm²"],
               rows),
        f'The bridge slab is clipped to the pocket and spans chart X {west:.8f} through {east:.8f} mm '
        f'between the lobe extremes. '
        f'The split Y is {split:.3f} mm. Reachable columns use the union or intersection of each entire '
        f'lobe dilated by the cutter radius.',
        *table(["Bridge", "Initial mm²", "Left reach mm²", "Right reach mm²", "Either reach mm²",
                "Both reach mm²", "Kernel residue mm²", "Run 11 residue mm²", "Run 12 residue mm²",
                "Kernel-only clearance mm²"], slab_rows),
        f'The exact replay reproduces whole-level reachable residue {evidence["kernel_residue_mm2"]:.6f} mm² '
        f'for the kernel and {evidence["spike_residue_mm2"]:.6f} mm² for Run 11. The kernel alone removes '
        f'{evidence["kernel_only_clearance_mm2"]:.6f} mm² and Run 11 alone removes '
        f'{evidence["spike_only_clearance_mm2"]:.6f} mm² in this common reach mask. '
        'The witnesses identify the kernel Cut chords that first remove the most cells in each Run 11 patch. '
        'These are chord destination indices in the stock-planner dump. [Full bridge evidence](bridge-evidence.json).',
        *table(["Bridge", "Left-lobe cuts mm²", "Right-lobe cuts mm²", "Other cuts mm²",
                "Cuts within either exact tip disc mm²"], origins),
        *table(["Bridge", "Centre lobe", "Move", "Chord", "Chart start", "Chart end", "Depth mm", "First removed mm²"],
               witnesses),
    ]


def camcheck_data(current, dumps, sample):
    before_file = dumps / sample / "before-camcheck.json"
    after_file = current / sample / "after-camcheck.json"
    return (read(before_file) if before_file.exists() else None,
            read(after_file) if after_file.exists() else None)


def camcheck_table(current, dumps, samples):
    rows = []
    level_rows = []
    reassembly = []
    trend = {}
    for sample in samples:
        before, after = camcheck_data(current, dumps, sample)
        trend[sample] = after
        for report, label in zip((before, after), ("Kernel", "Run 12")):
            if report is None:
                rows.append([sample.capitalize(), label, *["—"] * 13])
                continue
            split = report["cycle_split"]
            quality = report["cutting_quality"]
            wrong_at = quality["wrong_direction_location"]
            gate = report.get("direction_gate")
            link_gate = report.get("link_gate")
            status = "—" if gate is None else "Pass" if gate["pass"] else "Miss"
            link_status = "—" if link_gate is None else "Pass" if link_gate["pass"] else "Miss"
            link_at = quality["engaged_link_location"]

            def show_location(chart_key, part_frame):
                chart = report.get(chart_key)
                if chart and chart["point_mm"]:
                    x, y, z = chart["point_mm"]
                    return f'L{chart["level"]} ({x:.3f}, {y:.3f}, {z:.3f}) chart'
                return "—" if part_frame is None else json.dumps(part_frame, separators=(", ", ": "))

            rows.append([sample.capitalize(), label, number(sum(split.values()), 2), number(split["entry_s"], 2),
                         number(split["cutting_s"], 2), number(split["fed_links_s"], 2),
                         number(split["rapid_s"], 2), number(split["other_s"], 2),
                         quality["wrong_direction_moves"], number(quality["wrong_direction_mm"], 3),
                         status, show_location("first_wrong_direction_chart", wrong_at),
                         number(quality["engaged_link_mm"], 3), link_status,
                         show_location("first_engaged_link_chart", link_at)])
        if after is not None:
            baseline = {item["level"]: item["entry_s"] for item in after.get("baseline_levels", [])}
            for level in after.get("levels", []):
                level_rows.append([sample.capitalize(), level["level"], number(baseline.get(level["level"]), 2),
                                   number(level["entry_s"], 2)])
            transfers = after.get("inter_level_replay_rapids")
            if transfers:
                reassembly.append([sample.capitalize(), transfers["chords"],
                                   number(transfers["distance_mm"], 2),
                                   number(transfers["source_clearance_chart_z"], 3)])
    links = " · ".join(f"[{sample.capitalize()}]({sample}/after-camcheck.json)"
                       for sample, after in trend.items() if after is not None)
    return trend, [
        "## Posted camcheck", "",
        "CycleSplit and CuttingQuality are independent reference metrics. The spike's per-level entry estimate "
        "uses the same normalized feed model as its legacy cycle estimate. Posted sample entry times account "
        "for the selected post and operation feeds. Production direction and link gates allow at most "
        "0.05 mm each. Failure landmarks with level numbers are in chart millimetres. The replay JSON "
        "also includes part-frame coordinates and move origins.",
        *([f"Replay JSON {links}.", ""] if links else []),
        *table(["Sample", "Path", "Total s", "Entry s", "Cutting s", "Fed links s", "Rapids s", "Other s",
                "Wrong-direction moves", "Wrong-direction mm", "Direction gate", "First wrong direction",
                "Engaged-link mm", "Link gate", "First link contact"], rows),
        *([
            "Posted Ramp and Plunge timing by recorded level.", "",
            *table(["Sample", "L", "Kernel entry s", "Run 12 entry s"], level_rows),
        ] if level_rows else []),
        *([
            "Replay assembles the isolated levels using these explicit clearance rapids. Their time is "
            "included in the posted rapid column.",
            *table(["Sample", "Inter-level rapid chords", "Distance mm", "Clearance chart Z mm"], reassembly),
        ] if reassembly else []),
    ]


def carry_over(results, after, run):
    all_replays = all(after.values())
    failures = [sample.capitalize() for sample, replay in after.items() if replay and not
                replay.get("direction_gate", {}).get("pass",
                    replay["cutting_quality"]["wrong_direction_mm"] <= 0.05)]
    climb = ("Direction gate misses in " + ", ".join(failures)) if failures else (
        "Meets" if all_replays else "Not exercised on all samples")
    verification = [slot["metrics"][-1]["verification"] for _, slots, _, _ in results.values()
                    for slot in slots]
    overloads = sum(v["over_normal_unrecorded_mm"] + v["over_finishing_limit_mm"] for v in verification)
    bad_finishes = sum(not v["finish_budget_ok"] or v["unmatched_finish_stretches"] != 0
                       for v in verification)
    engagement = "Meets in planar replay" if overloads == 0 and bad_finishes == 0 else "Replay gate misses"
    largest_finish = max(s["metrics"][-1]["finish_stretch_fraction"] for _, slots, _, _ in results.values()
                        for s in slots)
    kind_summary = sum((slot["link_types"] for _, slots, _, _ in results.values()
                        for slot in slots), Counter())
    counts = ", ".join(f"{name.replace('_', ' ')} {kind_summary[name]}" for name in
                       ("tangent_lead", "stay_down_fed", "stay_down_rapid", "lift"))
    rapid_checks = [s["metrics"][-1].get("rapid_certificate_replay")
                    for _, slots, _, _ in results.values() for s in slots]
    checked = sum(entry["checked_chords"] for entry in rapid_checks if entry)
    failed = sum(entry["failed_chords"] for entry in rapid_checks if entry)
    rows = [
        (1, "Climb only", climb, "The posted table records the leading-contact stock probes from CuttingQuality."),
        (2, "Ordinary and recorded finishing engagement", engagement,
         f"Independent replay records {overloads:.3f} mm of overload and {bad_finishes} level finish budget or "
         f"tag failures. Largest recorded finishing share is {largest_finish:.3%}."),
        (3, "Floor-anchored levels", "Meets", "The report verifies the top, depth and refinement scope against "
         "the run 11 stock-planner schedule and checks every lateral cut stays at its recorded floor."),
        (4, "Bore reservation and explicit bore picks", "Meets for dumped sections. Explicit picks not exercised",
         "Protected/removable sections retain production reservations. Explicit zero-boss bore picks "
         "and exact-fit refusal are outside these inputs."),
        (5, "Picked regions and air-only refusal", "Not exercised",
         "The three section dumps come from whole-setup operations."),
        (6, "Shared linker, stay-down and lifts", "Shared linker integration deferred to Stage B",
         f"Incoming motion tag counts are {counts}. Independent planar replay found {failed} failures "
         f"in {checked} rapid chords using a 0.05 mm stock margin and the recorded centre and protected geometry. "
         "The posted table records 3D engaged links. Clearance override was not exercised."),
        (7, "CuttingQuality and CycleSplit", "Meets" if all_replays else "Not exercised on all samples",
         "The referenced wp22-links engagement and station-return definition files were unavailable on this "
         "machine. The report gives posted reference results and the spike estimates."),
        (8, "Entry, short runs and station returns", "Meets reporting requirement",
         "Posted sample entries and spike level entries are separate. The short-run and station-return costs "
         "appear per level and per sample in the cycle-cost tables. The owner's Manifold reference is about "
         "4.8 minutes for entries and 100–220 seconds for sub-diameter runs. The posted kernel fixture in "
         "this checkout provides the measured comparison."),
        (9, "Operation and release single-thread plan-time budgets", "Measured against stated budgets",
         "The plan-time tables show the operation budgets and the isolated kernel timing comparison. "
         "Coupon is outside this run."),
        ("Extra", "Trochoid arcs and smoothing", "Production smoothing deferred to Stage B",
         "The channel trial emits loaded working arcs. Smoothing needs a separate final certificate re-check."),
    ]
    if run.joinpath("carry-over.md").exists():
        return [run.joinpath("carry-over.md").read_text().strip(), ""]
    return ["## Carry-over requirements", "", *table(["#", "Requirement", "Status", "Evidence"], rows)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path)
    parser.add_argument("--previous", type=Path, default=Path(__file__).resolve().parent / "out" / "run11")
    parser.add_argument("--dumps", type=Path, default=Path("target/s5"))
    parser.add_argument("--samples", nargs="+", choices=tuple(SAMPLES), default=tuple(SAMPLES)[:3])
    parser.add_argument("--notes", action="append", type=Path, default=[],
                        help="Markdown evidence for geometry, decisions, and visual review")
    args = parser.parse_args()

    results = {sample: load_sample(args.run, args.previous, args.dumps, sample) for sample in args.samples}
    camcheck, posted = camcheck_table(args.run, args.dumps, args.samples)
    lines = [
        "# S5 round 4 run 12", "",
        "Level tables show kernel → run 11 → run 12. Values use the same stock-planner levels and "
        "the independent S5 evaluator except where the posted camcheck section says otherwise. An em dash "
        "indicates a missing measurement or an empty gate-miss list.", "",
        "Legacy gates require zero reversals, at least 50% fewer short passes and at least 20% lower "
        "estimated cycle time. Reachable, enclosed and total residue must each match or improve on the "
        "kernel, with lateral p95 within 5° of aim and isolated release plan time at or below the "
        "one-thread kernel. The existing evaluator also limits Mold lifts to the kernel count.", "",
        "Orderliness gates require directed neighbour p95 at most 10°, spacing CV at most 0.15, "
        "adjacency at least 90%, one family per region subject to recorded exceptions, no early switches, "
        "no non-tangent leads or inconsistent lead radii, no heading jumps above 30°, and zero crossings. "
        "Tiny-motion gates require zero unexcepted tiny moves and short-family passes, with fed air below 5%.", "",
        *outcome_table(results),
    ]
    for filename in args.notes:
        content = filename.read_text().strip()
        if content.startswith("# "):
            content = "#" + content
        lines.extend([content, ""])
    lines.extend(bridge_report(args.run / "bridge-evidence.json"))
    lines.extend(budget_table(results))
    lines.extend(posted)
    lines.extend(carry_over(results, camcheck, args.run))
    for sample, data in results.items():
        lines.extend(sample_report(args.run / sample, *data))
    print("\n".join(lines))


if __name__ == "__main__":
    main()
