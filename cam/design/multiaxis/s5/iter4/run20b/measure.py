#!/usr/bin/env python3
"""Measure the offline blend trials against the frozen final Mold residue."""

import argparse
from collections import Counter, defaultdict
import csv
import json
from math import dist
from pathlib import Path
import sys

sys.path[:0] = [str(Path(__file__).resolve().parents[1] / run) for run in ("run20t", "run20w")]
from measure import components, mask
from residue import Residue, count, union_into


LEVELS = (4, 11, 12)
PROBE = "S5_BLEND_PROBE "
REFUSAL = "front has no certified approach from cleared stock"


def read_trials(path):
    expected = Counter()
    trials = []
    pending = None
    with path.open() as stream:
        for line in stream:
            if line.startswith("s5_start_refusal ") and line.rstrip().endswith(f"reason={REFUSAL}"):
                tokens = dict(token.split("=") for token in line.split()[1:6])
                level = int(tokens["level"])
                if level in LEVELS and tokens["wall"] == "false":
                    pending = (level, tokens["lift"] == "true")
                    expected[level] += 1
            elif line.startswith(PROBE):
                trial = json.loads(line[len(PROBE):])
                if (trial["level"], trial["allow_lift"]) != pending:
                    raise ValueError(f"probe does not match its refusal at {pending}")
                pending = None
                trials.append(trial)
    if Counter(trial["level"] for trial in trials) != expected:
        raise ValueError("probe coverage differs from the independent start-refusal trace")
    return trials


def number(value):
    return "" if value is None else round(value, 6)


def segment_distance(p, a, b):
    dx, dy = b[0] - a[0], b[1] - a[1]
    length_squared = dx * dx + dy * dy
    if length_squared == 0:
        return dist(p, a)
    along = ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length_squared
    t = min(1.0, max(0.0, along))
    return dist(p, (a[0] + t * dx, a[1] + t * dy))


def boundary_edges(rings):
    return [(a, b) for ring in rings for a, b in zip(ring, ring[1:] + ring[:1])]


def legal_witness(a, b, domain, protected, radius):
    # Distances sampled on the world chord against the original dump. The
    # authoritative result is the planner's chord guard, including its band.
    excursion = 0.0
    overlap = 0.0
    for i in range(17):
        t = i / 16
        p = (a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]))
        x, y = p
        crossings = sum(
            (c[1] > y) != (d[1] > y)
            and x < c[0] + (d[0] - c[0]) * (y - c[1]) / (d[1] - c[1])
            for c, d in domain
        )
        if crossings % 2 == 0:
            excursion = max(excursion, min(segment_distance(p, c, d) for c, d in domain))
        if protected:
            overlap = max(overlap, radius - min(segment_distance(p, c, d) for c, d in protected))
    return excursion, overlap


def report(args):
    baseline = {}
    boundaries = {}
    patch = {}
    for level in LEVELS:
        receipt = json.loads((args.receipts / f"level-{level}.json").read_text())
        dump = json.loads((args.dumps / f"level-{level}.json").read_text())
        baseline[level] = Residue(dump, receipt)
        section = dump["section"]
        boundaries[level] = (
            boundary_edges(section["centre_domain_polylines"]),
            boundary_edges(section["protected_polylines"]),
        )
        if level == 11:
            cells = max(components(mask(receipt, "patched") - mask(receipt, "kernel")), key=len)
            if len(cells) != 9473:
                raise ValueError("the baseline L11 pinch differs from run 20w")
            for x, y in cells:
                bit = 1 << (x - baseline[level].col_offset)
                patch[y] = patch.get(y, 0) | bit

    rows = []
    areas = defaultdict(dict)
    totals = Counter()
    outcomes = defaultdict(Counter)
    trials = read_trials(args.trace)
    for trial in trials:
        level = trial["level"]
        residue = baseline[level]
        body = residue.sweep(trial["body"], closed=False)
        path = trial.get("untrimmed_body", trial["body"])
        cut = residue.sweep(path, closed=False)
        lead = residue.sweep(trial.get("lead", []), closed=False)
        if level == 11:
            if not sum((bits & patch.get(y, 0)).bit_count() for y, bits in body.items()):
                totals[(level, "outside pinch")] += 1
                continue
            body, cut, lead = [
                {y: mask & patch.get(y, 0) for y, mask in cells.items()}
                for cells in (body, cut, lead)
            ]
        union_into(areas[level, "refused bodies"], body)
        if trial.get("lead"):
            union_into(areas[level, "built leads"], lead)
        if trial.get("lead_chords_clear"):
            union_into(areas[level, "chord-certified leads"], lead)
        if trial.get("certifies_entry_and_cut"):
            union_into(areas[level, "scheduled approach and body"], cut)
            union_into(areas[level, "scheduled approach and body"], lead)
        if trial["outcome"] == "certified":
            union_into(areas[level, "complete candidates"], cut)
            union_into(areas[level, "complete candidates"], lead)
        arrival = trial.get("arrival", {})
        chord = trial.get("chord", {})
        guard = chord.get("guard") or {}
        rejection = arrival.get("load") or {}
        retrace = trial.get("entry", {})
        direct = trial.get("direct_entry", {})
        exit = trial.get("exit", {})
        deficit = chord.get("domain_or_protected_mm")
        domain_excursion = protected_overlap = None
        if chord.get("check") == "centre-domain or protected-stock chord limit":
            chain = trial["lead"] + path[trial["first_live_body_chord"] + 1:]
            i = chord["chord"]
            if i > 0:
                domain_excursion, protected_overlap = legal_witness(
                    chain[i - 1], chain[i], *boundaries[level], residue.radius,
                )
        first = path[0]
        totals[level, "refusals"] += 1
        totals[level, "whole front attempt"] += trial["allow_lift"]
        totals[level, "first chord loaded"] += trial["first_live_body_chord"] == 0
        totals[level, "current pose clear"] += bool(trial.get("current_pose_clear"))
        totals[level, "current pose at depth"] += trial.get("current_z_gap_mm", float("inf")) <= 1e-8
        totals[level, "built"] += bool(trial.get("lead"))
        totals[level, "built with tangent extension"] += bool(
            trial.get("lead") and trial.get("fn_extension_mm", 0) > 1e-8
        )
        totals[level, "lead chords clear"] += bool(trial.get("lead_chords_clear"))
        totals[level, "whole chain chords clear"] += chord.get("check") == "clear"
        totals[level, "certified entry and cut"] += bool(trial.get("certifies_entry_and_cut"))
        totals[level, "complete"] += trial["outcome"] == "certified"
        outcomes[level][trial["outcome"]] += 1
        rows.append({
            "level": level,
            "whole_front_attempt": trial["allow_lift"],
            "prefix_path_points": trial["path_points"],
            "candidate_start_x_mm": number(first[0]),
            "candidate_start_y_mm": number(first[1]),
            "body_cells": count(body),
            "body_mm2": number(count(body) * residue.pitch**2),
            "candidate_body_cells": count(cut),
            "lead_cells": count(lead),
            "first_live_body_chord": trial["first_live_body_chord"],
            "fn_prefix_mm": number(trial.get("fn_prefix_mm")),
            "fn_extension_mm": number(trial.get("fn_extension_mm")),
            "predecessor_chord": trial.get("predecessor_chord"),
            "predecessor_reversed": trial.get("predecessor_reversed"),
            "nearest_cut_mm": number(trial.get("nearest_cut_mm")),
            "join_gap_mm": number(trial.get("join_gap_mm")),
            "maximum_gap_mm": number(trial.get("maximum_gap_mm")),
            "available_mm": number(trial.get("available_mm")),
            "required_mm": number(trial.get("required_mm")),
            "projected_gap_deficit_mm": number(trial.get("projected_gap_deficit_mm")),
            "lead_length_mm": number(trial.get("lead_length_mm")),
            "join_chord_angle_deg": number(trial.get("join_chord_angle_deg")),
            "current_z_gap_mm": number(trial.get("current_z_gap_mm")),
            "current_pose_clear": trial.get("current_pose_clear"),
            "source_route_mm": number(trial.get("source_route_mm")),
            "entry": retrace.get("check"),
            "entry_z_gap_mm": number(retrace.get("z_gap_mm")),
            "entry_unproved_mm": number(retrace.get("unproved_mm")),
            "entry_true_radius_mm": number(retrace.get("live_true_radius_mm")),
            "entry_inflated_overlap_mm": number(retrace.get("planning_inflated_overlap_mm")),
            "direct_entry": direct.get("check"),
            "direct_entry_unproved_mm": number(direct.get("unproved_mm")),
            "direct_entry_true_radius_mm": number(direct.get("live_true_radius_mm")),
            "direct_entry_inflated_overlap_mm": number(direct.get("planning_inflated_overlap_mm")),
            "lead_chords_clear": trial.get("lead_chords_clear"),
            "chord_check": chord.get("check"),
            "chord_phase": chord.get("phase"),
            "blocked_chord": chord.get("chord"),
            "blocked_chord_mm": number(chord.get("chord_mm")),
            "domain_or_protected_deficit_mm": number(deficit),
            "sampled_domain_excursion_mm": number(domain_excursion),
            "sampled_nominal_protected_overlap_mm": number(protected_overlap),
            "guard": guard.get("check"),
            "guard_measured": number(guard.get("measured")),
            "guard_limit": number(guard.get("limit")),
            "field_wall_deficit_mm": number(trial.get("field_wall_deficit_mm")),
            "scheduled_check": arrival.get("check"),
            "scheduled_complete": arrival.get("complete"),
            "scheduled_exact_route": arrival.get("proposal_preserved"),
            "scheduled_right_deg": number(rejection.get("right_deg")),
            "scheduled_left_deg": number(rejection.get("left_deg")),
            "scheduled_limit_deg": number(rejection.get("limit_deg")),
            "exit": exit.get("check"),
            "outcome": trial["outcome"],
        })
    if not rows:
        raise ValueError("the requested levels produced no in-scope probes")
    with args.output.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=rows[0].keys(), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    for level in LEVELS:
        print("L", level, {label: n for (index, label), n in totals.items() if level == index})
        print(" Outcomes", dict(outcomes[level]))
        for (index, name), area in sorted(areas.items()):
            if level == index:
                print(" ", name, residue_summary(baseline[level], area))


def residue_summary(residue, area):
    return {key: number(value) for key, value in residue.measure(area).items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dumps", type=Path)
    parser.add_argument("receipts", type=Path)
    parser.add_argument("trace", type=Path)
    parser.add_argument("output", type=Path)
    report(parser.parse_args())


if __name__ == "__main__":
    main()
